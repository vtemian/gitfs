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
    read: unsafe extern "C-unwind" fn(c_int, Buffer, usize, Buffer) -> isize,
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

    pub(super) fn install(
        self,
        session: Buffer,
        can_stop: bool,
        cfg: &Config,
    ) -> Option<Arc<Entries>> {
        let io = Io {
            writev,
            read: if cfg.read_only() {
                read
            } else if cfg.search_index.is_none() {
                read_request
            } else if cfg.allow_root {
                read_indexed::<true>
            } else {
                read_indexed::<false>
            },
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
    // libfuse's high-level dispatcher reads and replies on the same thread.
    // Match the request ID too. READ data can have the same size as metadata.
    static REQUEST: Cell<Option<(u64, u32, u64)>> = const { Cell::new(None) };
}

const LOOKUP: u32 = 1;
const GETATTR: u32 = 3;
const SETATTR: u32 = 4;
const LINK: u32 = 13;
const FUSE_NOTIFY_INVAL_INODE: i32 = 2;

// libfuse cancels threads blocked in read(2) during multi-threaded
// shutdown. Allow glibc's forced unwind through both read callbacks.
// Keep the cancellation point free of live Drop guards.
unsafe extern "C-unwind" fn read(fd: c_int, buf: Buffer, len: usize, _: Buffer) -> isize {
    unsafe { libc::read(fd, buf, len) }
}

// Linux probes for file capabilities on truncate and write. GitFS never
// exposes them. Answer the exact size probe without resolving a path or
// locking the checkout. ENOSYS would disable search on the entire mount.
fn capability_reply(request: &[u8], allow_root: bool) -> Option<Header> {
    // linux/fuse.h: fuse_in_header, fuse_getxattr_in, NUL-terminated name.
    const GETXATTR: u32 = 22;
    if request.len() != 68
        || request[..4] != 68u32.to_ne_bytes()
        || request[4..8] != GETXATTR.to_ne_bytes()
        || request[16..24] == [0; 8]
        || request[36..48] != [0; 12]
        || &request[48..] != b"security.capability\0"
    {
        return None;
    }
    let unique = u64::from_ne_bytes(request[8..16].try_into().ok()?);
    let uid = u32::from_ne_bytes(request[24..28].try_into().ok()?);
    // With allow_root libfuse checks the caller against the real mount
    // owner and root. Leave other callers to the regular dispatcher.
    if unique == 0 || (allow_root && uid != 0 && uid != unsafe { libc::getuid() }) {
        return None;
    }
    Some(Header {
        len: size_of::<Header>() as u32,
        code: -libc::ENODATA,
        unique,
    })
}

unsafe extern "C-unwind" fn read_indexed<const ALLOW_ROOT: bool>(
    fd: c_int,
    buf: Buffer,
    len: usize,
    data: Buffer,
) -> isize {
    let n = unsafe { read_request(fd, buf, len, data) };
    if n != 68 {
        return n;
    }
    let bytes = unsafe { slice::from_raw_parts(buf.cast(), n as usize) };
    let Some(reply) = capability_reply(bytes, ALLOW_ROOT) else {
        return n;
    };
    // /dev/fuse accepts a complete reply or fails. ENOENT means the
    // kernel already dropped the request. Otherwise let libfuse retry.
    let written = unsafe { libc::write(fd, ptr::from_ref(&reply).cast(), size_of::<Header>()) };
    if written < 0 && unsafe { *libc::__errno_location() } != libc::ENOENT {
        return n;
    }
    // Both libfuse loops check for shutdown before retrying EINTR.
    // A second blocking read here could miss SIGTERM during the reply.
    REQUEST.set(None);
    unsafe { *libc::__errno_location() = libc::EINTR };
    -1
}

unsafe extern "C-unwind" fn read_request(fd: c_int, buf: Buffer, len: usize, _: Buffer) -> isize {
    let n = unsafe { libc::read(fd, buf, len) };
    // linux/fuse.h: 40-byte fuse_in_header, then fuse_link_in.oldnodeid.
    REQUEST.set(if n >= 40 {
        let header = unsafe { buf.cast::<Header>().read_unaligned() };
        let opcode = header.code as u32;
        let source = if opcode == LINK && n >= 48 {
            unsafe { buf.byte_add(40).cast::<u64>().read_unaligned() }
        } else {
            0
        };
        Some((header.unique, opcode, source))
    } else {
        None
    });
    n
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Header {
    len: u32,
    code: i32,
    unique: u64,
}

// libfuse assigns distinct FUSE node IDs to hard links. Linux invalidates
// writes only on the name used by the writer. Keep name caching, but never
// retain attributes for an inode that can change via another name.
// Safety: body must point to a readable libfuse reply for its full length.
unsafe fn alias_reply(h: Header, body: &libc::iovec) -> Option<([u8; 128], u64)> {
    let (id, opcode, source) = REQUEST.get()?;
    if h.unique != id || id == 0 || h.code != 0 || h.len as usize != 16 + body.iov_len {
        return None;
    }
    // Offsets of fuse_attr, attr_valid and attr_valid_nsec in linux/fuse.h.
    let (attr, seconds, nanos) = match (opcode, body.iov_len) {
        (LOOKUP | LINK, 128) => (40, 24, 36),   // fuse_entry_out
        (GETATTR | SETATTR, 104) => (16, 0, 8), // fuse_attr_out
        _ => return None,
    };
    let field = |offset: usize| unsafe {
        body.iov_base
            .byte_add(attr + offset)
            .cast::<u32>()
            .read_unaligned()
    };
    if field(64) <= 1 || field(60) & libc::S_IFMT == libc::S_IFDIR {
        return None;
    }
    let mut copy = [0; 128];
    unsafe {
        ptr::copy_nonoverlapping(body.iov_base.cast(), copy.as_mut_ptr(), body.iov_len);
    }
    copy[seconds..seconds + 8].fill(0);
    copy[nanos..nanos + 4].fill(0);
    Some((copy, source))
}

unsafe extern "C" fn writev(fd: c_int, iov: *mut libc::iovec, count: c_int, _: Buffer) -> isize {
    // linux/fuse.h: fuse_out_header, fuse_notify_inval_inode_out.
    if count == 2 {
        let [header, body] = unsafe { &*iov.cast::<[libc::iovec; 2]>() };
        if header.iov_len == size_of::<Header>() {
            let h = unsafe { header.iov_base.cast::<Header>().read_unaligned() };
            if h.unique == 0
                && h.code == FUSE_NOTIFY_INVAL_INODE
                && h.len == 40
                && body.iov_len == 24
            {
                NODE.set(Some(unsafe {
                    body.iov_base.cast::<u64>().read_unaligned()
                }));
            } else if let Some((mut bytes, source)) = unsafe { alias_reply(h, body) } {
                if source != 0 {
                    // The first LINK turns a cached single-link file into
                    // an alias. Negative offset expires attributes only,
                    // without flushing pages under a directory operation.
                    let mut msg = Header {
                        len: 40,
                        code: FUSE_NOTIFY_INVAL_INODE,
                        unique: 0,
                    };
                    let mut data = [source, u64::MAX, 0];
                    let notification = [
                        libc::iovec {
                            iov_base: ptr::from_mut(&mut msg).cast(),
                            iov_len: 16,
                        },
                        libc::iovec {
                            iov_base: data.as_mut_ptr().cast(),
                            iov_len: 24,
                        },
                    ];
                    if unsafe { libc::writev(fd, notification.as_ptr(), 2) } < 0 {
                        log::warn!(
                            "hard link invalidation failed: {}",
                            io::Error::last_os_error()
                        );
                    }
                }
                let reply = [
                    *header,
                    libc::iovec {
                        iov_base: bytes.as_mut_ptr().cast(),
                        iov_len: body.iov_len,
                    },
                ];
                return unsafe { libc::writev(fd, reply.as_ptr(), 2) };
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
    pub(crate) unsafe fn disable_attributes(cfg: Buffer) {
        unsafe { (*cfg.cast::<Options>()).attr_timeout = 0. };
    }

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
        if cfg.attr_timeout > 0.
            && conn.major == 7
            && conn.minor >= 38
            && conn.capable & FUSE_CAP_EXPIRE_ONLY != 0
        {
            if self.can_stop
                && let Some(ttl) = retention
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

    fn size_probe() -> [u8; 68] {
        let mut bytes = [0; 68];
        bytes[..4].copy_from_slice(&68u32.to_ne_bytes());
        bytes[4..8].copy_from_slice(&22u32.to_ne_bytes());
        bytes[8..16].copy_from_slice(&987u64.to_ne_bytes());
        bytes[16..24].copy_from_slice(&5u64.to_ne_bytes());
        bytes[48..].copy_from_slice(b"security.capability\0");
        bytes
    }

    #[test]
    fn only_handle_exact_capability_size_probes_from_allowed_callers() {
        let probe = size_probe();
        assert!(capability_reply(&probe[..67], false).is_none());
        assert!(capability_reply(&[0; 69], false).is_none());
        for offset in [0, 4, 8, 16, 36, 40, 44, 48, 67] {
            let mut other = probe;
            match offset {
                8 | 16 => other[offset..offset + 8].fill(0),
                _ => other[offset] ^= 1,
            }
            assert!(capability_reply(&other, false).is_none(), "{offset}");
        }
        let mut other = probe;
        let uid = unsafe { libc::getuid() };
        other[24..28].copy_from_slice(&uid.to_ne_bytes());
        assert!(capability_reply(&other, true).is_some());
        other[24..28].copy_from_slice(&(if uid == 1 { 2u32 } else { 1 }).to_ne_bytes());
        assert!(capability_reply(&other, true).is_none());
        assert!(capability_reply(&other, false).is_some());
    }

    #[test]
    fn answer_probes_and_forward_the_next_request_with_its_own_id() {
        use std::os::{fd::AsRawFd, unix::net::UnixDatagram};
        let (client, server) = UnixDatagram::pair().unwrap();
        server.set_nonblocking(true).unwrap();
        client.set_nonblocking(true).unwrap();
        let mut request = size_probe();
        for unique in [12u64, 13, 14] {
            request[8..16].copy_from_slice(&unique.to_ne_bytes());
            if unique == 14 {
                request[48..].copy_from_slice(b"user.gitfs.search.a\0");
            }
            client.send(&request).unwrap();
        }
        let mut buf = [0u8; 80];
        let receive = |buf: &mut [u8]| unsafe {
            read_indexed::<true>(
                server.as_raw_fd(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                ptr::null_mut(),
            )
        };
        for unique in [12u64, 13] {
            assert_eq!(receive(&mut buf), -1);
            assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EINTR));
            assert!(REQUEST.get().is_none());
            assert_eq!(client.recv(&mut buf).unwrap(), 16);
            assert_eq!(buf[..4], 16u32.to_ne_bytes());
            assert_eq!(buf[4..8], (-libc::ENODATA).to_ne_bytes());
            assert_eq!(buf[8..16], unique.to_ne_bytes());
        }
        assert_eq!(receive(&mut buf), 68);
        assert_eq!(&buf[..68], &request);
        assert_eq!(REQUEST.take(), Some((14, 22, 0)));
        assert!(client.recv(&mut buf).is_err());
    }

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
            (38, both, Some(0.), true, 0., false),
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
    fn hard_link_ttl_filter_only_touches_corresponding_metadata_replies() {
        for (opcode, size, attr, seconds, nanos) in [
            (LOOKUP, 128, 40, 24, 36),
            (LINK, 128, 40, 24, 36),
            (GETATTR, 104, 16, 0, 8),
            (SETATTR, 104, 16, 0, 8),
        ] {
            let h = Header {
                unique: 11,
                code: 0,
                len: size + 16,
            };
            let mut data = [1u8; 128];
            let body = libc::iovec {
                iov_base: data.as_mut_ptr().cast(),
                iov_len: size as usize,
            };
            data[attr + 60..attr + 64].copy_from_slice(&libc::S_IFREG.to_ne_bytes());
            data[attr + 64..attr + 68].copy_from_slice(&2u32.to_ne_bytes());
            for (id, op) in [(12, opcode), (11, 15 /* READ */)] {
                REQUEST.set(Some((id, op, 0)));
                assert!(unsafe { alias_reply(h, &body) }.is_none());
            }
            REQUEST.set(Some((11, opcode, 0)));
            let (reply, _) = unsafe { alias_reply(h, &body) }.unwrap();
            let mut expected = data;
            expected[seconds..seconds + 8].fill(0);
            expected[nanos..nanos + 4].fill(0);
            assert_eq!(reply[..body.iov_len], expected[..body.iov_len]);
            data[attr + 60..attr + 64].copy_from_slice(&libc::S_IFDIR.to_ne_bytes());
            assert!(unsafe { alias_reply(h, &body) }.is_none());
            data[attr + 60..attr + 64].copy_from_slice(&libc::S_IFREG.to_ne_bytes());
            data[attr + 64..attr + 68].copy_from_slice(&1u32.to_ne_bytes());
            assert!(unsafe { alias_reply(h, &body) }.is_none());
        }
        REQUEST.set(None);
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
