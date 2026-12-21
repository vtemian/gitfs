use super::{EOPNOTSUPP, ERANGE, MAX_RESULT, can_probe, ctl, fgetxattr, ioctl};
use std::{fs::File, io, os::fd::AsRawFd};

// Keep the directory open, never the answer. A short reply should not
// require a 64 KiB kernel buffer. Retry ERANGE once at the protocol limit.
pub(super) struct Reader {
    file: File,
    buf: Vec<u8>,
    recent: [usize; 8],
    next: usize,
    use_ioctl: bool,
}

pub(super) fn read_ioctl(
    file: &File,
    attr: &std::ffi::CStr,
    buf: &mut Vec<u8>,
) -> io::Result<usize> {
    let query = attr
        .to_bytes()
        .strip_prefix(b"user.gitfs.search.")
        .ok_or(io::ErrorKind::InvalidInput)?;
    ioctl::fetch(query, buf, |frame| {
        let n = unsafe { ctl(file.as_raw_fd(), ioctl::COMMAND as _, frame.as_mut_ptr()) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(n as usize)
    })
}

impl Reader {
    const SMALL: usize = 4096;

    pub(super) fn new(file: File) -> Self {
        Self {
            file,
            buf: vec![0; Self::SMALL],
            recent: [Self::SMALL; 8],
            next: 0,
            use_ioctl: false,
        }
    }

    pub(super) fn read(&mut self, attr: &std::ffi::CStr) -> io::Result<&[u8]> {
        if self.use_ioctl {
            let n = read_ioctl(&self.file, attr, &mut self.buf)?;
            return Ok(&self.buf[..n]);
        }
        // Avoid two calls per large answer when result sizes alternate.
        // Only remember lengths, so checkout changes are always visible.
        let mut size = self.recent.iter().copied().max().unwrap();
        loop {
            let buffer = &mut self.buf[..size];
            let len = unsafe {
                fgetxattr(
                    self.file.as_raw_fd(),
                    attr.as_ptr(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                )
            };
            if len >= 0 {
                let n = len as usize;
                self.recent[self.next] = n.next_power_of_two().max(Self::SMALL);
                self.next = (self.next + 1) % self.recent.len();
                return Ok(&self.buf[..n]);
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(EOPNOTSUPP) && can_probe(&self.file) {
                self.use_ioctl = true;
                let n = read_ioctl(&self.file, attr, &mut self.buf)?;
                return Ok(&self.buf[..n]);
            }
            if err.raw_os_error() != Some(ERANGE) || size == MAX_RESULT {
                return Err(err);
            }
            self.buf.resize(MAX_RESULT, 0);
            size = MAX_RESULT;
        }
    }
}
