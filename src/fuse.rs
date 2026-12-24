//! Linux high-level FUSE 3 ABI. Only the stable prefixes through fh,
//! private_data and ioctl are used here. fuse_main_real accepts the actual operations size.
use crate::{
    config::Config,
    fs::{Filesystem, errno},
    worker::{Shared, Worker},
};
use anyhow::{Context, Result, bail};
use libc::{dev_t, mode_t, off_t, stat, statvfs, timespec};
use std::{
    ffi::{CStr, CString, OsStr, c_char, c_int, c_void},
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr, slice,
    sync::{Arc, Mutex, OnceLock},
};

#[repr(C)]
struct FileInfo {
    flags: c_int,
    bits: u32,
    padding2: u32,
    fh: u64,
}

#[repr(C)]
struct FuseContext {
    fuse: *mut c_void,
    uid: libc::uid_t,
    gid: libc::gid_t,
    pid: libc::pid_t,
    private_data: *mut c_void,
}

type Name = *const c_char;
type Info = *mut FileInfo;
type Buffer = *mut c_void;
type Unused = Option<extern "C" fn()>;
type Fill = unsafe extern "C" fn(Buffer, Name, *const stat, off_t, c_int) -> c_int;

// Keep entries in fuse.h order, including the unimplemented slots. The library
// zero-initializes optional operations following this prefix.
#[repr(C)]
struct Operations {
    getattr: extern "C" fn(Name, *mut stat, Info) -> c_int,
    readlink: extern "C" fn(Name, *mut c_char, usize) -> c_int,
    mknod: extern "C" fn(Name, mode_t, dev_t) -> c_int,
    mkdir: extern "C" fn(Name, mode_t) -> c_int,
    unlink: extern "C" fn(Name) -> c_int,
    rmdir: extern "C" fn(Name) -> c_int,
    symlink: extern "C" fn(Name, Name) -> c_int,
    rename: extern "C" fn(Name, Name, u32) -> c_int,
    link: extern "C" fn(Name, Name) -> c_int,
    chmod: extern "C" fn(Name, mode_t, Info) -> c_int,
    chown: extern "C" fn(Name, u32, u32, Info) -> c_int,
    truncate: extern "C" fn(Name, off_t, Info) -> c_int,
    open: extern "C" fn(Name, Info) -> c_int,
    read: extern "C" fn(Name, *mut c_char, usize, off_t, Info) -> c_int,
    write: extern "C" fn(Name, *const c_char, usize, off_t, Info) -> c_int,
    statfs: extern "C" fn(Name, *mut statvfs) -> c_int,
    flush: extern "C" fn(Name, Info) -> c_int,
    release: extern "C" fn(Name, Info) -> c_int,
    fsync: extern "C" fn(Name, c_int, Info) -> c_int,
    setxattr: Unused,
    getxattr: extern "C" fn(Name, Name, *mut c_char, usize) -> c_int,
    listxattr: Unused,
    removexattr: Unused,
    opendir: extern "C" fn(Name, Info) -> c_int,
    readdir: extern "C" fn(Name, Buffer, Fill, off_t, Info, c_int) -> c_int,
    releasedir: extern "C" fn(Name, Info) -> c_int,
    fsyncdir: Unused,
    init: extern "C" fn(Buffer, Buffer) -> Buffer,
    destroy: Unused,
    access: extern "C" fn(Name, c_int) -> c_int,
    create: extern "C" fn(Name, mode_t, Info) -> c_int,
    lock: Unused,
    utimens: extern "C" fn(Name, *const timespec, Info) -> c_int,
    bmap: Unused,
    ioctl: Option<extern "C" fn(Name, u32, Buffer, Info, u32, Buffer) -> c_int>,
}

type Main =
    unsafe extern "C" fn(c_int, *mut *mut c_char, *const Operations, usize, Buffer) -> c_int;
type GetContext = unsafe extern "C" fn() -> *const FuseContext;
static GET_CONTEXT: OnceLock<GetContext> = OnceLock::new();

// Keep the runtime loaded for the lifetime of the process. Delaying the load
// also lets --help, --version and core tests run on hosts without FUSE.
fn library() -> Result<Buffer> {
    let name = c"libfuse3.so.3";
    unsafe {
        let lib = libc::dlopen(name.as_ptr(), libc::RTLD_LOCAL | libc::RTLD_NOW);
        if lib.is_null() {
            bail!(
                "unable to load {}. Install FUSE 3 on Linux",
                name.to_string_lossy()
            );
        }
        Ok(lib)
    }
}

mod linux;

fn load() -> Result<(Main, Buffer)> {
    let lib = library()?;
    unsafe {
        let main = libc::dlsym(lib, c"fuse_main_real".as_ptr());
        let context = libc::dlsym(lib, c"fuse_get_context".as_ptr());
        if main.is_null() || context.is_null() {
            bail!("incompatible FUSE library");
        }
        let _ = GET_CONTEXT.set(std::mem::transmute::<Buffer, GetContext>(context));
        Ok((std::mem::transmute::<Buffer, Main>(main), lib))
    }
}

unsafe fn fuse_get_context() -> *const FuseContext {
    unsafe { GET_CONTEXT.get().expect("FUSE runtime initialized")() }
}

struct Mount {
    entries: Option<Arc<linux::Entries>>,
    state: Shared,
    worker: OnceLock<Result<Worker>>,
}

extern "C" fn init(_conn: Buffer, cfg: Buffer) -> Buffer {
    // libfuse invokes init after daemonizing. Never start threads before fork.
    let mount = unsafe { (*fuse_get_context()).private_data.cast::<Mount>() };
    let m = unsafe { &*mount };
    if !cfg.is_null()
        && let Ok(mut fs) = m.state.lock()
    {
        if let Some(entries) = &m.entries {
            let reuse =
                cfg!(target_endian = "little") && fs.config.read_only() && fs.invalidate.is_some();
            unsafe { entries.init(_conn, cfg, reuse.then(|| fs.config.attribute_timeout())) };
            fs.keep_pages = reuse && entries.enabled() && !entries.zero_open();
            if entries.zero_open() && fs.config.lfs.enabled {
                fs.enable_probe_reuse();
            }
        } else if !fs.config.read_only() && !fs.config.attribute_timeout().is_zero() {
            // Without the reply filter, hard-link aliases could retain stale sizes.
            unsafe { linux::Entries::disable_attributes(cfg) };
            log::warn!("libfuse custom I/O unavailable, disabling writable metadata caching");
        }
    }
    let target = m.state.lock().ok().map(|fs| fs.config.mount.clone());
    let worker = Worker::start(m.state.clone());
    // The kernel mount exists and requests are served from here on. This
    // runs after daemonizing, so the report uses its own copy of stderr.
    if worker.is_ok()
        && let Some(target) = target
    {
        crate::startup::mounted(&target);
    }
    let _ = m.worker.set(worker);
    mount.cast()
}

fn call(mut f: impl FnMut(&mut Filesystem) -> io::Result<c_int>) -> c_int {
    // No unwinding across the C ABI. A poisoned state fails closed.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // The mount lives on the stack for the entire blocking fuse_main_real call.
        let m = unsafe { &*(*fuse_get_context()).private_data.cast::<Mount>() };
        if !matches!(m.worker.get(), Some(Ok(_))) {
            return -libc::EIO;
        }
        crate::worker::request(&m.state, &mut f)
            .unwrap_or_else(|e| -e.raw_os_error().unwrap_or(libc::EIO))
    }))
    .unwrap_or(-libc::EIO)
}

// All callback names are NUL-terminated for the duration of the request. Copy
// their bytes to preserve non-UTF-8 Git paths without borrowing past the call.
fn path(name: Name) -> PathBuf {
    let bytes = unsafe { CStr::from_ptr(name) }.to_bytes();
    Path::new(OsStr::from_bytes(bytes)).to_owned()
}

fn offset(value: off_t) -> io::Result<u64> {
    u64::try_from(value).map_err(|_| errno(libc::EINVAL))
}

extern "C" fn getattr(p: Name, out: *mut stat, fi: Info) -> c_int {
    call(|fs| {
        if !fi.is_null()
            && let Some(s) = fs.open_file_stat(unsafe { (*fi).fh })?
        {
            unsafe { out.write(s) };
            return Ok(0);
        }
        unsafe { out.write(fs.stat(&path(p))?) };
        Ok(0)
    })
}

extern "C" fn getxattr(p: Name, name: Name, out: *mut c_char, size: usize) -> c_int {
    call(|fs| {
        // Linux remembers ENOSYS for the entire connection. Only opt out
        // when no client needs GETXATTR, including the first size probe.
        if !fs.config.search_xattrs() {
            return Err(errno(libc::ENOSYS));
        }
        let query = unsafe { CStr::from_ptr(name) }
            .to_bytes()
            .strip_prefix(crate::search::PREFIX.as_bytes())
            .ok_or_else(|| errno(libc::ENODATA))?;
        let query = std::str::from_utf8(query).map_err(|_| errno(libc::EINVAL))?;
        // The callback owns the path for the duration of this synchronous lookup.
        let bytes = unsafe { CStr::from_ptr(p) }.to_bytes();
        let dir = Path::new(OsStr::from_bytes(bytes));
        let result = fs.search(dir, unsafe { (*fuse_get_context()).uid }, query)?;
        if size != 0 {
            if size < result.len() {
                return Err(errno(libc::ERANGE));
            }
            // libfuse owns a writable buffer of size bytes for this request.
            unsafe { ptr::copy_nonoverlapping(result.as_ptr(), out.cast(), result.len()) };
        }
        Ok(result.len() as c_int)
    })
}

extern "C" fn search_ioctl(
    p: Name,
    command: u32,
    _arg: Buffer,
    _fi: Info,
    flags: u32,
    data: Buffer,
) -> c_int {
    const _: () = assert!(
        libc::_IOWR::<crate::search::ioctl::Frame>(0x47, 0x53) as u32
            == crate::search::ioctl::COMMAND
    );
    const FUSE_IOCTL_DIR: u32 = 1 << 4;
    const FUSE_IOCTL_UNRESTRICTED: u32 = 1 << 1;
    if command != crate::search::ioctl::COMMAND
        || flags & (FUSE_IOCTL_DIR | FUSE_IOCTL_UNRESTRICTED) != FUSE_IOCTL_DIR
        || p.is_null()
        || data.is_null()
    {
        return -libc::ENOTTY;
    }
    call(|fs| {
        let uid = unsafe { (*fuse_get_context()).uid };
        // Only a restricted _IOWR command supplies a full libfuse-owned
        // input/output frame. Never dereference the caller's raw argument.
        let frame = unsafe { &mut *data.cast::<crate::search::ioctl::Frame>() };
        search_page(fs, &path(p), uid, frame)
    })
}

fn search_page(
    fs: &mut Filesystem,
    dir: &Path,
    uid: u32,
    frame: &mut crate::search::ioctl::Frame,
) -> io::Result<c_int> {
    use crate::search::ioctl::{HEADER, PAYLOAD, REPLY, REQUEST};
    use sha2::{Digest, Sha256};

    if &frame[..4] != REQUEST {
        return Err(errno(libc::EINVAL));
    }
    let offset = usize::from(frame[4]) * PAYLOAD;
    let query = std::str::from_utf8(&frame[6..6 + usize::from(frame[5])])
        .map_err(|_| errno(libc::EINVAL))?;
    let answer = fs.search(dir, uid, query)?;
    if offset >= answer.len() {
        return Err(errno(libc::EAGAIN));
    }
    let n = PAYLOAD.min(answer.len() - offset);
    frame.fill(0);
    frame[..4].copy_from_slice(REPLY);
    if answer.len() > PAYLOAD {
        frame[4..HEADER].copy_from_slice(&Sha256::digest(answer));
    }
    frame[HEADER..HEADER + n].copy_from_slice(&answer[offset..offset + n]);
    Ok(answer.len() as c_int)
}

extern "C" fn access(p: Name, mode: c_int) -> c_int {
    call(|fs| {
        fs.access(&path(p), mode)?;
        Ok(0)
    })
}

extern "C" fn opendir(_: Name, fi: Info) -> c_int {
    if !zero_open() {
        return 0;
    }
    call(|fs| {
        unsafe { (*fi).fh = fs.opendir() };
        Ok(0)
    })
}

extern "C" fn releasedir(p: Name, fi: Info) -> c_int {
    if zero_open() { release(p, fi) } else { 0 }
}

extern "C" fn readdir(
    p: Name,
    buf: Buffer,
    fill: Fill,
    off: off_t,
    _fi: Info,
    flags: c_int,
) -> c_int {
    call(|fs| {
        let dir = path(p);
        if zero_open() {
            const FUSE_READDIR_PLUS: c_int = 1;
            let plus = flags & FUSE_READDIR_PLUS != 0;
            let start = usize::try_from(off).map_err(|_| errno(libc::EINVAL))?;
            if let Some((names, refresh)) =
                fs.directory_page(unsafe { (*_fi).fh }, &dir, start, plus)?
            {
                return linux::fill_page(
                    fs,
                    &dir,
                    &names,
                    start,
                    plus,
                    refresh,
                    |item, attr, cookie, flags| unsafe { fill(buf, item, attr, cookie, flags) },
                );
            }
        }
        let names = fs.list(&dir)?;
        let entries = [OsStr::new("."), OsStr::new("..")]
            .into_iter()
            .chain(names.iter().map(|n| n.as_os_str()));
        // libfuse3 can paginate a single sorted listing with zero cookies.
        for name in entries {
            let item = CString::new(name.as_bytes())?;
            let full = unsafe { fill(buf, item.as_ptr(), ptr::null(), 0, 0) };
            if full != 0 {
                return Err(errno(libc::ENOMEM));
            }
        }
        Ok(0)
    })
}

extern "C" fn readlink(p: Name, out: *mut c_char, len: usize) -> c_int {
    call(|fs| {
        if len == 0 {
            return Err(errno(libc::EINVAL));
        }
        let target = fs.readlink(&path(p))?;
        let bytes = target.as_os_str().as_bytes();
        let size = bytes.len().min(len - 1);
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), out.cast(), size);
            out.add(size).write(0);
        }
        Ok(0)
    })
}

extern "C" fn mkdir(p: Name, mode: mode_t) -> c_int {
    call(|fs| {
        fs.mkdir(&path(p), mode)?;
        Ok(0)
    })
}
extern "C" fn unlink(p: Name) -> c_int {
    call(|fs| {
        fs.unlink(&path(p))?;
        Ok(0)
    })
}
extern "C" fn rmdir(p: Name) -> c_int {
    call(|fs| {
        fs.rmdir(&path(p))?;
        Ok(0)
    })
}
extern "C" fn rename(a: Name, b: Name, flags: u32) -> c_int {
    if flags != 0 {
        return -libc::EINVAL;
    }
    call(|fs| {
        fs.rename(&path(a), &path(b))?;
        Ok(0)
    })
}
extern "C" fn symlink(a: Name, b: Name) -> c_int {
    call(|fs| {
        fs.symlink(&path(a), &path(b))?;
        Ok(0)
    })
}
extern "C" fn link(a: Name, b: Name) -> c_int {
    call(|fs| {
        fs.link(&path(a), &path(b))?;
        Ok(0)
    })
}

extern "C" fn chmod(p: Name, mode: mode_t, _: Info) -> c_int {
    call(|fs| {
        fs.chmod(&path(p), mode)?;
        Ok(0)
    })
}
extern "C" fn chown(p: Name, uid: u32, gid: u32, _: Info) -> c_int {
    call(|fs| {
        fs.chown(&path(p), uid, gid)?;
        Ok(0)
    })
}

extern "C" fn utimens(p: Name, times: *const timespec, _: Info) -> c_int {
    call(|fs| {
        let times = if times.is_null() {
            [timespec {
                tv_sec: 0,
                tv_nsec: libc::UTIME_NOW as _,
            }; 2]
        } else {
            unsafe { times.cast::<[timespec; 2]>().read() }
        };
        fs.utimens(&path(p), times)?;
        Ok(0)
    })
}

extern "C" fn truncate(p: Name, len: off_t, fi: Info) -> c_int {
    call(|fs| {
        let handle = unsafe { fi.as_ref() }.map(|fi| fi.fh);
        fs.truncate(&path(p), offset(len)?, handle)?;
        Ok(0)
    })
}

extern "C" fn mknod(p: Name, mode: mode_t, _: dev_t) -> c_int {
    if mode & libc::S_IFMT != libc::S_IFREG {
        return -libc::EOPNOTSUPP;
    }
    call(|fs| {
        let id = fs.open(&path(p), libc::O_WRONLY, Some(mode))?;
        fs.release(id)?;
        Ok(0)
    })
}

fn zero_open() -> bool {
    // Called only inside a libfuse callback, while Mount is live.
    let m = unsafe { &*(*fuse_get_context()).private_data.cast::<Mount>() };
    m.entries.as_ref().is_some_and(|e| e.zero_open())
}

extern "C" fn open(p: Name, fi: Info) -> c_int {
    // Linux treats ENOSYS as a mount-wide handshake. All subsequent
    // reads have fh=0 and the kernel retains pages across opens.
    if zero_open() {
        return -libc::ENOSYS;
    }
    call(|fs| {
        let fi = unsafe { &mut *fi };
        fi.fh = fs.open(&path(p), fi.flags, None)?;
        // Linux libfuse3 fuse_file_info.noflush. A read-only flush is a
        // no-op. RELEASE still runs and writable handles still sync on close.
        #[cfg(target_endian = "little")]
        if fi.flags & (libc::O_ACCMODE | libc::O_TRUNC | libc::O_CREAT | libc::O_APPEND)
            == libc::O_RDONLY
        {
            fi.bits |= 1 << 7;
            // fuse_file_info.keep_cache applies only to this open. The
            // worker revokes reuse before invalidating changed paths.
            if fs.keep_pages {
                fi.bits |= 1 << 2;
            }
        }
        Ok(0)
    })
}
extern "C" fn create(p: Name, mode: mode_t, fi: Info) -> c_int {
    call(|fs| {
        let fi = unsafe { &mut *fi };
        fi.fh = fs.open(&path(p), fi.flags, Some(mode))?;
        Ok(0)
    })
}

extern "C" fn read(_p: Name, buf: *mut c_char, len: usize, off: off_t, fi: Info) -> c_int {
    if len == 0 {
        return 0;
    }
    call(|fs| {
        // FUSE owns the request buffer and the associated file-info record.
        let dst = unsafe { slice::from_raw_parts_mut(buf.cast(), len) };
        if zero_open() {
            return Ok(fs.read_path(&path(_p), dst, offset(off)?)? as c_int);
        }
        Ok(fs.read(unsafe { (*fi).fh }, dst, offset(off)?)? as c_int)
    })
}
extern "C" fn write(_: Name, buf: *const c_char, len: usize, off: off_t, fi: Info) -> c_int {
    if len == 0 {
        return 0;
    }
    call(|fs| {
        let src = unsafe { slice::from_raw_parts(buf.cast(), len) };
        Ok(fs.write(unsafe { (*fi).fh }, src, offset(off)?)? as c_int)
    })
}
extern "C" fn release(_: Name, fi: Info) -> c_int {
    call(|fs| {
        fs.release(unsafe { (*fi).fh })?;
        Ok(0)
    })
}
extern "C" fn flush(_: Name, fi: Info) -> c_int {
    // With no OPEN reply we cannot set noflush. Linux remembers ENOSYS
    // independently for FLUSH, which is a no-op on a read-only mount.
    if zero_open() {
        return -libc::ENOSYS;
    }
    call(|fs| {
        fs.flush(unsafe { (*fi).fh }, false, false)?;
        Ok(0)
    })
}
extern "C" fn fsync(_: Name, datasync: c_int, fi: Info) -> c_int {
    if zero_open() {
        return 0;
    }
    call(|fs| {
        fs.flush(unsafe { (*fi).fh }, true, datasync != 0)?;
        Ok(0)
    })
}
extern "C" fn statfs(_: Name, out: *mut statvfs) -> c_int {
    call(|fs| {
        let dir = CString::new(fs.root.as_os_str().as_bytes())?;
        if unsafe { libc::statvfs(dir.as_ptr(), out) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(0)
    })
}

const OPERATIONS: Operations = Operations {
    getattr,
    readlink,
    mknod,
    mkdir,
    unlink,
    rmdir,
    symlink,
    rename,
    link,
    chmod,
    chown,
    truncate,
    open,
    read,
    write,
    statfs,
    flush,
    release,
    fsync,
    setxattr: None,
    getxattr,
    listxattr: None,
    removexattr: None,
    opendir,
    readdir,
    releasedir,
    fsyncdir: None,
    init,
    destroy: None,
    access,
    create,
    lock: None,
    utimens,
    bmap: None,
    ioctl: None,
};

fn operations(cfg: &Config) -> Operations {
    Operations {
        ioctl: cfg.search_ioctl.then_some(search_ioctl),
        ..OPERATIONS
    }
}

pub fn mount(fs: Filesystem, cfg: &Config) -> Result<()> {
    let (fuse_main_real, _lib) = load()?;
    let api = linux::Api::load(_lib);
    let managed = api.is_some();
    let ttl = cfg.initial_attribute_timeout().as_secs_f64();
    // Linux init enables positive entry caching only after negotiating expiry.
    let (attr, entry) = if managed {
        (ttl, 0.0)
    } else {
        log::warn!("libfuse lacks the notification API, disabling metadata caching");
        (0.0, 0.0)
    };
    let mut args = vec![
        c"gitfs".to_owned(),
        CString::new(format!(
            "-ofsname=gitfs,subtype=gitfs,default_permissions,attr_timeout={attr},entry_timeout={entry}"
        ))?,
    ];
    if cfg.singlethread && !managed {
        args.push(c"-s".to_owned());
    }
    if cfg.foreground && !managed {
        args.push(c"-f".to_owned());
    }
    if cfg.debug {
        args.push(c"-d".to_owned());
    }
    if cfg.allow_other {
        args.push(c"-oallow_other".to_owned());
    }
    if cfg.allow_root {
        args.push(c"-oallow_root".to_owned());
    }
    for flag in &cfg.mount_flags {
        args.push(CString::new(format!("-o{flag}"))?);
    }
    if !managed {
        args.push(CString::new(cfg.mount.as_os_str().as_bytes())?);
    }
    let mut strings: Vec<_> = args.into_iter().map(CString::into_bytes_with_nul).collect();
    let mut argv: Vec<*mut c_char> = strings.iter_mut().map(|s| s.as_mut_ptr().cast()).collect();
    let argc = argv.len() as c_int;
    argv.push(ptr::null_mut());
    let mut mount = Mount {
        entries: None,
        state: Arc::new(Mutex::new(fs)),
        worker: OnceLock::new(),
    };
    // Both loops block until all callbacks have joined.
    let fallback = |mount: &mut Mount, argv: *mut *mut c_char| unsafe {
        fuse_main_real(
            argc,
            argv,
            &operations(cfg),
            size_of::<Operations>(),
            ptr::from_mut(mount).cast(),
        )
    };
    let rc = match api {
        Some(api) => api.serve(&mut mount, cfg, argc, argv.as_mut_ptr())?,
        None => fallback(&mut mount, argv.as_mut_ptr()),
    };
    if let Some(worker) = mount.worker.into_inner() {
        worker?.finish().context("shutdown sync failed")?;
    } else {
        bail!("FUSE did not initialize (exit {rc})");
    }
    if rc != 0 {
        bail!("FUSE exited with status {rc}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, mem::offset_of};

    #[test]
    fn directory_ioctl_enforces_search_scope_and_validates_frames() {
        use crate::search::ioctl::{HEADER, REPLY, REQUEST};
        let mut f = crate::tests::fixture("search_index=.,search_transport=ioctl");
        let dir = Path::new("/current");
        let uid = f.fs.config.uid;
        let other = if uid == 1 { 2 } else { 1 };
        let mut request = [0; 4096];
        request[..4].copy_from_slice(REQUEST);
        request[5..14].copy_from_slice(b"\x08original");
        let mut check = |path, caller, mut frame| {
            search_page(&mut f.fs, path, caller, &mut frame)
                .unwrap_err()
                .raw_os_error()
                .unwrap()
        };
        assert_eq!(check(dir, other, request), libc::EACCES);
        assert_eq!(check(Path::new("/history"), uid, request), libc::ENODATA);
        for (byte, value, code) in [
            (0, 0, libc::EINVAL),
            (4, 1, libc::EAGAIN),
            (5, 0, libc::EINVAL),
            (5, 238, libc::EINVAL),
            (6, 255, libc::EINVAL),
        ] {
            let mut bad = request;
            bad[byte] = value;
            assert_eq!(check(dir, uid, bad), code);
        }
        let n = search_page(&mut f.fs, dir, uid, &mut request).unwrap() as usize;
        assert_eq!(&request[..4], REPLY);
        assert_eq!(&request[HEADER..HEADER + n], br#"["file"]"#);
        assert!(request[HEADER + n..].iter().all(|&b| b == 0));
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn fuse_layout() {
        // Offsets from libfuse3 headers.
        assert_eq!(offset_of!(FuseContext, private_data), 24);
        let expected = (16, 96, 192, 216, 256, 272);
        assert_eq!(
            (
                offset_of!(FileInfo, fh),
                offset_of!(Operations, open),
                offset_of!(Operations, readdir),
                offset_of!(Operations, init),
                offset_of!(Operations, utimens),
                offset_of!(Operations, ioctl)
            ),
            expected
        );
    }

    thread_local! {
        static CONTEXT: Cell<*const FuseContext> = const { Cell::new(ptr::null()) };
    }
    unsafe extern "C" fn context() -> *const FuseContext {
        CONTEXT.get()
    }

    #[test]
    fn callbacks_round_trip_without_kernel_mount() {
        let f = crate::tests::fixture("merge_timeout=60");
        let mut mount = Mount {
            entries: None,
            state: Arc::new(Mutex::new(f.fs)),
            worker: OnceLock::new(),
        };
        let ctx = FuseContext {
            fuse: ptr::null_mut(),
            uid: 0,
            gid: 0,
            pid: 0,
            private_data: ptr::from_mut(&mut mount).cast(),
        };
        GET_CONTEXT.set(context).unwrap();
        CONTEXT.set(&ctx);
        let data = (OPERATIONS.init)(ptr::null_mut(), ptr::null_mut());
        assert_eq!(data, ctx.private_data);
        let mut info = FileInfo {
            flags: libc::O_RDWR,
            ..unsafe { std::mem::zeroed() }
        };
        let name = c"/current/from-fuse".as_ptr();
        assert_eq!((OPERATIONS.create)(name, 0o644, &mut info), 0);
        assert_ne!(info.fh, 0);
        assert_eq!(
            (OPERATIONS.write)(name, b"file".as_ptr().cast(), 4, 0, &mut info),
            4
        );
        let mut buf = [0u8; 10];
        assert_eq!(
            (OPERATIONS.read)(name, buf.as_mut_ptr().cast(), 10, 1, &mut info),
            3
        );
        assert_eq!(&buf[..3], b"ile");
        assert_eq!((OPERATIONS.fsync)(name, 0, &mut info), 0);
        assert_eq!((OPERATIONS.release)(name, &mut info), 0);
        assert_eq!((OPERATIONS.release)(name, &mut info), -libc::EBADF);
        #[cfg(target_endian = "little")]
        for (flags, reuse, noflush) in [
            (libc::O_RDONLY, false, true),
            (libc::O_RDONLY, true, true),
            (libc::O_WRONLY, true, false),
            (libc::O_RDWR, true, false),
            (libc::O_WRONLY | libc::O_APPEND, true, false),
        ] {
            mount.state.lock().unwrap().keep_pages = reuse;
            let mut handle = FileInfo {
                flags,
                ..unsafe { std::mem::zeroed() }
            };
            assert_eq!((OPERATIONS.open)(name, &mut handle), 0);
            assert_eq!(handle.bits & (1 << 7) != 0, noflush);
            assert_eq!(handle.bits & (1 << 2) != 0, noflush && reuse);
            assert_eq!((OPERATIONS.release)(name, &mut handle), 0);
        }
        assert_eq!(
            (OPERATIONS.mkdir)(c"/history/forbidden".as_ptr(), 0o755),
            -libc::EROFS
        );
        assert_eq!(
            (OPERATIONS.access)(c"/current/.git".as_ptr(), 0),
            -libc::ENOENT
        );
        let mut stat = std::mem::MaybeUninit::uninit();
        let rc = (OPERATIONS.getattr)(name, stat.as_mut_ptr(), ptr::null_mut());
        assert_eq!(rc, 0);
        assert_eq!(unsafe { stat.assume_init() }.st_size, 4);
        CONTEXT.set(ptr::null());
        mount
            .worker
            .into_inner()
            .unwrap()
            .unwrap()
            .finish()
            .unwrap();
    }
}
