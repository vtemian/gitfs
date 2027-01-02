//! A security-scoped FSPathURLResource gives the sandboxed extension access
//! to one disposable directory, never to the checkout or Git credentials.
use super::operations::Request;
use crate::{
    fs::{CheckoutChanges, Filesystem, InvalidationFailure},
    worker::{self, Shared},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::json;
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    os::unix::{
        ffi::OsStrExt,
        fs::{OpenOptionsExt, PermissionsExt},
    },
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

pub(super) struct Endpoint {
    pub directory: tempfile::TempDir,
    listener: TcpListener,
    key: [u8; 64],
    notification_key: [u8; 64],
    notifications: Option<TcpStream>,
}

impl Endpoint {
    pub fn bind() -> io::Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("gitfs-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/private/tmp")?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let mut key = [0; 64];
        // Darwin fills the supplied writable buffer with random bytes.
        unsafe { libc::arc4random_buf(key.as_mut_ptr().cast(), key.len()) };
        let mut notification_key = [0; 64];
        unsafe {
            libc::arc4random_buf(notification_key.as_mut_ptr().cast(), notification_key.len())
        };
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(directory.path().join("session"))?;
        let session = json!({
            "port": listener.local_addr()?.port(), "key": STANDARD.encode(key),
            "notifications": STANDARD.encode(notification_key),
            "createHandle": true,
        });
        file.write_all(session.to_string().as_bytes())?;
        Ok(Self {
            directory,
            listener,
            key,
            notification_key,
            notifications: None,
        })
    }

    pub fn accept(&mut self) -> io::Result<Option<TcpStream>> {
        let (mut client, _) = match self.listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(e) => return Err(e),
        };
        client.set_nonblocking(false)?;
        client.set_nodelay(true)?;
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut proof = [0; 32];
        if client.read_exact(&mut proof).is_err() {
            return Ok(None);
        }
        // A cache-aware extension connects its notification socket first.
        // The operation socket must stay available for reentrant FSKit calls.
        if proof == self.notification_key[..32] && self.notifications.is_none() {
            let timeout = Some(Duration::from_secs(15));
            client.set_read_timeout(timeout)?;
            client.set_write_timeout(timeout)?;
            client.write_all(&self.notification_key[32..])?;
            self.notifications = Some(client);
            return Ok(None);
        }
        if proof != self.key[..32] {
            return Ok(None);
        }
        client.set_read_timeout(None)?;
        client.write_all(&self.key[32..])?;
        fs::remove_file(self.directory.path().join("session"))?;
        Ok(Some(client))
    }

    pub fn install_notifications(&mut self, fs: &mut Filesystem, operations: &Arc<TcpStream>) {
        let Some(stream) = self.notifications.take() else {
            return;
        };
        let current = Path::new("/").join(&fs.config.current);
        let history = Path::new("/").join(&fs.config.history);
        // Only the request loop owns the connection. The worker's final
        // sync after unmount must not depend on an unloaded extension.
        let active = Arc::downgrade(operations);
        // All branch workers share one stream. Keep each batch together
        // with its acknowledgement and any retries, outside the checkout lock.
        let stream = Mutex::new(stream);
        fs.invalidate = Some(Arc::new(move |changes| {
            let stream = stream.lock().map_err(|_| InvalidationFailure)?;
            if active.strong_count() == 0 {
                return Ok(false);
            }
            if let Err(error) = notify(&stream, &current, &history, changes) {
                let Some(client) = active.upgrade() else {
                    return Ok(false);
                };
                // Never accept writes after the sync worker has failed.
                log::error!("FSKit cache invalidation failed: {error}");
                let _ = client.shutdown(Shutdown::Both);
                return Err(InvalidationFailure);
            }
            Ok(true)
        }));
    }
}

// The worker waits for the extension before acknowledging sync. Send raw
// paths in bounded batches so even a large checkout fits in a channel frame.
fn notify(
    stream: &TcpStream,
    current: &Path,
    history: &Path,
    changes: CheckoutChanges,
) -> io::Result<()> {
    let (current, history) = (&changes.rebase(current), &changes.rebase(history));
    let paths = changes
        .current
        .iter()
        .map(|p| {
            if p.as_os_str().is_empty() {
                current.to_owned()
            } else {
                current.join(p)
            }
        })
        .chain((!changes.days.is_empty()).then(|| history.to_owned()))
        .chain(changes.days.iter().map(|day| history.join(day)));
    let mut batch = Vec::new();
    for path in paths {
        batch.push(STANDARD.encode(path.as_os_str().as_bytes()));
        if batch.len() == 512 {
            send_changes(stream, &batch)?;
            batch.clear();
        }
    }
    if !batch.is_empty() {
        send_changes(stream, &batch)?;
    }
    Ok(())
}

fn send_changes(mut stream: &TcpStream, paths: &[String]) -> io::Result<()> {
    let data = serde_json::to_vec(paths)?;
    // The kernel can decline a revoke while the vnode is busy. Only retry
    // explicit rejections. An I/O error leaves the stream out of frame.
    for delay in [0, 5, 25] {
        if delay != 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        stream.write_all(&(data.len() as u32).to_be_bytes())?;
        stream.write_all(&data)?;
        let mut ack = [0];
        stream.read_exact(&mut ack)?;
        match ack {
            [1] => return Ok(()),
            [0] => log::debug!("FSKit declined a cache update"),
            _ => return Err(io::Error::other("invalid cache update acknowledgement")),
        }
    }
    Err(io::Error::other("cache update rejected"))
}

// One outstanding request. A zero-length frame means orderly teardown.
// A lost connection is an error so that the checkout stays recoverable.
pub(super) fn serve(mut client: &TcpStream, state: &Shared) -> io::Result<()> {
    loop {
        let mut prefix = [0; 4];
        client.read_exact(&mut prefix)?;
        let size = u32::from_be_bytes(prefix) as usize;
        if size == 0 {
            return Ok(());
        }
        if size > 2 * 1024 * 1024 {
            return Err(io::Error::from_raw_os_error(libc::EMSGSIZE));
        }
        let mut frame = vec![0; size];
        client.read_exact(&mut frame)?;
        let request: Request = serde_json::from_slice(&frame)?;
        let result = worker::request(state, |fs| request.run(fs));
        let reply = match result {
            Ok(value) => json!({"value":value}),
            Err(err) => json!({"error":err.raw_os_error().unwrap_or(libc::EIO)}),
        };
        let mut bytes = serde_json::to_vec(&reply)?;
        if bytes.len() > 16 * 1024 * 1024 {
            bytes = serde_json::to_vec(&json!({"error":libc::EOVERFLOW}))?;
        }
        client.write_all(&(bytes.len() as u32).to_be_bytes())?;
        client.write_all(&bytes)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::fixture;

    fn connect(endpoint: &Endpoint, proof: &[u8]) -> TcpStream {
        // Unlike the mount supervisor, these tests call accept exactly once
        // per client. On macOS connect can return before accept is ready.
        endpoint.listener.set_nonblocking(false).unwrap();
        let mut client = TcpStream::connect(endpoint.listener.local_addr().unwrap()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        client.write_all(proof).unwrap();
        client
    }

    #[test]
    fn checkout_notifications_need_their_own_handshake_and_acknowledgement() {
        let mut endpoint = Endpoint::bind().unwrap();
        let mut client = connect(&endpoint, &endpoint.notification_key[..32]);
        assert!(endpoint.accept().unwrap().is_none());
        let mut proof = [0; 32];
        client.read_exact(&mut proof).unwrap();
        assert_eq!(proof, endpoint.notification_key[32..]);
        assert!(endpoint.directory.path().join("session").exists());
        let mut f = fixture("current_path=/,history_path=versions");
        let mut operations = connect(&endpoint, &endpoint.key[..32]);
        let connection = Arc::new(endpoint.accept().unwrap().unwrap());
        operations.read_exact(&mut proof).unwrap();
        endpoint.install_notifications(&mut f.fs, &connection);
        let notify = f.fs.invalidate.clone().unwrap();
        let read_batch = |mut client: &TcpStream| {
            let mut length = [0; 4];
            client.read_exact(&mut length).unwrap();
            let mut frame = vec![0; u32::from_be_bytes(length) as usize];
            client.read_exact(&mut frame).unwrap();
            let paths: Vec<String> = serde_json::from_slice(&frame).unwrap();
            assert_eq!(
                paths,
                ["/note", "/versions", "/versions/2026-12-20"].map(|p| STANDARD.encode(p))
            );
        };
        let changes = || CheckoutChanges {
            current: [Path::new("note").to_owned()].into(),
            days: ["2026-12-20".to_owned()].into(),
            branch: None,
        };
        let retry = notify.clone();
        let worker = std::thread::spawn(move || retry(changes()));
        read_batch(&client);
        client.write_all(&[0]).unwrap();
        assert!(!worker.is_finished());
        read_batch(&client);
        // A sibling branch cannot start its frame before this retry is acknowledged.
        let other = notify.clone();
        let (ready, started) = std::sync::mpsc::channel();
        let sibling = std::thread::spawn(move || {
            ready.send(()).unwrap();
            other(changes())
        });
        started.recv().unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        assert!(matches!(
            client.peek(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ));
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        client.write_all(&[1]).unwrap();
        assert!(worker.join().unwrap().unwrap());
        read_batch(&client);
        client.write_all(&[1]).unwrap();
        assert!(sibling.join().unwrap().unwrap());
        let worker = std::thread::spawn(move || notify(changes()));
        for _ in 0..3 {
            read_batch(&client);
            client.write_all(&[0]).unwrap();
        }
        assert!(worker.join().unwrap().is_err());
        assert_eq!(operations.read(&mut proof).unwrap(), 0);
        drop(connection);
        assert!(!f.fs.invalidate.unwrap()(CheckoutChanges::default()).unwrap());
    }

    #[test]
    fn one_time_session_rejects_strangers_and_bounds_frames() {
        let mut endpoint = Endpoint::bind().unwrap();
        let dir = endpoint.directory.path().to_owned();
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o077, 0);
        let stranger = connect(&endpoint, &[0; 32]);
        assert!(endpoint.accept().unwrap().is_none());
        drop(stranger);
        let mut client = connect(&endpoint, &endpoint.key[..32]);
        let connection = endpoint.accept().unwrap().unwrap();
        assert!(!dir.join("session").exists());
        let mut proof = [0; 32];
        client.read_exact(&mut proof).unwrap();
        assert_eq!(proof, endpoint.key[32..]);
        client.write_all(&u32::MAX.to_be_bytes()).unwrap();
        let f = fixture("");
        let state = Arc::new(Mutex::new(f.fs));
        assert_eq!(
            serve(&connection, &state).unwrap_err().raw_os_error(),
            Some(libc::EMSGSIZE)
        );
    }

    #[test]
    #[ignore = "requires the Swift client test executable"]
    fn swift_client() {
        use std::{env, process::Command};

        if env::var_os(super::super::CHILD).is_some() {
            run_client("merge_timeout=0.25");
            return;
        }
        run_client("foreground=true,merge_timeout=0.25");
        // Exercise the real child process and readiness socket. Wait for
        // the child to verify the final remote contents after unmount.
        let mut command = Command::new(env::current_exe().unwrap());
        command.args([
            "--ignored",
            "--exact",
            "fskit::channel::tests::swift_client",
            "--nocapture",
        ]);
        let mut process = super::super::launch_background(command).unwrap();
        assert!(process.wait().unwrap().success());
    }

    fn run_client(options: &str) {
        let f = fixture(&format!("{options},search_index=."));
        let cfg = f.fs.config.clone();
        // Give the CLI a mount path to resolve. All file I/O goes through Swift.
        let current = cfg.mount.join("current");
        std::fs::create_dir(&current).unwrap();
        assert!(!super::super::background(&cfg).unwrap());
        let endpoint = Endpoint::bind().unwrap();
        let mut child = std::process::Command::new(std::env::var_os("GITFS_SWIFT_TEST").unwrap())
            .arg(endpoint.directory.path())
            .arg(current)
            .stdin(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Substitute only the mount helper. Use the real Rust server, sync
        // worker and Swift volume, including the last push on disconnect.
        super::super::session(
            f.fs,
            &cfg,
            endpoint,
            &mut std::process::Command::new("/usr/bin/true"),
        )
        .unwrap();
        assert!(child.wait().unwrap().success());
        let repo = git2::Repository::open(&cfg.remote).unwrap();
        let tree = repo.head().unwrap().peel_to_tree().unwrap();
        let blob = repo
            .find_blob(tree.get_name("renamed").unwrap().id())
            .unwrap();
        assert_eq!(blob.content(), vec![0x7f; 1024 * 1024 + 8]);
        let accented = tree
            .get_path("abc/another gh\u{ed} folder/file.txt".as_ref())
            .unwrap();
        assert_eq!(
            repo.find_blob(accented.id()).unwrap().content(),
            b"accented"
        );
        assert!(tree.get_path("abc/gh\u{ed}".as_ref()).is_err());
        let restored = repo.find_blob(tree.get_name("file").unwrap().id()).unwrap();
        assert_eq!(restored.content(), b"original");
        let commit = repo.head().unwrap().peel_to_commit().unwrap();
        assert!(
            commit
                .parent(0)
                .unwrap()
                .tree()
                .unwrap()
                .get_name("file")
                .is_none()
        );
    }
}
