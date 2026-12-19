//! Use the same private Unix socket as status and sync. The Swift extension
//! doesn't need access to the index or to the identity of the caller.
use super::{MAX_QUERY, MAX_RESULT};
use crate::{control, fs::errno, worker};
use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) struct Reader {
    dir: PathBuf,
    buf: Vec<u8>,
}

impl Reader {
    pub(super) fn new(dir: &Path, _repeated: bool) -> io::Result<Self> {
        Ok(Self {
            dir: dir.canonicalize()?,
            buf: Vec::new(),
        })
    }

    pub(super) fn read(&mut self, query: &str) -> io::Result<&[u8]> {
        // One connection per query so an idle --stdin never blocks sync.
        let (mut client, mount) = control::connect(&self.dir).map_err(io::Error::other)?;
        let path = Path::new("/").join(self.dir.strip_prefix(mount).unwrap());
        let path = path.as_os_str().as_bytes();
        let timeout = Some(Duration::from_secs(5));
        client.set_read_timeout(timeout)?;
        client.set_write_timeout(timeout)?;
        // Q, path length (u16), query length (u8), path and query bytes.
        self.buf.clear();
        self.buf.push(b'Q');
        self.buf
            .extend_from_slice(&(path.len() as u16).to_be_bytes());
        self.buf.push(query.len() as u8);
        self.buf.extend_from_slice(path);
        self.buf.extend_from_slice(query.as_bytes());
        client.write_all(&self.buf)?;

        // A negative length carries the server's errno.
        let mut header = [0; 4];
        client.read_exact(&mut header)?;
        let len = i32::from_be_bytes(header);
        if len < 0 {
            return Err(errno(len.checked_neg().unwrap_or(libc::EIO)));
        }
        if !(2..=MAX_RESULT as i32).contains(&len) {
            return Err(errno(libc::EIO));
        }
        self.buf.resize(len as usize, 0);
        client.read_exact(&mut self.buf)?;
        Ok(&self.buf)
    }
}

fn lookup(client: &mut UnixStream, state: &worker::Shared) -> io::Result<Vec<u8>> {
    // Take the effective UID from the kernel, never from the message.
    let (mut uid, mut gid) = (0, 0);
    if unsafe { libc::getpeereid(client.as_raw_fd(), &mut uid, &mut gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut header = [0; 3];
    client.read_exact(&mut header)?;
    let path_len = u16::from_be_bytes([header[0], header[1]]) as usize;
    let query_len = header[2] as usize;
    if !(1..=libc::PATH_MAX as usize).contains(&path_len) || !(1..=MAX_QUERY).contains(&query_len) {
        return Err(errno(libc::EINVAL));
    }
    let mut request = vec![0; path_len + query_len];
    client.read_exact(&mut request)?;
    let (path, query) = request.split_at(path_len);
    let path = Path::new(OsStr::from_bytes(path));
    let query = std::str::from_utf8(query).map_err(|_| errno(libc::EINVAL))?;
    // Release the filesystem lock before writing to a potentially slow client.
    worker::request(state, |fs| fs.search(path, uid, query).map(<[u8]>::to_vec))
}

pub(crate) fn respond(mut client: UnixStream, state: &worker::Shared) -> io::Result<()> {
    match lookup(&mut client, state) {
        Ok(answer) => {
            client.write_all(&(answer.len() as i32).to_be_bytes())?;
            client.write_all(&answer)
        }
        Err(e) => client.write_all(&(-e.raw_os_error().unwrap_or(libc::EIO)).to_be_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{fixture, upstream};
    use std::{
        fs,
        sync::{Arc, Mutex},
    };

    #[test]
    fn socket_search_uses_the_checkout_and_refreshes_after_sync() {
        let f = fixture("ro,current_path=live,search_index=.,fetch_timeout=60");
        let cfg = f.fs.config.clone();
        // Only the mount's directory layout is simulated. The empty
        // directory cannot produce a match by scanning on the client.
        let live = cfg.mount.join("live");
        fs::create_dir(&live).unwrap();
        let worker = worker::Worker::start(Arc::new(Mutex::new(f.fs))).unwrap();
        let mut reader = Reader::new(&live, true).unwrap();
        let mut wrong = Reader::new(&cfg.mount, false).unwrap();
        assert_eq!(
            wrong.read("original").unwrap_err().raw_os_error(),
            Some(libc::ENODATA)
        );
        assert_eq!(reader.read("original").unwrap(), br#"["file"]"#);
        assert_eq!(reader.read("changed").unwrap(), b"[]");
        let remote = git2::Repository::open(&cfg.remote).unwrap();
        upstream(&remote, &[("file", Some(b"changed"))]);
        let (mut client, _) = control::connect(&live).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        client.write_all(b"W").unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("OK "), "{response}");
        assert_eq!(reader.read("original").unwrap(), b"[]");
        assert_eq!(reader.read("changed").unwrap(), br#"["file"]"#);
        worker.finish().unwrap();
        assert!(reader.read("changed").is_err());
    }

    #[test]
    fn root_index_rejects_malformed_requests_and_keeps_serving() {
        let f = fixture("ro,current_path=/,search_index=.");
        let mut reader = Reader::new(&f.fs.config.mount, false).unwrap();
        let worker = worker::Worker::start(Arc::new(Mutex::new(f.fs))).unwrap();
        for bad in ["", "a\0b", &"x".repeat(MAX_QUERY + 1)] {
            assert!(reader.read(bad).is_err());
        }
        assert_eq!(reader.read("orig").unwrap(), br#"["file"]"#);
        worker.finish().unwrap();
    }

    #[test]
    #[ignore = "requires the gitfs executable built by make test-protocol"]
    fn search_cli() {
        use std::process::{Command, Stdio};

        let cli = std::env::var_os("GITFS_TEST_CLI").unwrap();
        let f = fixture("ro,search_index=notes");
        let dir = f.fs.config.mount.join("current/notes");
        fs::create_dir_all(&dir).unwrap();
        let source = f.fs.root.join("notes");
        fs::create_dir(&source).unwrap();
        let names = (0..400)
            .map(|id| format!("note-{id:04}.md"))
            .collect::<Vec<_>>();
        for name in &names {
            fs::write(source.join(name), "memorie comună").unwrap();
        }
        let expected = serde_json::to_string(&names).unwrap();
        assert!(expected.len() > 4096);
        let worker = worker::Worker::start(Arc::new(Mutex::new(f.fs))).unwrap();
        let once = Command::new(&cli)
            .arg("search")
            .arg(&dir)
            .arg("comună")
            .output()
            .unwrap();
        assert!(once.status.success(), "{once:?}");
        assert_eq!(
            String::from_utf8(once.stdout).unwrap(),
            format!("{expected}\n")
        );

        let mut child = Command::new(&cli)
            .args(["search", "--stdin"])
            .arg(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"memorie\r\nMemorie\nmemorie\n")
            .unwrap();
        let repeated = child.wait_with_output().unwrap();
        assert!(repeated.status.success());
        assert_eq!(
            String::from_utf8(repeated.stdout).unwrap(),
            format!("{expected}\n[]\n{expected}\n")
        );
        worker.finish().unwrap();
    }
}
