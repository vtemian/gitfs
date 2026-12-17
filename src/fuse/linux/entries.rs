//! Bridge the high-level path API to FUSE's parent-node/name notifications.
//! The checkout's st_ino cannot identify a kernel FUSE node. Observe the
//! node ID that libfuse itself resolves when invalidating the parent, on
//! the calling worker thread only. No path-to-inode table survives a sync.
use super::*;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

type Expire = unsafe extern "C" fn(Buffer, u64, Name, usize, libc::c_uint) -> c_int;

// fuse_lowlevel.h, original fuse_session_custom_io ABI. The two optional
// splice callbacks are unused by GitFS's ordinary read/write operations.
#[repr(C)]
struct Io {
    writev: unsafe extern "C" fn(c_int, *mut libc::iovec, c_int, Buffer) -> isize,
    read: unsafe extern "C" fn(c_int, Buffer, usize, Buffer) -> isize,
    splice_receive: Unused,
    splice_send: Unused,
}

pub(super) struct Api {
    fd: unsafe extern "C" fn(Buffer) -> c_int,
    custom_io: unsafe extern "C" fn(Buffer, *const Io, c_int) -> c_int,
    expire: Expire,
}

impl Api {
    pub(super) fn load(lib: Buffer) -> Option<Self> {
        Some(Self {
            fd: symbol!(lib, c"fuse_session_fd"),
            custom_io: symbol!(lib, c"fuse_session_custom_io"),
            expire: symbol!(lib, c"fuse_lowlevel_notify_expire_entry"),
        })
    }

    pub(super) fn install(self, session: Buffer, can_stop: bool) -> Option<Arc<Entries>> {
        let io = Io {
            writev,
            read,
            splice_receive: None,
            splice_send: None,
        };
        // Keep the original /dev/fuse descriptor and its ownership. Do this
        // before any thread enters the loop. libfuse copies the callbacks.
        let fd = unsafe { (self.fd)(session) };
        if fd < 0 || unsafe { (self.custom_io)(session, &io, fd) } != 0 {
            return None;
        }
        Some(Arc::new(Entries {
            expire: self.expire,
            can_stop,
            enabled: AtomicBool::new(false),
            zero_open: AtomicBool::new(false),
        }))
    }
}

thread_local! {
    static NODE: Cell<Option<u64>> = const { Cell::new(None) };
}

unsafe extern "C" fn read(fd: c_int, buf: Buffer, len: usize, _: Buffer) -> isize {
    unsafe { libc::read(fd, buf, len) }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Header {
    len: u32,
    code: i32,
    unique: u64,
}

unsafe extern "C" fn writev(fd: c_int, iov: *mut libc::iovec, count: c_int, _: Buffer) -> isize {
    // linux/fuse.h: fuse_out_header, fuse_notify_inval_inode_out.
    // Forward every message unchanged, including unfamiliar layouts.
    if count == 2 {
        let [header, body] = unsafe { &*iov.cast::<[libc::iovec; 2]>() };
        if header.iov_len == size_of::<Header>() && body.iov_len == 24 {
            let h = unsafe { header.iov_base.cast::<Header>().read_unaligned() };
            const FUSE_NOTIFY_INVAL_INODE: i32 = 2;
            if h.unique == 0 && h.code == FUSE_NOTIFY_INVAL_INODE && h.len == 40 {
                NODE.set(Some(unsafe {
                    body.iov_base.cast::<u64>().read_unaligned()
                }));
            }
        }
    }
    unsafe { libc::writev(fd, iov, count) }
}

// Stable prefixes of fuse_conn_info and fuse_config through the fields used.
#[repr(C)]
struct Connection {
    major: u32,
    minor: u32,
    limits: [u32; 3],
    capable: u32,
}

#[repr(C)]
struct Options {
    ownership_and_mode: [u32; 6],
    entry_timeout: f64,
    negative_timeout: f64,
    attr_timeout: f64,
}

pub(crate) struct Entries {
    expire: Expire,
    can_stop: bool,
    enabled: AtomicBool,
    zero_open: AtomicBool,
}

impl Entries {
    pub(crate) unsafe fn init(
        &self,
        conn: Buffer,
        cfg: Buffer,
        retention: Option<std::time::Duration>,
    ) {
        let conn = unsafe { &*conn.cast::<Connection>() };
        let cfg = unsafe { &mut *cfg.cast::<Options>() };
        const FUSE_CAP_EXPIRE_ONLY: u32 = 1 << 26;
        const FUSE_CAP_NO_OPEN_SUPPORT: u32 = 1 << 17;
        if conn.major == 7 && conn.minor >= 38 && conn.capable & FUSE_CAP_EXPIRE_ONLY != 0 {
            if self.can_stop
                && let Some(ttl) = retention
                && cfg.attr_timeout > 0.
                && conn.capable & FUSE_CAP_NO_OPEN_SUPPORT != 0
            {
                cfg.attr_timeout = ttl.as_secs_f64();
                self.zero_open.store(true, Ordering::Release);
                log::debug!("Zero-message opens enabled on read-only mount");
            }
            cfg.entry_timeout = cfg.attr_timeout;
            self.enabled.store(true, Ordering::Release);
            log::debug!("Directory entry cache enabled for {}s", cfg.entry_timeout);
        }
    }

    pub(crate) fn zero_open(&self) -> bool {
        self.zero_open.load(Ordering::Acquire)
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub(super) fn invalidate(
        live: &Live,
        invalidate: Invalidate,
        path: &CStr,
    ) -> Result<u64, c_int> {
        NODE.set(None);
        let rc = unsafe { invalidate(live.fuse, path.as_ptr()) };
        if rc != 0 {
            return Err(rc);
        }
        NODE.take().filter(|id| *id != 0).ok_or(-libc::EPROTO)
    }

    pub(super) fn expire(&self, live: &Live, parent: u64, child: &OsStr) -> c_int {
        let name = CString::new(child.as_bytes()).expect("Git name without NUL");
        // Expiry forces revalidation without detaching any submounts.
        const FUSE_LL_EXPIRE_ONLY: u32 = 1;
        unsafe {
            (self.expire)(
                live.session,
                parent,
                name.as_ptr(),
                name.as_bytes().len(),
                FUSE_LL_EXPIRE_ONLY,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn unused(_: Buffer, _: u64, _: Name, _: usize, _: u32) -> c_int {
        -libc::ENOSYS
    }

    #[test]
    fn only_enable_positive_entries_with_kernel_expiry_support() {
        let capability = 1 << 26;
        let both = capability | (1 << 17);
        for (minor, capable, requested, can_stop, expected, zero_open) in [
            (37, both, Some(30.), true, 0., false),
            (39, 1 << 17, Some(30.), true, 0., false),
            (38, capability, Some(30.), true, 1., false),
            (38, both, None, true, 0.25, false),
            (38, both, Some(30.), false, 1., false),
            (38, both, Some(0.25), true, 0.25, true),
            (38, both, Some(30.), true, 30., true),
        ] {
            let initial = f64::min(requested.unwrap_or(0.25), 1.);
            let entries = Entries {
                expire: unused,
                can_stop,
                enabled: AtomicBool::new(false),
                zero_open: AtomicBool::new(false),
            };
            let mut conn = Connection {
                major: 7,
                minor,
                limits: [0; 3],
                capable,
            };
            let mut cfg = Options {
                ownership_and_mode: [0; 6],
                entry_timeout: 0.,
                negative_timeout: 0.,
                attr_timeout: initial,
            };
            unsafe {
                entries.init(
                    ptr::from_mut(&mut conn).cast(),
                    ptr::from_mut(&mut cfg).cast(),
                    requested.map(std::time::Duration::from_secs_f64),
                )
            };
            assert_eq!(cfg.attr_timeout, if zero_open { expected } else { initial });
            assert_eq!(cfg.entry_timeout, expected);
            assert_eq!(cfg.negative_timeout, 0.);
            assert_eq!(entries.enabled(), expected > 0.);
            assert_eq!(entries.zero_open(), zero_open);
        }
    }

    #[test]
    fn only_capture_inode_notifications_and_forward_bytes_unchanged() {
        use std::{
            io::Read,
            os::{fd::AsRawFd, unix::net::UnixStream},
        };
        let (mut reader, writer) = UnixStream::pair().unwrap();
        for (unique, code, expected) in [(0, 2, Some(127)), (9, 0, None), (0, 3, None)] {
            NODE.set(None);
            let mut h = Header {
                unique,
                code,
                len: 40,
            };
            let mut payload = [127u64, 0, 0];
            let mut iov = [
                libc::iovec {
                    iov_base: ptr::from_mut(&mut h).cast(),
                    iov_len: 16,
                },
                libc::iovec {
                    iov_base: payload.as_mut_ptr().cast(),
                    iov_len: 24,
                },
            ];
            assert_eq!(
                unsafe { writev(writer.as_raw_fd(), iov.as_mut_ptr(), 2, ptr::null_mut()) },
                40
            );
            let mut bytes = [0; 40];
            reader.read_exact(&mut bytes).unwrap();
            assert_eq!(bytes[..4], h.len.to_ne_bytes());
            assert_eq!(bytes[4..8], h.code.to_ne_bytes());
            assert_eq!(bytes[8..16], h.unique.to_ne_bytes());
            assert_eq!(bytes[16..24], 127u64.to_ne_bytes());
            assert_eq!(bytes[24..], [0; 16]);
            assert_eq!(NODE.take(), expected);
        }
    }
}
