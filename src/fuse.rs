//! The high-level FUSE ABI is path based. macFUSE exposes the 2.9 interface,
//! Linux uses 3.x. Only the stable prefixes through fh, private_data and
//! utimens are used here. fuse_main_real accepts the actual operations size.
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
    time::Instant,
};

#[repr(C)]
struct FileInfo {
    flags: c_int,
    #[cfg(target_os = "macos")]
    fh_old: libc::c_ulong,
    #[cfg(target_os = "macos")]
    writepage: c_int,
    bits: u32,
    #[cfg(target_os = "linux")]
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
#[cfg(target_os = "macos")]
type Fill = unsafe extern "C" fn(Buffer, Name, *const stat, off_t) -> c_int;
#[cfg(target_os = "linux")]
type Fill = unsafe extern "C" fn(Buffer, Name, *const stat, off_t, c_int) -> c_int;

// Keep entries in fuse.h order, including the unimplemented slots. The library
// zero-initializes optional operations following this prefix.
#[repr(C)]
struct Operations {
    #[cfg(target_os = "linux")]
    getattr: extern "C" fn(Name, *mut stat, Info) -> c_int,
    #[cfg(target_os = "macos")]
    getattr: extern "C" fn(Name, *mut stat) -> c_int,
    readlink: extern "C" fn(Name, *mut c_char, usize) -> c_int,
    #[cfg(target_os = "macos")]
    getdir: Unused,
    mknod: extern "C" fn(Name, mode_t, dev_t) -> c_int,
    mkdir: extern "C" fn(Name, mode_t) -> c_int,
    unlink: extern "C" fn(Name) -> c_int,
    rmdir: extern "C" fn(Name) -> c_int,
    symlink: extern "C" fn(Name, Name) -> c_int,
    #[cfg(target_os = "linux")]
    rename: extern "C" fn(Name, Name, u32) -> c_int,
    #[cfg(target_os = "macos")]
    rename: extern "C" fn(Name, Name) -> c_int,
    link: extern "C" fn(Name, Name) -> c_int,
    #[cfg(target_os = "linux")]
    chmod: extern "C" fn(Name, mode_t, Info) -> c_int,
    #[cfg(target_os = "macos")]
    chmod: extern "C" fn(Name, mode_t) -> c_int,
    #[cfg(target_os = "linux")]
    chown: extern "C" fn(Name, u32, u32, Info) -> c_int,
    #[cfg(target_os = "macos")]
    chown: extern "C" fn(Name, u32, u32) -> c_int,
    #[cfg(target_os = "linux")]
    truncate: extern "C" fn(Name, off_t, Info) -> c_int,
    #[cfg(target_os = "macos")]
    truncate: extern "C" fn(Name, off_t) -> c_int,
    #[cfg(target_os = "macos")]
    utime: Unused,
    open: extern "C" fn(Name, Info) -> c_int,
    read: extern "C" fn(Name, *mut c_char, usize, off_t, Info) -> c_int,
    write: extern "C" fn(Name, *const c_char, usize, off_t, Info) -> c_int,
    statfs: extern "C" fn(Name, *mut statvfs) -> c_int,
    flush: extern "C" fn(Name, Info) -> c_int,
    release: extern "C" fn(Name, Info) -> c_int,
    fsync: extern "C" fn(Name, c_int, Info) -> c_int,
    setxattr: Unused,
    #[cfg(target_os = "linux")]
    getxattr: extern "C" fn(Name, Name, *mut c_char, usize) -> c_int,
    #[cfg(target_os = "macos")]
    getxattr: Unused,
    listxattr: Unused,
    removexattr: Unused,
    #[cfg(target_os = "macos")]
    opendir: Unused,
    #[cfg(target_os = "linux")]
    opendir: extern "C" fn(Name, Info) -> c_int,
    #[cfg(target_os = "linux")]
    readdir: extern "C" fn(Name, Buffer, Fill, off_t, Info, c_int) -> c_int,
    #[cfg(target_os = "macos")]
    readdir: extern "C" fn(Name, Buffer, Fill, off_t, Info) -> c_int,
    #[cfg(target_os = "macos")]
    releasedir: Unused,
    #[cfg(target_os = "linux")]
    releasedir: extern "C" fn(Name, Info) -> c_int,
    fsyncdir: Unused,
    #[cfg(target_os = "linux")]
    init: extern "C" fn(Buffer, Buffer) -> Buffer,
    #[cfg(target_os = "macos")]
    init: extern "C" fn(Buffer) -> Buffer,
    destroy: Unused,
    access: extern "C" fn(Name, c_int) -> c_int,
    create: extern "C" fn(Name, mode_t, Info) -> c_int,
    #[cfg(target_os = "macos")]
    ftruncate: extern "C" fn(Name, off_t, Info) -> c_int,
    #[cfg(target_os = "macos")]
    fgetattr: Unused,
    lock: Unused,
    #[cfg(target_os = "linux")]
    utimens: extern "C" fn(Name, *const timespec, Info) -> c_int,
    #[cfg(target_os = "macos")]
    utimens: extern "C" fn(Name, *const timespec) -> c_int,
}

type Main =
    unsafe extern "C" fn(c_int, *mut *mut c_char, *const Operations, usize, Buffer) -> c_int;
type GetContext = unsafe extern "C" fn() -> *const FuseContext;
static GET_CONTEXT: OnceLock<GetContext> = OnceLock::new();

#[cfg(target_os = "macos")]
pub fn loaded() -> bool {
    GET_CONTEXT.get().is_some()
}

// Keep the runtime loaded for the lifetime of the process. Delaying the load
// also lets --help, --version and core tests run on hosts without FUSE.
fn library() -> Result<Buffer> {
    #[cfg(target_os = "linux")]
    let name = c"libfuse3.so.3";
    #[cfg(target_os = "macos")]
    let name = c"/usr/local/lib/libfuse.2.dylib";
    unsafe {
        let lib = libc::dlopen(name.as_ptr(), libc::RTLD_LOCAL | libc::RTLD_NOW);
        if lib.is_null() {
            bail!(
                "unable to load {}. Install FUSE 3 on Linux or macFUSE on macOS",
                name.to_string_lossy()
            );
        }
        Ok(lib)
    }
}

#[cfg(target_os = "linux")]
mod linux;

fn load() -> Result<(Main, Buffer)> {
    let lib = library()?;
    // Both entry points have these signatures on the two supported ABIs.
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
    #[cfg(target_os = "linux")]
    entries: Option<Arc<linux::Entries>>,
    state: Shared,
    worker: OnceLock<Result<Worker>>,
}

extern "C" fn init(_conn: Buffer, #[cfg(target_os = "linux")] cfg: Buffer) -> Buffer {
    // libfuse invokes init after daemonizing. Never start threads before fork.
    let mount = unsafe { (*fuse_get_context()).private_data.cast::<Mount>() };
    let m = unsafe { &*mount };
    #[cfg(target_os = "linux")]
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
    let _ = m.worker.set(Worker::start(m.state.clone()));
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
        // Open, read and nonzero truncate can request a missing payload before
        // making any changes. Release the mount lock for network I/O and
        // resolve the path again in case a checkout landed during download.
        for _ in 0..3 {
            let Ok(mut fs) = m.state.lock() else {
                return -libc::EIO;
            };
            fs.last_access = Instant::now();
            let e = match f(&mut fs) {
                Ok(rc) => return rc,
                Err(e) => e,
            };
            let Some(missing) = e
                .get_ref()
                .and_then(|e| e.downcast_ref::<crate::lfs::Missing>())
            else {
                return -e.raw_os_error().unwrap_or(libc::EIO);
            };
            let root = fs.root.clone();
            let cfg = fs.config.clone();
            drop(fs);
            if let Err(e) = missing.fetch(&root, &cfg) {
                log::error!("{missing}: {e:#}");
                return -libc::EIO;
            }
        }
        -libc::EAGAIN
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

extern "C" fn getattr(p: Name, out: *mut stat, #[cfg(target_os = "linux")] fi: Info) -> c_int {
    call(|fs| {
        #[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
extern "C" fn getxattr(p: Name, name: Name, out: *mut c_char, size: usize) -> c_int {
    call(|fs| {
        if fs.config.search_index.is_none() {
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

extern "C" fn access(p: Name, mode: c_int) -> c_int {
    call(|fs| {
        fs.access(&path(p), mode)?;
        Ok(0)
    })
}

#[cfg(target_os = "linux")]
extern "C" fn opendir(_: Name, fi: Info) -> c_int {
    if !zero_open() {
        return 0;
    }
    call(|fs| {
        unsafe { (*fi).fh = fs.opendir() };
        Ok(0)
    })
}

#[cfg(target_os = "linux")]
extern "C" fn releasedir(p: Name, fi: Info) -> c_int {
    if zero_open() { release(p, fi) } else { 0 }
}

extern "C" fn readdir(
    p: Name,
    buf: Buffer,
    fill: Fill,
    off: off_t,
    _fi: Info,
    #[cfg(target_os = "linux")] flags: c_int,
) -> c_int {
    call(|fs| {
        let dir = path(p);
        #[cfg(target_os = "linux")]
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
        // macFUSE 2.9 can split an entry in this mode, so retain its offsets.
        #[cfg(target_os = "macos")]
        let entries = entries.enumerate().skip(offset(off)? as usize);
        #[cfg(target_os = "linux")]
        for name in entries {
            let item = CString::new(name.as_bytes())?;
            let full = unsafe { fill(buf, item.as_ptr(), ptr::null(), 0, 0) };
            if full != 0 {
                return Err(errno(libc::ENOMEM));
            }
        }
        #[cfg(target_os = "macos")]
        for (i, name) in entries {
            let item = CString::new(name.as_bytes())?;
            if unsafe { fill(buf, item.as_ptr(), ptr::null(), (i + 1) as off_t) } != 0 {
                break;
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
        fs.mkdir(&path(p), mode_bits(mode))?;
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
extern "C" fn rename(a: Name, b: Name, #[cfg(target_os = "linux")] flags: u32) -> c_int {
    #[cfg(target_os = "linux")]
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

extern "C" fn chmod(p: Name, mode: mode_t, #[cfg(target_os = "linux")] _: Info) -> c_int {
    call(|fs| {
        fs.chmod(&path(p), mode_bits(mode))?;
        Ok(0)
    })
}
extern "C" fn chown(p: Name, uid: u32, gid: u32, #[cfg(target_os = "linux")] _: Info) -> c_int {
    call(|fs| {
        fs.chown(&path(p), uid, gid)?;
        Ok(0)
    })
}

extern "C" fn utimens(
    p: Name,
    times: *const timespec,
    #[cfg(target_os = "linux")] _: Info,
) -> c_int {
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

extern "C" fn truncate(p: Name, len: off_t, #[cfg(target_os = "linux")] fi: Info) -> c_int {
    #[cfg(target_os = "macos")]
    let fi = ptr::null_mut();
    ftruncate(p, len, fi)
}
extern "C" fn ftruncate(p: Name, len: off_t, fi: Info) -> c_int {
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
        let id = fs.open(&path(p), libc::O_WRONLY, Some(mode_bits(mode)))?;
        fs.release(id)?;
        Ok(0)
    })
}

#[cfg(target_os = "linux")]
fn zero_open() -> bool {
    // Called only inside a libfuse callback, while Mount is live.
    let m = unsafe { &*(*fuse_get_context()).private_data.cast::<Mount>() };
    m.entries.as_ref().is_some_and(|e| e.zero_open())
}

extern "C" fn open(p: Name, fi: Info) -> c_int {
    // Linux treats ENOSYS as a mount-wide handshake. All subsequent
    // reads have fh=0 and the kernel retains pages across opens.
    #[cfg(target_os = "linux")]
    if zero_open() {
        return -libc::ENOSYS;
    }
    call(|fs| {
        let fi = unsafe { &mut *fi };
        fi.fh = fs.open(&path(p), fi.flags, None)?;
        // Linux libfuse3 fuse_file_info.noflush. A read-only flush is a
        // no-op. RELEASE still runs and writable handles still sync on close.
        #[cfg(all(target_os = "linux", target_endian = "little"))]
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
        fi.fh = fs.open(&path(p), fi.flags, Some(mode_bits(mode)))?;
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
        #[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
    if zero_open() {
        return -libc::ENOSYS;
    }
    call(|fs| {
        fs.flush(unsafe { (*fi).fh }, false, false)?;
        Ok(0)
    })
}
extern "C" fn fsync(_: Name, datasync: c_int, fi: Info) -> c_int {
    #[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
    getxattr,
    #[cfg(target_os = "macos")]
    getxattr: None,
    listxattr: None,
    removexattr: None,
    #[cfg(target_os = "macos")]
    opendir: None,
    #[cfg(target_os = "linux")]
    opendir,
    readdir,
    #[cfg(target_os = "macos")]
    releasedir: None,
    #[cfg(target_os = "linux")]
    releasedir,
    fsyncdir: None,
    init,
    destroy: None,
    access,
    create,
    lock: None,
    utimens,
    #[cfg(target_os = "macos")]
    getdir: None,
    #[cfg(target_os = "macos")]
    utime: None,
    #[cfg(target_os = "macos")]
    ftruncate,
    #[cfg(target_os = "macos")]
    fgetattr: None,
};

pub fn mount(fs: Filesystem, cfg: &Config) -> Result<()> {
    let (fuse_main_real, _lib) = load()?;
    #[cfg(target_os = "linux")]
    let api = linux::Api::load(_lib);
    #[cfg(target_os = "linux")]
    let managed = api.is_some();
    #[cfg(target_os = "macos")]
    let managed = false;
    let ttl = cfg.initial_attribute_timeout().as_secs_f64();
    // Linux init enables positive entry caching only after negotiating expiry.
    let (attr, entry) = if managed {
        (ttl, 0.0)
    } else if cfg!(target_os = "linux") {
        log::warn!("libfuse lacks the notification API, disabling metadata caching");
        (0.0, 0.0)
    } else {
        (ttl, ttl)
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
        #[cfg(target_os = "linux")]
        entries: None,
        state: Arc::new(Mutex::new(fs)),
        worker: OnceLock::new(),
    };
    // Both loops block until all callbacks have joined.
    let fallback = |mount: &mut Mount, argv: *mut *mut c_char| unsafe {
        fuse_main_real(
            argc,
            argv,
            &OPERATIONS,
            size_of::<Operations>(),
            ptr::from_mut(mount).cast(),
        )
    };
    #[cfg(target_os = "linux")]
    let rc = match api {
        Some(api) => api.serve(&mut mount, cfg, argc, argv.as_mut_ptr())?,
        None => fallback(&mut mount, argv.as_mut_ptr()),
    };
    #[cfg(target_os = "macos")]
    let rc = fallback(&mut mount, argv.as_mut_ptr());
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

#[cfg(target_os = "macos")]
fn mode_bits(mode: mode_t) -> u32 {
    mode.into()
}
#[cfg(target_os = "linux")]
fn mode_bits(mode: mode_t) -> u32 {
    mode
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, mem::offset_of};

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn fuse_layout() {
        // Offsets from macFUSE 2.9 and libfuse3 headers.
        assert_eq!(offset_of!(FuseContext, private_data), 24);
        #[cfg(target_os = "macos")]
        let expected = (24, 112, 208, 232, 288);
        #[cfg(target_os = "linux")]
        let expected = (16, 96, 192, 216, 256);
        assert_eq!(
            (
                offset_of!(FileInfo, fh),
                offset_of!(Operations, open),
                offset_of!(Operations, readdir),
                offset_of!(Operations, init),
                offset_of!(Operations, utimens)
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
            #[cfg(target_os = "linux")]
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
        #[cfg(target_os = "macos")]
        let data = (OPERATIONS.init)(ptr::null_mut());
        #[cfg(target_os = "linux")]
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
        #[cfg(all(target_os = "linux", target_endian = "little"))]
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
        #[cfg(target_os = "macos")]
        let rc = (OPERATIONS.getattr)(name, stat.as_mut_ptr());
        #[cfg(target_os = "linux")]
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

#[cfg(all(test, target_os = "macos"))]
mod protocol;
