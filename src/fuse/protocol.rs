//! Drive macFUSE 2.9 through its public channel API without a kernel mount.
//! The real library parses requests, manages inodes, invokes the production
//! Operations table and serializes replies. This is separate from tests/mount.rs.
use super::*;
use crate::{
    logging,
    workflow::{Client, Project, git},
};
use std::{cell::RefCell, io::Write, process::Command};

#[repr(C)]
struct Args {
    argc: c_int,
    argv: *mut *const c_char,
    allocated: c_int,
}

type Process = unsafe extern "C" fn(Buffer, *const u8, usize, Buffer);
struct Session {
    session: Buffer,
    channel: Buffer,
    process: Process,
    sequence: u64,
}

thread_local! {
    static REPLY: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

// fuse_session_process synchronously sends the response on the calling thread.
unsafe extern "C" fn send(_: Buffer, iov: *const libc::iovec, count: usize) -> c_int {
    REPLY.with_borrow_mut(|out| {
        for v in unsafe { slice::from_raw_parts(iov, count) } {
            if v.iov_len != 0 {
                out.extend_from_slice(unsafe {
                    slice::from_raw_parts(v.iov_base.cast(), v.iov_len)
                });
            }
        }
    });
    0
}

fn run() {
    let project = Project::new();
    let (_checkout, fs) = project.filesystem();
    logging::init(&fs.config).unwrap();
    let mut mount = Mount {
        state: Arc::new(Mutex::new(fs)),
        worker: OnceLock::new(),
    };
    let _ = load().unwrap();
    let lib = library().unwrap();
    macro_rules! symbol {
        ($name:literal,$ty:ty) => {{
            let p = unsafe { libc::dlsym(lib, $name.as_ptr()) };
            assert!(!p.is_null(), "missing {:?}", $name);
            unsafe { std::mem::transmute::<Buffer, $ty>(p) }
        }};
    }
    let chan_new = symbol!(
        c"fuse_chan_new",
        unsafe extern "C" fn(*const Buffer, c_int, usize, Buffer) -> Buffer
    );
    let new = symbol!(
        c"fuse_new",
        unsafe extern "C" fn(Buffer, &mut Args, *const Operations, usize, Buffer) -> Buffer
    );
    let free_args = symbol!(c"fuse_opt_free_args", unsafe extern "C" fn(&mut Args));
    let session = symbol!(c"fuse_get_session", unsafe extern "C" fn(Buffer) -> Buffer);
    let process = symbol!(c"fuse_session_process", Process);
    let destroy = symbol!(c"fuse_destroy", unsafe extern "C" fn(Buffer));

    // No receive loop or device. fuse_chan_ops has receive, send, destroy.
    let ops = [ptr::null_mut(), send as Buffer, ptr::null_mut()];
    let channel = unsafe { chan_new(ops.as_ptr(), -1, 1 << 20, ptr::null_mut()) };
    assert!(!channel.is_null());
    let mut argv = [c"gitfs".as_ptr(), c"-d".as_ptr(), ptr::null()];
    let mut args = Args {
        argc: 2,
        argv: argv.as_mut_ptr(),
        allocated: 0,
    };
    let fuse = unsafe {
        new(
            channel,
            &mut args,
            &OPERATIONS,
            size_of::<Operations>(),
            ptr::from_mut(&mut mount).cast(),
        )
    };
    unsafe { free_args(&mut args) };
    assert!(!fuse.is_null());
    let mut client = Session {
        session: unsafe { session(fuse) },
        channel,
        process,
        sequence: 0,
    };
    let version = client.request(26, 0, &words(&[7, 19, 65536, 0])).unwrap();
    assert_eq!(&version[..8], words(&[7, 19]));
    assert_eq!(client.list("/"), ["current", "history"]);
    assert!(!client.list("/current").iter().any(|name| name == ".git"));
    project.exercise(&mut client);
    let mut snapshots = Vec::new();
    for day in client.list("/history") {
        for item in client.list(&format!("/history/{day}")) {
            snapshots.push(item.rsplit_once('-').unwrap().1.to_owned());
        }
    }
    let mut expected = git(&project.remote, &["rev-list", "main"])
        .lines()
        .map(|id| id[..10].to_owned())
        .collect::<Vec<_>>();
    snapshots.sort();
    expected.sort();
    assert_eq!(snapshots, expected);
    unsafe { destroy(fuse) };
    mount
        .worker
        .into_inner()
        .unwrap()
        .unwrap()
        .finish()
        .unwrap();
    if let Ok(path) = std::env::var("GITFS_TEST_BUNDLE") {
        assert!(Path::new(&path).is_absolute());
        git(
            &project.remote,
            &["bundle", "create", &path, "HEAD", "main"],
        );
        git(&project.remote, &["bundle", "verify", &path]);
    }
    eprintln!("Verified {} native macFUSE requests", client.sequence);
}

#[test]
#[ignore = "requires macFUSE 2.9 in /usr/local/lib"]
fn native_debug_merge() {
    // Isolate macFUSE's process-global context from the direct callback tests.
    // As in main(), finish cleanup before skipping the macFUSE process destructor.
    const CHILD: &str = "GITFS_PROTOCOL_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let result = std::panic::catch_unwind(run);
        io::stdout().flush().unwrap();
        io::stderr().flush().unwrap();
        unsafe { libc::_exit(i32::from(result.is_err())) }
    }
    let name = format!(
        "{}::native_debug_merge",
        module_path!().split_once("::").unwrap().1
    );
    let status = Command::new(std::env::current_exe().unwrap())
        .env(CHILD, "1")
        .args(["--ignored", "--nocapture", "--exact", &name])
        .status()
        .unwrap();
    assert!(status.success(), "native FUSE test failed: {status}");
}

// FUSE 7.19 native-endian wire format. Keep the aligned header, names and
// payloads separate so read/write sizes never include struct padding.
fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|x| x.to_ne_bytes()).collect()
}
fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_ne_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

impl Session {
    // A small reply buffer forces multiple READDIRs with nonzero offsets.
    fn list(&mut self, path: &str) -> Vec<String> {
        let inode = self.lookup(path).unwrap();
        let opened = self.request(27, inode, &words(&[0, 0])).unwrap();
        let dir = Handle {
            inode,
            id: u64_at(&opened, 0),
            flags: 0,
        };
        let mut names = vec![];
        let mut offset = 0;
        loop {
            let page = self.request(28, inode, &dir.io(offset, 128)).unwrap();
            if page.is_empty() {
                break;
            }
            let mut entries = page.as_slice();
            while !entries.is_empty() {
                let next = u64_at(entries, 8);
                assert!(next > offset);
                offset = next;
                let len = u32::from_ne_bytes(entries[16..20].try_into().unwrap()) as usize;
                let name = std::str::from_utf8(&entries[24..24 + len]).unwrap();
                if !matches!(name, "." | "..") {
                    names.push(name.to_owned());
                }
                entries = &entries[(24 + len).next_multiple_of(8)..];
            }
        }
        let mut body = dir.id.to_ne_bytes().to_vec();
        body.extend(words(&[0, 0, 0, 0]));
        self.request(29, inode, &body).unwrap();
        names
    }

    fn request(&mut self, opcode: u32, inode: u64, body: &[u8]) -> io::Result<Vec<u8>> {
        self.sequence += 1;
        let mut buf = words(&[40 + body.len() as u32, opcode]);
        buf.extend(self.sequence.to_ne_bytes());
        buf.extend(inode.to_ne_bytes());
        buf.extend(words(&[
            unsafe { libc::getuid() },
            unsafe { libc::getgid() },
            std::process::id(),
            0,
        ]));
        buf.extend(body);
        unsafe { (self.process)(self.session, buf.as_ptr(), buf.len(), self.channel) };
        let reply = REPLY.take();
        assert!(reply.len() >= 16, "missing reply for opcode {opcode}");
        assert_eq!(u64_at(&reply, 8), self.sequence);
        assert_eq!(
            u32::from_ne_bytes(reply[..4].try_into().unwrap()) as usize,
            reply.len()
        );
        let err = i32::from_ne_bytes(reply[4..8].try_into().unwrap());
        if err != 0 {
            return Err(io::Error::from_raw_os_error(-err));
        }
        Ok(reply[16..].to_vec())
    }

    fn lookup(&mut self, path: &str) -> io::Result<u64> {
        let mut inode = 1;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let name = CString::new(part).unwrap();
            let entry = self.request(1, inode, name.as_bytes_with_nul())?;
            inode = u64_at(&entry, 0);
        }
        Ok(inode)
    }

    fn parent(&mut self, path: &str) -> (u64, Vec<u8>) {
        let (dir, name) = path.rsplit_once('/').unwrap();
        (
            self.lookup(dir).unwrap(),
            CString::new(name).unwrap().into_bytes_with_nul(),
        )
    }
}

struct Handle {
    inode: u64,
    id: u64,
    flags: u32,
}
impl Handle {
    fn io(&self, offset: u64, len: usize) -> Vec<u8> {
        let mut data = self.id.to_ne_bytes().to_vec();
        data.extend(offset.to_ne_bytes());
        data.extend(words(&[len as u32, 0, 0, 0, self.flags, 0]));
        data
    }
}
impl Client for Session {
    type Handle = Handle;
    fn open(&mut self, path: &str, flags: i32) -> io::Result<Handle> {
        let flags = flags as u32;
        let (inode, id) = if flags & libc::O_CREAT as u32 != 0 {
            let (parent, name) = self.parent(path);
            let mut data = words(&[flags, 0o100644, 0, 0]);
            data.extend(name);
            let reply = self.request(35, parent, &data)?;
            // CREATE replies end with a 16-byte fuse_open_out.
            (u64_at(&reply, 0), u64_at(&reply, reply.len() - 16))
        } else {
            let inode = self.lookup(path)?;
            let reply = self.request(14, inode, &words(&[flags, 0]))?;
            (inode, u64_at(&reply, 0))
        };
        Ok(Handle { inode, id, flags })
    }
    fn read(&mut self, h: &Handle) -> Vec<u8> {
        self.request(15, h.inode, &h.io(0, 4096)).unwrap()
    }
    fn write(&mut self, h: &Handle, offset: u64, data: &[u8]) {
        let mut body = h.io(offset, data.len());
        body.extend(data);
        let reply = self.request(16, h.inode, &body).unwrap();
        assert_eq!(&reply[..4], words(&[data.len() as u32]));
        let mut sync = h.id.to_ne_bytes().to_vec();
        sync.extend(words(&[0, 0]));
        self.request(20, h.inode, &sync).unwrap();
    }
    fn close(&mut self, h: Handle) {
        let mut body = h.id.to_ne_bytes().to_vec();
        body.extend(words(&[h.flags, 0, 0, 0]));
        self.request(18, h.inode, &body).unwrap();
    }
    fn rename(&mut self, from: &str, to: &str) {
        let (old, name) = self.parent(from);
        let (new, target) = self.parent(to);
        let mut body = new.to_ne_bytes().to_vec();
        body.extend(name);
        body.extend(target);
        self.request(12, old, &body).unwrap();
    }
    fn unlink(&mut self, path: &str) {
        let (parent, name) = self.parent(path);
        self.request(10, parent, &name).unwrap();
    }
}
