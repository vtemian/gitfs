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

pub(super) struct Api {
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
        macro_rules! symbol {
            ($name:literal) => {{
                let ptr = unsafe { libc::dlsym(lib, $name.as_ptr()) };
                if ptr.is_null() {
                    return None;
                }
                // Signatures above follow fuse.h, fuse_opt.h and fuse_common.h.
                unsafe { std::mem::transmute_copy(&ptr) }
            }};
        }
        Some(Self {
            new: symbol!(c"fuse_new_31"),
            free_args: symbol!(c"fuse_opt_free_args"),
            mount: symbol!(c"fuse_mount"),
            daemonize: symbol!(c"fuse_daemonize"),
            session: symbol!(c"fuse_get_session"),
            signals: symbol!(c"fuse_set_signal_handlers"),
            run: symbol!(c"fuse_loop_mt_31"),
            remove_signals: symbol!(c"fuse_remove_signal_handlers"),
            unmount: symbol!(c"fuse_unmount"),
            destroy: symbol!(c"fuse_destroy"),
            invalidate: symbol!(c"fuse_invalidate_path"),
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
                    let active = Arc::new(Mutex::new(Some(Live(fuse))));
                    let notify = notifier(active.clone(), self.invalidate, cfg);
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

struct Live(Buffer);
// Only fuse_invalidate_path uses this pointer on the worker thread. The
// loop owner revokes it under the same mutex before tearing down libfuse.
unsafe impl Send for Live {}

fn notifier(
    active: Arc<Mutex<Option<Live>>>,
    invalidate: Invalidate,
    cfg: &Config,
) -> crate::fs::Invalidate {
    let root = Path::new("/").join(&cfg.current);
    let ttl = cfg.attribute_timeout();
    Arc::new(move |paths| {
        let count = paths.len();
        let mut sent = 0;
        for path in paths {
            let name =
                CString::new(root.join(path).as_os_str().as_bytes()).expect("Git path without NUL");
            let rc = {
                let guard = active.lock().unwrap();
                let Some(live) = guard.as_ref() else { return };
                unsafe { invalidate(live.0, name.as_ptr()) }
            };
            match rc {
                0 => sent += 1,
                // Unvisited paths and evicted inodes need no notification.
                n if n == -libc::ENOENT => (),
                _ => {
                    log::warn!(
                        "kernel cache invalidation failed ({rc}), waiting for attribute expiry"
                    );
                    std::thread::sleep(ttl);
                    return;
                }
            }
        }
        log::debug!("Invalidated {sent} of {count} checkout paths");
    })
}
