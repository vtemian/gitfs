//! Owner-only control channel. No control files in the mounted Git tree.
use crate::worker::{Event, Shared, lock};
use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use nix::unistd::Uid;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, DirBuilder},
    io::{ErrorKind, Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Parser)]
#[command(name = "gitfs")]
struct Commands {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print matching filenames as JSON from an indexed directory.
    Search {
        directory: PathBuf,
        #[arg(required_unless_present = "stdin")]
        query: Option<String>,
        /// Read one query per line, writing one JSON array per answer.
        #[arg(long, conflicts_with = "query")]
        stdin: bool,
    },
    /// Show local changes and the last known upstream state.
    Status {
        #[arg(default_value = ".")]
        mount: PathBuf,
    },
    /// Request immediate synchronization of a mounted branch.
    Sync {
        #[arg(default_value = ".")]
        mount: PathBuf,
        /// Wait for synchronization and report any automatically resolved conflicts.
        #[arg(long)]
        wait: bool,
    },
}

pub fn dispatch() -> Option<Result<()>> {
    match std::env::args_os().nth(1)?.to_str()? {
        "search" | "status" | "sync" => Some(client(Commands::parse().command)),
        _ => None,
    }
}

fn directory() -> Result<PathBuf> {
    let uid = Uid::effective().as_raw();
    let dir = PathBuf::from(format!("/tmp/gitfs-{uid}"));
    if let Err(e) = DirBuilder::new().mode(0o700).create(&dir)
        && e.kind() != ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    let metadata = fs::symlink_metadata(&dir)?;
    ensure!(
        metadata.is_dir() && metadata.uid() == uid && metadata.mode() & 0o077 == 0,
        "unsafe control directory {}",
        dir.display()
    );
    Ok(dir)
}

fn socket(dir: &Path, mount: &Path) -> PathBuf {
    dir.join(format!(
        "{:x}",
        Sha256::digest(mount.as_os_str().as_bytes())
    ))
}

fn client(command: Command) -> Result<()> {
    let (mount, op) = match command {
        Command::Search {
            directory, query, ..
        } => return crate::search::client(&directory, query.as_deref()),
        Command::Status { mount } => (mount, b'?'),
        Command::Sync { mount, wait: false } => (mount, b'S'),
        Command::Sync { mount, wait: true } => (mount, b'W'),
    };
    let path = mount.canonicalize().context("resolving mount path")?;
    let (mut stream, _) = connect(&path)?;
    stream.set_read_timeout(Some(Duration::from_secs(if op == b'W' { 120 } else { 5 })))?;
    stream.write_all(&[op])?;
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .context("waiting for GitFS response")?;
    if let Some(message) = response.strip_prefix("OK ") {
        println!("{message}");
        return Ok(());
    }
    bail!(
        "{}",
        response
            .strip_prefix("ERR ")
            .unwrap_or("mount stopped before replying")
    );
}

// Use the closest enclosing mount, including when given a subdirectory.
pub(crate) fn connect(path: &Path) -> Result<(UnixStream, &Path)> {
    let dir = directory()?;
    for ancestor in path.ancestors() {
        match UnixStream::connect(socket(&dir, ancestor)) {
            Ok(stream) => return Ok((stream, ancestor)),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => (),
            Err(e) => return Err(e.into()),
        }
    }
    bail!(
        "no GitFS control socket for {} under the current user",
        path.display()
    )
}

pub struct Server {
    path: PathBuf,
    thread: Option<JoinHandle<()>>,
    stopping: Arc<AtomicBool>,
}

impl Server {
    pub fn start(state: Shared, events: Sender<Event>) -> Result<Self> {
        // The mount point was canonicalized before startup. Looking it up here
        // would send a request to the filesystem that is still starting.
        let path = socket(&directory()?, &lock(&state)?.config.mount);
        let listener = match UnixListener::bind(&path) {
            Err(e)
                if e.kind() == ErrorKind::AddrInUse
                    && UnixStream::connect(&path)
                        .is_err_and(|e| e.kind() == ErrorKind::ConnectionRefused) =>
            {
                fs::remove_file(&path)?;
                UnixListener::bind(&path)?
            }
            result => result?,
        };
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let thread = thread::Builder::new()
            .name("gitfs-control".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(mut client) = incoming else { break };
                    let timeout = Some(Duration::from_secs(1));
                    if client.set_read_timeout(timeout).is_err()
                        || client.set_write_timeout(timeout).is_err()
                    {
                        continue;
                    }
                    let mut op = [0];
                    if client.read_exact(&mut op).is_err() {
                        continue;
                    }
                    match op[0] {
                        #[cfg(target_os = "macos")]
                        b'Q' => {
                            let _ = crate::search::respond(client, &state);
                        }
                        b'?' => match status(&state) {
                            Ok(message) => {
                                let _ = write!(client, "OK {message}");
                            }
                            Err(_) => {
                                let _ = write!(client, "ERR status unavailable");
                            }
                        },
                        b'S' | b'W' => {
                            if !lock(&state).is_ok_and(|fs| !fs.busy()) {
                                let _ = write!(client, "ERR close writable files before syncing");
                            } else if op[0] == b'W' {
                                let _ = events.send(Event::Sync(Some(Reply { client })));
                            } else if events.send(Event::Sync(None)).is_ok() {
                                let _ = write!(client, "OK sync requested");
                            }
                        }
                        _ => {}
                    }
                }
            })?;
        Ok(Self {
            path,
            thread: Some(thread),
            stopping,
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // Wake accept without a polling timer, then disconnect the listener.
        self.stopping.store(true, Ordering::Release);
        if UnixStream::connect(&self.path).is_ok() {
            let _ = self.thread.take().unwrap().join();
        }
        let _ = fs::remove_file(&self.path);
    }
}

pub struct Reply {
    client: UnixStream,
}

impl Reply {
    pub fn send(mut self, message: &str) -> bool {
        self.client.write_all(message.as_bytes()).is_ok()
    }
}

fn status(state: &Shared) -> Result<String> {
    let fs = lock(state)?;
    let branch = &fs.config.branch;
    let local = fs.repo.head()?.peel_to_commit()?.id();
    let remote = fs
        .repo
        .refname_to_id(&format!("refs/remotes/origin/{branch}"))?;
    let (ahead, behind) = fs.repo.graph_ahead_behind(local, remote)?;
    let progress = &fs.progress;
    let retry = progress
        .retry
        .map(|at| {
            format!(
                "{:.1}s",
                at.saturating_duration_since(Instant::now()).as_secs_f64()
            )
        })
        .unwrap_or_else(|| "none".into());
    let last_push = progress
        .last_push
        .map(|(id, via)| {
            if fs.config.fallback_url.is_some() {
                format!("{id} (confirmed via {via})")
            } else {
                id.to_string()
            }
        })
        .unwrap_or_else(|| "none this session".into());
    let storage = if fs.config.repo.is_some() {
        "persistent"
    } else {
        "temporary"
    };
    let history = if fs.repo.is_shallow() {
        "shallow"
    } else {
        "full"
    };
    let failure = progress
        .error
        .map_or_else(|| "none".into(), |issue| issue.to_string());
    let conflict = progress.last_conflict.map_or_else(String::new, |head| {
        format!("\nLast conflicting merge: {head}")
    });
    Ok(format!(
        "Branch: {branch}\nLocal: {local}\nOrigin: {remote} ({ahead} ahead, {behind} behind)\nPending paths: {}\nOpen writers: {}\nNetwork: {}\nRetry: {retry}\nLast push: {last_push}\nCheckout: {storage} ({})\nHistory: {history}\nLast error: {failure}{conflict}",
        fs.pending_paths(),
        fs.writers().count(),
        progress.network,
        fs.root.display()
    ))
}
