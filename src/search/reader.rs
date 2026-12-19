use super::{ERANGE, MAX_RESULT, fgetxattr};
use std::{fs::File, io, os::fd::AsRawFd};

// Keep the directory open, never the answer. A short reply should not
// require a 64 KiB kernel buffer. Retry ERANGE once at the protocol limit.
pub(super) struct Reader {
    file: File,
    buf: Vec<u8>,
    recent: [usize; 8],
    next: usize,
}

impl Reader {
    const SMALL: usize = 4096;

    pub(super) fn new(file: File) -> Self {
        Self {
            file,
            buf: vec![0; Self::SMALL],
            recent: [Self::SMALL; 8],
            next: 0,
        }
    }

    pub(super) fn read(&mut self, attr: &std::ffi::CStr) -> io::Result<&[u8]> {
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
            if err.raw_os_error() != Some(ERANGE) || size == MAX_RESULT {
                return Err(err);
            }
            self.buf.resize(MAX_RESULT, 0);
            size = MAX_RESULT;
        }
    }
}
