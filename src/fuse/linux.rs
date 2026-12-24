//! Own the FUSE loop while the checkout worker can send invalidations.
//! fuse_main_real destroys the path table before returning. Even a destroy
//! callback can be too late to stop a concurrent fuse_invalidate_path call.
use super::*;

#[repr(C)]
struct Args {
    argc: c_int,
    argv: *mut *mut c_char,
    allocated: c_int,
}

type Invalidate = unsafe extern "C" fn(Buffer, Name) -> c_int;
type SessionFn = unsafe extern "C" fn(Buffer);

macro_rules! symbol {
    ($lib:expr, $name:literal) => {{
        let ptr = unsafe { libc::dlsym($lib, $name.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        // Signatures above follow fuse.h, fuse_opt.h and fuse_common.h.
        unsafe { std::mem::transmute_copy(&ptr) }
    }};
}

mod entries;
pub(super) use entries::Entries;

pub(super) struct Api {
    entries: Option<entries::Api>,
    new: unsafe extern "C" fn(*mut Args, *const Operations, usize, Buffer) -> Buffer,
    free_args: unsafe extern "C" fn(*mut Args),
    mount: unsafe extern "C" fn(Buffer, Name) -> c_int,
    daemonize: unsafe extern "C" fn(c_int) -> c_int,
    session: unsafe extern "C" fn(Buffer) -> Buffer,
    signals: unsafe extern "C" fn(Buffer) -> c_int,
    run_single: unsafe extern "C" fn(Buffer) -> c_int,
    run: unsafe extern "C" fn(Buffer, c_int) -> c_int,
    remove_signals: SessionFn,
    unmount: SessionFn,
    destroy: SessionFn,
    invalidate: Invalidate,
}

impl Api {
    pub(super) fn load(lib: Buffer) -> Option<Self> {
        // Use the named 3.1 loop ABI. The unversioned fuse_loop_mt changed
        // its second parameter to a pointer in 3.2.
        Some(Self {
            entries: entries::Api::load(lib),
            new: symbol!(lib, c"fuse_new_31"),
            free_args: symbol!(lib, c"fuse_opt_free_args"),
            mount: symbol!(lib, c"fuse_mount"),
            daemonize: symbol!(lib, c"fuse_daemonize"),
            session: symbol!(lib, c"fuse_get_session"),
            signals: symbol!(lib, c"fuse_set_signal_handlers"),
            run_single: symbol!(lib, c"fuse_loop"),
            run: symbol!(lib, c"fuse_loop_mt_31"),
            remove_signals: symbol!(lib, c"fuse_remove_signal_handlers"),
            unmount: symbol!(lib, c"fuse_unmount"),
            destroy: symbol!(lib, c"fuse_destroy"),
            invalidate: symbol!(lib, c"fuse_invalidate_path"),
        })
    }

    pub(super) fn serve(
        self,
        mount: &mut Mount,
        cfg: &Config,
        argc: c_int,
        argv: *mut *mut c_char,
    ) -> Result<c_int> {
        let path = CString::new(cfg.mount.as_os_str().as_bytes())?;
        let mut args = Args {
            argc,
            argv,
            allocated: 0,
        };
        let fuse = unsafe {
            (self.new)(
                &mut args,
                &operations(cfg),
                size_of::<Operations>(),
                ptr::from_mut(mount).cast(),
            )
        };
        unsafe { (self.free_args)(&mut args) };
        if fuse.is_null() {
            bail!("unable to initialize libfuse");
        }
        // Match the fuse_main_real sequence. No worker exists until init
        // runs inside the loop, after daemonization.
        let can_stop = can_install_termination_handler();
        let rc = unsafe {
            if (self.mount)(fuse, path.as_ptr()) != 0 {
                4
            } else {
                let session = (self.session)(fuse);
                let result = if (self.daemonize)(i32::from(cfg.foreground || cfg.debug)) != 0 {
                    5
                } else if (self.signals)(session) != 0 {
                    6
                } else {
                    let active = Arc::new(Mutex::new(Some(Live {
                        fuse,
                        session,
                        loop_thread: libc::pthread_self(),
                    })));
                    if !cfg.attribute_timeout().is_zero()
                        || (!cfg.read_only() && cfg.search_xattrs())
                    {
                        mount.entries = self
                            .entries
                            .and_then(|api| api.install(session, can_stop, cfg));
                    }
                    let notify =
                        notifier(active.clone(), self.invalidate, cfg, mount.entries.clone());
                    mount.state.lock().unwrap().invalidate = Some(notify);
                    // Only the FUSE dispatcher changes. The checkout and
                    // control workers still run independently in both modes.
                    let status = if cfg.singlethread {
                        (self.run_single)(fuse)
                    } else {
                        (self.run)(fuse, 0)
                    };
                    // Revoke the pointer and wait out any in-flight call
                    // before either unmount or destroy can free its resources.
                    active.lock().unwrap_or_else(|e| e.into_inner()).take();
                    (self.remove_signals)(session);
                    status
                };
                (self.unmount)(fuse);
                result
            }
        };
        unsafe { (self.destroy)(fuse) };
        Ok(rc)
    }
}

// libfuse only installs its handler for a signal with default disposition.
// Check the loop thread before installation, not an INIT thread (which
// normally has termination signals blocked).
fn can_install_termination_handler() -> bool {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        let mut mask: libc::sigset_t = std::mem::zeroed();
        libc::sigaction(libc::SIGTERM, ptr::null(), &mut action) == 0
            && action.sa_sigaction == libc::SIG_DFL
            && libc::pthread_sigmask(libc::SIG_BLOCK, ptr::null(), &mut mask) == 0
            && libc::sigismember(&mask, libc::SIGTERM) == 0
    }
}

struct Live {
    fuse: Buffer,
    session: Buffer,
    loop_thread: libc::pthread_t,
}
// Only notifications use these pointers on the worker thread. The loop
// owner revokes both under the same mutex before tearing down libfuse.
unsafe impl Send for Live {}

fn notifier(
    active: Arc<Mutex<Option<Live>>>,
    invalidate: Invalidate,
    cfg: &Config,
    entries: Option<Arc<Entries>>,
) -> crate::fs::Invalidate {
    let root = Path::new("/").join(&cfg.current);
    let history = Path::new("/").join(&cfg.history);
    let fallback = cfg.initial_attribute_timeout();
    let requested = cfg.attribute_timeout();
    Arc::new(move |paths| {
        let (root, history) = (paths.rebase(&root), paths.rebase(&history));
        let mut names: Vec<_> = paths.current.into_iter().map(|p| root.join(p)).collect();
        if !paths.days.is_empty() {
            names.push(history.clone());
            names.extend(paths.days.into_iter().map(|day| history.join(day)));
        }
        let count = names.len();
        let entries = entries.as_ref().filter(|e| e.enabled());
        let mut cached = std::collections::HashMap::new();
        let mut sent = 0;
        let mut expired = 0;
        let mut failure = None;
        for path in &names {
            let name = CString::new(path.as_os_str().as_bytes()).expect("Git path without NUL");
            let rc = {
                let guard = active.lock().unwrap();
                let Some(live) = guard.as_ref() else {
                    return Ok(false);
                };
                if entries.is_some() {
                    match Entries::invalidate(live, invalidate, &name) {
                        Ok(id) => {
                            cached.insert(path.as_path(), id);
                            0
                        }
                        Err(rc) => rc,
                    }
                } else {
                    unsafe { invalidate(live.fuse, name.as_ptr()) }
                }
            };
            match rc {
                0 => sent += 1,
                n if n == -libc::ENOENT => (),
                n if entries.is_some_and(|api| api.zero_open()) => {
                    // Linux cannot restore OPEN once it has accepted ENOSYS.
                    // A metadata timeout cannot evict stale data pages. Stop
                    // this read-only session via libfuse's installed handler,
                    // targeting the loop thread blocked in sem_wait.
                    let guard = active.lock().unwrap();
                    if let Some(live) = guard.as_ref() {
                        log::error!("inode invalidation failed ({n}), stopping read-only mount");
                        unsafe { libc::pthread_kill(live.loop_thread, libc::SIGTERM) };
                    }
                    return Err(crate::fs::InvalidationFailure);
                }
                _ => failure = Some(rc),
            }
        }
        if let Some(api) = entries {
            // Negative lookups are never cached. Only expire positive names
            // that existed in this session. In particular a file replaced
            // by a directory cannot be the parent of cached children.
            for path in cached.keys() {
                let (Some(parent), Some(child)) = (path.parent(), path.file_name()) else {
                    continue;
                };
                let Some(&id) = cached.get(parent) else {
                    continue;
                };
                let guard = active.lock().unwrap();
                let Some(live) = guard.as_ref() else {
                    return Ok(false);
                };
                match api.expire(live, id, child) {
                    0 => expired += 1,
                    n if n == -libc::ENOENT => (),
                    rc => failure = Some(rc),
                }
            }
        }
        if let Some(rc) = failure {
            let ttl = if entries.is_some_and(|api| api.zero_open()) {
                requested
            } else {
                fallback
            };
            log::warn!(
                "kernel cache invalidation failed ({rc}), waiting for metadata expiry ({ttl:?})"
            );
            std::thread::sleep(ttl);
        }
        log::debug!(
            "Invalidated {sent} of {count} checkout paths, expired {expired} directory entries"
        );
        Ok(failure.is_none())
    })
}

// Zero cookies make libfuse paginate its own list, discarding the node
// IDs needed to populate Linux's dentry cache. Use explicit offsets for
// metadata pages, even if Linux switches to ordinary READDIR mid-stream.
pub(super) fn fill_page(
    fs: &mut Filesystem,
    dir: &Path,
    names: &[CString],
    start: usize,
    plus: bool,
    refresh: bool,
    mut fill: impl FnMut(Name, *const stat, off_t, c_int) -> c_int,
) -> io::Result<c_int> {
    const FUSE_FILL_DIR_PLUS: c_int = 2;
    let entries = [c".", c".."]
        .into_iter()
        .chain(names.iter().map(|n| n.as_c_str()));
    // libfuse 3.14 accounts a lookup before checking whether the next
    // entry fits. Stay within one Linux page. FUSE_DIRENTPLUS_SIZE is
    // fuse_entry_out (128) + dirent header (24) + name, aligned to 8.
    let page_size = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096);
    let mut remaining = page_size;
    // Linux initially requests PLUS even for a names-only listing. When
    // even the shortest records (160 bytes) cannot fit on one page, offer
    // two children after the dots and let Linux choose the next request.
    let probe = plus && refresh && start == 0 && names.len() > page_size / 160;
    for (i, name) in entries.enumerate().skip(start) {
        if probe && i == 4 {
            break;
        }
        if plus {
            let len = (128 + 24 + name.to_bytes().len()).next_multiple_of(8);
            if len > remaining {
                break;
            }
            remaining -= len;
        }
        // A disappeared or unreadable child can still be listed by name.
        // Let normal LOOKUP report its error instead of failing the listing.
        let attr = if plus && refresh && i >= 2 {
            fs.stat(&dir.join(OsStr::from_bytes(name.to_bytes()))).ok()
        } else {
            None
        };
        let (s, flags) = match &attr {
            Some(s) => (ptr::from_ref(s), FUSE_FILL_DIR_PLUS),
            None => (ptr::null(), 0),
        };
        if fill(name.as_ptr(), s, (i + 1) as off_t, flags) != 0 {
            break;
        }
    }
    Ok(0)
}

#[cfg(test)]
#[test]
fn directory_pages_preserve_names_and_refresh_attributes() {
    let mut f = crate::tests::fixture("ro");
    let dir = Path::new("/current");
    let fs = &mut f.fs;
    let id = fs.opendir();
    assert!(!fs.directory_page(id, dir, 0, false).unwrap().unwrap().1);
    assert!(
        fs.directory_page(id, Path::new("/history"), 0, true)
            .unwrap()
            .is_none()
    );
    let (names, refresh) = fs.directory_page(id, dir, 0, true).unwrap().unwrap();
    assert!(refresh);
    let other = fs.opendir();
    assert!(fs.directory_page(other, dir, 0, true).unwrap().is_some());
    fs.release(other).unwrap();
    std::fs::write(fs.root.join("file"), b"new").unwrap();
    std::fs::remove_file(fs.root.join("remove")).unwrap();
    let (page, _) = fs.directory_page(id, dir, 2, true).unwrap().unwrap();
    assert!(Arc::ptr_eq(&page, &names));
    let mut seen = Vec::new();
    fill_page(
        fs,
        dir,
        &page,
        2,
        true,
        true,
        |name, attr, cookie, flags| {
            let name = unsafe { CStr::from_ptr(name) }.to_bytes();
            assert_eq!(cookie as usize, seen.len() + 3);
            if name == b"remove" {
                assert!(attr.is_null());
                assert_eq!(flags, 0);
            } else {
                assert_eq!(flags, 2);
                if name == b"file" {
                    assert_eq!(unsafe { (*attr).st_size }, 3);
                }
            }
            seen.push(name.to_vec());
            0
        },
    )
    .unwrap();
    assert_eq!(seen, names.iter().map(|n| n.as_bytes()).collect::<Vec<_>>());
    fs.directory_page(id, dir, names.len() + 2, true).unwrap();
    let (again, refresh) = fs.directory_page(id, dir, 0, true).unwrap().unwrap();
    assert!(Arc::ptr_eq(&again, &names));
    assert!(!refresh);
    fs.release(id).unwrap();
}
