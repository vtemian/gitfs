use super::MAX_RESULT;
use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io,
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    path::Path,
};

pub const PREFIX: &str = "user.gitfs.search.";
const _: () = assert!(super::MAX_QUERY + PREFIX.len() == 255);

enum Directory {
    Path(CString),
    Open(File),
}

// Keep the directory open, never the answer. A short reply should not
// require a 64 KiB kernel buffer. Retry ERANGE once at the protocol limit.
pub(super) struct Reader {
    dir: Directory,
    buf: Vec<u8>,
    recent: [usize; 8],
    next: usize,
}

impl Reader {
    const SMALL: usize = 4096;

    pub(super) fn new(dir: &Path, repeated: bool) -> io::Result<Self> {
        let (dir, size) = if repeated {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY)
                .open(dir)?;
            (Directory::Open(file), Self::SMALL)
        } else {
            // A one-shot search needs only a single getxattr call.
            (
                Directory::Path(CString::new(dir.as_os_str().as_bytes())?),
                MAX_RESULT,
            )
        };
        Ok(Self {
            dir,
            buf: vec![0; size],
            recent: [size; 8],
            next: 0,
        })
    }

    pub(super) fn read(&mut self, query: &str) -> io::Result<&[u8]> {
        let attr = CString::new(format!("{PREFIX}{query}"))?;
        // Avoid two calls per large answer when result sizes alternate.
        // Only remember lengths, so checkout changes are always visible.
        let mut size = self.recent.iter().copied().max().unwrap();
        loop {
            let buffer = &mut self.buf[..size];
            let dst = buffer.as_mut_ptr().cast();
            // The path or descriptor, attribute and output buffer stay live
            // for the duration of this synchronous syscall.
            let len = unsafe {
                match &self.dir {
                    Directory::Open(file) => {
                        libc::fgetxattr(file.as_raw_fd(), attr.as_ptr(), dst, size)
                    }
                    Directory::Path(path) => {
                        libc::getxattr(path.as_ptr(), attr.as_ptr(), dst, size)
                    }
                }
            };
            if len >= 0 {
                let n = len as usize;
                self.recent[self.next] = n.next_power_of_two().max(Self::SMALL);
                self.next = (self.next + 1) % self.recent.len();
                return Ok(&self.buf[..n]);
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::ERANGE) || size == MAX_RESULT {
                return Err(err);
            }
            self.buf.resize(MAX_RESULT, 0);
            size = MAX_RESULT;
        }
    }
}
