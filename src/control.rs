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
    pub fn start(state: Shared, events: Vec<(Option<String>, Sender<Event>)>) -> Result<Self> {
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
                                for (reply, (_, tx)) in Reply::split(client, &events).zip(&events) {
                                    if let Err(std::sync::mpsc::SendError(Event::Sync(Some(
                                        reply,
                                    )))) = tx.send(Event::Sync(Some(reply)))
                                    {
                                        reply.send("ERR sync worker stopped");
                                    }
                                }
                            } else {
                                let _ = client.write_all(request_sync(&events).as_bytes());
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

fn request_sync(events: &[(Option<String>, Sender<Event>)]) -> String {
    let mut failures = Vec::new();
    for (branch, tx) in events {
        if tx.send(Event::Sync(None)).is_err() {
            failures.push(match branch {
                Some(name) => format!("{name}: sync worker stopped"),
                None => "sync worker stopped".to_owned(),
            });
        }
    }
    if failures.is_empty() {
        "OK sync requested".to_owned()
    } else {
        format!("ERR {}", failures.join("; "))
    }
}

// One client waits for every branch. Answer once, after the last of them.
// A branch that stops without replying closes the connection unanswered.
struct Answer {
    client: UnixStream,
    waiting: usize,
    notices: Vec<(Shared, git2::Oid, String)>,
    failures: Vec<String>,
}

pub struct Reply {
    branch: Option<String>,
    answer: Arc<std::sync::Mutex<Answer>>,
}

impl Reply {
    fn split(
        client: UnixStream,
        events: &[(Option<String>, Sender<Event>)],
    ) -> impl Iterator<Item = Self> + use<> {
        let answer = Arc::new(std::sync::Mutex::new(Answer {
            client,
            waiting: events.len(),
            notices: Vec::new(),
            failures: Vec::new(),
        }));
        let branches: Vec<_> = events.iter().map(|(branch, _)| branch.clone()).collect();
        branches.into_iter().map(move |branch| Self {
            branch,
            answer: answer.clone(),
        })
    }

    pub fn synchronized(self, state: &Shared, notice: (usize, Option<git2::Oid>)) {
        let notice = match notice {
            (count @ 1.., Some(head)) => Some((state.clone(), head, count)),
            _ => None,
        };
        self.finish(None, notice);
    }

    pub fn send(self, message: &str) {
        self.finish(message.strip_prefix("ERR "), None);
    }

    fn finish(self, failure: Option<&str>, notice: Option<(Shared, git2::Oid, usize)>) {
        let Ok(mut answer) = self.answer.lock() else {
            return;
        };
        if let Some(failure) = failure {
            answer.failures.push(match self.branch {
                Some(branch) => format!("{branch}: {failure}"),
                None => failure.to_owned(),
            });
        } else if let Some((state, head, count)) = notice {
            let branch = self
                .branch
                .map_or(String::new(), |b| format!("\nBranch: {b}"));
            let text =
                format!("{branch}\nConflicts resolved: {count}\nLast conflicting merge: {head}");
            answer.notices.push((state, head, text));
        }
        answer.waiting -= 1;
        if answer.waiting != 0 {
            return;
        }
        if !answer.failures.is_empty() {
            let message = format!("ERR {}", answer.failures.join("; "));
            let _ = answer.client.write_all(message.as_bytes());
            return;
        }
        let mut message = String::from("OK synchronized");
        for (_, _, text) in &answer.notices {
            message.push_str(text);
        }
        if answer.client.write_all(message.as_bytes()).is_err() {
            return;
        }
        // A faster branch may have merged again while waiting for the others.
        // Never acknowledge a conflict that wasn't in this client's reply.
        let notices = std::mem::take(&mut answer.notices);
        drop(answer);
        for (state, head, _) in notices {
            if let Ok(mut fs) = lock(&state)
                && fs.progress.last_conflict == Some(head)
            {
                fs.progress.pending_conflicts = 0;
            }
        }
    }
}

fn status(state: &Shared) -> Result<String> {
    let fs = lock(state)?;
    let Some(router) = &fs.branches else {
        return report(&fs);
    };
    let reports = router
        .states()
        .map(|branch| report(&*lock(branch)?))
        .collect::<Result<Vec<_>>>()?;
    Ok(reports.join("\n\n"))
}

fn report(fs: &crate::fs::Filesystem) -> Result<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(branches: &[Option<&str>], messages: &[&str]) -> String {
        let (client, mut peer) = UnixStream::pair().unwrap();
        let events: Vec<_> = branches
            .iter()
            .map(|branch| (branch.map(String::from), std::sync::mpsc::channel().0))
            .collect();
        let replies: Vec<_> = Reply::split(client, &events).collect();
        peer.set_nonblocking(true).unwrap();
        for (reply, message) in replies.into_iter().zip(messages) {
            // Nothing is sent before the last branch has answered.
            assert!(peer.read(&mut [0]).is_err());
            reply.send(message);
        }
        peer.set_nonblocking(false).unwrap();
        let mut response = String::new();
        peer.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn a_stopped_worker_does_not_prevent_later_sync_requests() {
        let (live, rx) = std::sync::mpsc::channel();
        let events = [
            (Some("main".to_owned()), std::sync::mpsc::channel().0),
            (Some("demo".to_owned()), live),
        ];
        assert_eq!(request_sync(&events), "ERR main: sync worker stopped");
        assert!(matches!(rx.try_recv(), Ok(Event::Sync(None))));
        assert_eq!(request_sync(&events[1..]), "OK sync requested");
    }

    #[test]
    fn acknowledge_conflicts_only_after_delivering_the_combined_reply() {
        let a = crate::tests::fixture("");
        let b = crate::tests::fixture("");
        let states = [a.fs, b.fs].map(|fs| Arc::new(std::sync::Mutex::new(fs)));
        let events =
            ["main", "demo"].map(|name| (Some(name.to_owned()), std::sync::mpsc::channel().0));
        let head = git2::Oid::from_bytes(&[1; 20]).unwrap();
        let newer = git2::Oid::from_bytes(&[2; 20]).unwrap();
        for state in &states {
            let mut fs = lock(state).unwrap();
            fs.progress.pending_conflicts = 1;
            fs.progress.last_conflict = Some(head);
        }
        let replies = || {
            let (client, peer) = UnixStream::pair().unwrap();
            let mut replies = Reply::split(client, &events);
            (replies.next().unwrap(), replies.next().unwrap(), peer)
        };
        let (first, last, peer) = replies();
        first.synchronized(&states[0], (1, Some(head)));
        last.send("ERR offline");
        drop(peer);
        assert_eq!(lock(&states[0]).unwrap().progress.pending_conflicts, 1);
        let (first, last, peer) = replies();
        drop(peer);
        first.synchronized(&states[0], (1, Some(head)));
        last.synchronized(&states[1], (1, Some(head)));
        assert_eq!(lock(&states[0]).unwrap().progress.pending_conflicts, 1);
        assert_eq!(lock(&states[1]).unwrap().progress.pending_conflicts, 1);

        let (first, last, mut peer) = replies();
        first.synchronized(&states[0], (1, Some(head)));
        assert_eq!(lock(&states[0]).unwrap().progress.pending_conflicts, 1);
        lock(&states[0]).unwrap().progress.last_conflict = Some(newer);
        last.synchronized(&states[1], (1, Some(head)));
        let mut response = String::new();
        peer.read_to_string(&mut response).unwrap();
        for branch in ["main", "demo"] {
            assert!(response.contains(&format!(
                "Branch: {branch}\nConflicts resolved: 1\nLast conflicting merge: {head}"
            )));
        }
        assert_eq!(lock(&states[0]).unwrap().progress.pending_conflicts, 1);
        assert_eq!(lock(&states[1]).unwrap().progress.pending_conflicts, 0);
    }

    #[test]
    fn sync_answers_once_for_all_branches() {
        let ok = "OK synchronized";
        assert_eq!(answer(&[None], &[ok]), ok);
        assert_eq!(answer(&[None], &["ERR offline"]), "ERR offline");
        assert_eq!(answer(&[Some("main"), Some("demo")], &[ok, ok]), ok);
        assert_eq!(
            answer(&[Some("main"), Some("demo")], &[ok, "ERR push rejected"]),
            "ERR demo: push rejected"
        );
        assert_eq!(
            answer(&[Some("main"), Some("demo")], &["ERR a", "ERR b"]),
            "ERR main: a; demo: b"
        );
        // A branch that stops without answering leaves the client unanswered.
        assert_eq!(answer(&[Some("main"), Some("demo")], &[ok]), "");
    }
}
