//! Directory attributes work through Linux bind mounts, including in an
//! agent's isolated root without access to the mount's control socket.
use super::MAX_RESULT;
use libc::{EOPNOTSUPP, ERANGE, fgetxattr, ioctl as ctl};
use std::{
    ffi::CString,
    fs::OpenOptions,
    io,
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    path::Path,
};

// Shared with the dependency-free agent in benchmarks/memory/agent.rs.
#[path = "ioctl.rs"]
pub(crate) mod ioctl;
#[path = "reader.rs"]
mod reader;

fn can_probe(file: &std::fs::File) -> bool {
    let mut stat = std::mem::MaybeUninit::uninit();
    unsafe {
        libc::fstatfs(file.as_raw_fd(), stat.as_mut_ptr()) == 0
            && stat.assume_init().f_type == libc::FUSE_SUPER_MAGIC
    }
}

pub const PREFIX: &str = "user.gitfs.search.";
const _: () = assert!(super::MAX_QUERY + PREFIX.len() == 255);

pub(super) struct Reader(Mode);

enum Mode {
    Once(CString, Vec<u8>),
    Repeated(reader::Reader),
}

impl Reader {
    pub(super) fn new(dir: &Path, repeated: bool) -> io::Result<Self> {
        if repeated {
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY)
                .open(dir)?;
            Ok(Self(Mode::Repeated(reader::Reader::new(file))))
        } else {
            let path = CString::new(dir.as_os_str().as_bytes())?;
            Ok(Self(Mode::Once(path, vec![0; MAX_RESULT])))
        }
    }

    pub(super) fn read(&mut self, query: &str) -> io::Result<&[u8]> {
        let attr = CString::new(format!("{PREFIX}{query}"))?;
        match &mut self.0 {
            Mode::Repeated(reader) => reader.read(&attr),
            Mode::Once(path, buf) => {
                // A one-shot search needs only a single getxattr call.
                // The path, attribute and buffer stay live until it returns.
                let len = unsafe {
                    libc::getxattr(
                        path.as_ptr(),
                        attr.as_ptr(),
                        buf.as_mut_ptr().cast(),
                        buf.len(),
                    )
                };
                if len < 0 {
                    let err = io::Error::last_os_error();
                    if err.raw_os_error() != Some(EOPNOTSUPP) {
                        return Err(err);
                    }
                    let dir = Path::new(std::ffi::OsStr::from_bytes(path.as_bytes()));
                    let file = OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_DIRECTORY)
                        .open(dir)?;
                    if !can_probe(&file) {
                        return Err(err);
                    }
                    let n = reader::read_ioctl(&file, &attr, buf)?;
                    return Ok(&buf[..n]);
                }
                Ok(&buf[..len as usize])
            }
        }
    }
}
