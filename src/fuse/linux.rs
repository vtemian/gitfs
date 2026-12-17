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
                &OPERATIONS,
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
                    if !cfg.attribute_timeout().is_zero() {
                        mount.entries = self.entries.and_then(|api| api.install(session, can_stop));
                    }
                    let notify =
                        notifier(active.clone(), self.invalidate, cfg, mount.entries.clone());
                    mount.state.lock().unwrap().invalidate = Some(notify);
                    let status = (self.run)(fuse, 0);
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
    let ttl = cfg.attribute_timeout();
    Arc::new(move |paths| {
        let count = paths.len();
        let entries = entries.as_ref().filter(|e| e.enabled());
        let mut cached = std::collections::HashMap::new();
        let mut sent = 0;
        let mut expired = 0;
        let mut failure = None;
        for path in &paths {
            let name =
                CString::new(root.join(path).as_os_str().as_bytes()).expect("Git path without NUL");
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
            log::warn!("kernel cache invalidation failed ({rc}), waiting for metadata expiry");
            std::thread::sleep(ttl);
        }
        log::debug!(
            "Invalidated {sent} of {count} checkout paths, expired {expired} directory entries"
        );
        Ok(failure.is_none())
    })
}
