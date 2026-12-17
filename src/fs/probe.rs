//! On zero-message mounts, a pointer check often precedes the first READ.
//! Share only the result for an ordinary file. Pointer resolution and object
//! verification always stay on the normal LFS path.
use super::*;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    device: libc::dev_t,
    inode: libc::ino_t,
    size: libc::off_t,
    ctime: libc::time_t,
    nanos: libc::c_long,
}

impl From<&libc::stat> for Identity {
    fn from(s: &libc::stat) -> Self {
        Self {
            device: s.st_dev,
            inode: s.st_ino,
            size: s.st_size,
            ctime: s.st_ctime,
            nanos: s.st_ctime_nsec,
        }
    }
}

#[derive(Default)]
pub(super) struct Probes(HashMap<PathBuf, Probe>);

struct Probe {
    identity: Identity,
    started: Instant,
    bytes: Option<Box<[u8]>>,
}

pub(super) struct Pending {
    identity: Identity,
    started: Instant,
    bytes: Box<[u8]>,
}

impl Probes {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    pub fn inspect(
        &mut self,
        path: &Path,
        full: &Path,
        stat: &libc::stat,
    ) -> io::Result<Option<Pointer>> {
        let identity = Identity::from(stat);
        if self.0.get(path).is_some_and(|p| p.identity == identity) {
            return Ok(None);
        }
        self.0.remove(path);
        Pointer::probe(full, stat.st_size as u64, |data| {
            // READDIRPLUS can probe many files before the first READ.
            // Cap speculative data at 1 MiB plus keys and table overhead.
            if self.0.len() >= 1024 {
                self.clear();
            }
            self.0.insert(
                path.into(),
                Probe {
                    identity,
                    started: Instant::now(),
                    bytes: Some(data.into()),
                },
            );
        })
    }

    pub fn take(&mut self, path: &Path) -> Option<Pending> {
        let p = self.0.get_mut(path)?;
        Some(Pending {
            identity: p.identity,
            started: p.started,
            bytes: p.bytes.take()?,
        })
    }
}

impl Pending {
    pub fn read(
        self,
        full: &Path,
        ttl: Duration,
        buf: &mut [u8],
        offset: u64,
    ) -> io::Result<Option<usize>> {
        if self.started.elapsed() >= ttl {
            return Ok(None);
        }
        let stat = lstat(full)?;
        if stat.st_mode & libc::S_IFMT != libc::S_IFREG || Identity::from(&stat) != self.identity {
            return Ok(None);
        }
        let start = offset.min(self.bytes.len() as u64) as usize;
        let n = buf.len().min(self.bytes.len() - start);
        buf[..n].copy_from_slice(&self.bytes[start..start + n]);
        Ok(Some(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn plain_probes_are_single_use_and_rechecked_before_serving() {
        let mut f = crate::tests::fixture("ro");
        let fs = &mut f.fs;
        let path = Path::new("/current/note");
        let backing = fs.root.join("note");
        fs::write(&backing, [1; 1024]).unwrap();
        fs.stat(path).unwrap();
        assert!(fs.probes.is_none());
        fs.enable_probe_reuse();
        let mut buf = [0; 1024];
        fs.stat(path).unwrap();
        assert!(fs.probes.as_ref().unwrap().0.contains_key(path));
        assert_eq!(fs.read_path(path, &mut buf, 1000).unwrap(), 24);
        assert_eq!(&buf[..24], &[1; 24]);
        assert!(fs.probes.as_ref().unwrap().0[path].bytes.is_none());
        fs.stat(path).unwrap();
        assert!(fs.probes.as_ref().unwrap().0[path].bytes.is_none());

        // Prime a new probe, then replace the inode without changing size.
        fs.probes.as_mut().unwrap().clear();
        fs.stat(path).unwrap();
        fs::write(fs.root.join("replacement"), [2; 1024]).unwrap();
        fs::rename(fs.root.join("replacement"), &backing).unwrap();
        assert_eq!(fs.read_path(path, &mut buf, 0).unwrap(), 1024);
        assert_eq!(buf, [2; 1024]);

        fs.stat(path).unwrap();
        fs.probes.as_mut().unwrap().0.get_mut(path).unwrap().started -= Duration::from_secs(31);
        fs::remove_file(backing).unwrap();
        assert_eq!(
            fs.read_path(path, &mut buf, 0).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn pointer_and_oversize_files_are_never_returned_from_probes() {
        let mut f = crate::tests::fixture("ro,lfs_auto_fetch=false");
        let fs = &mut f.fs;
        fs.enable_probe_reuse();
        let path = Path::new("/current/blob");
        fs::write(fs.root.join("blob"), [0; 1025]).unwrap();
        fs.stat(path).unwrap();
        assert!(fs.probes.as_ref().unwrap().0.is_empty());
        fs::write(fs.root.join("blob"), [0; 130]).unwrap();
        fs.stat(path).unwrap();
        assert!(fs.probes.as_ref().unwrap().0.contains_key(path));
        fs::write(
            fs.root.join("replacement"),
            format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 10000\n",
                "a".repeat(64)
            ),
        )
        .unwrap();
        fs::rename(fs.root.join("replacement"), fs.root.join("blob")).unwrap();
        assert_eq!(fs.stat(path).unwrap().st_size, 10000);
        assert!(fs.probes.as_ref().unwrap().0.is_empty());
        assert!(fs.read_path(path, &mut [0; 16], 0).is_err());
    }
}
