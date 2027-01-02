use crate::{
    control::{Reply, Server},
    diagnostic::Issue,
    failover::{self, Fetched},
    fs::{Filesystem, errno},
};
use anyhow::{Context, Result, anyhow};
use git2::{Oid, Repository};
use std::{
    io,
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub type Shared = Arc<Mutex<Filesystem>>;

pub(super) fn lock(fs: &Shared) -> Result<MutexGuard<'_, Filesystem>> {
    fs.lock().map_err(|_| anyhow!("filesystem lock poisoned"))
}

// Open, read and nonzero truncate may need an LFS payload before making
// changes. Release the mount lock during network I/O, then resolve the path
// again in case a checkout landed during download.
pub fn request<T>(
    state: &Shared,
    mut operation: impl FnMut(&mut Filesystem) -> io::Result<T>,
) -> io::Result<T> {
    for _ in 0..3 {
        let mut fs = state.lock().map_err(|_| errno(libc::EIO))?;
        fs.last_access = Instant::now();
        let error = match operation(&mut fs) {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        let Some(missing) = error
            .get_ref()
            .and_then(|e| e.downcast_ref::<crate::lfs::Missing>())
        else {
            return Err(error);
        };
        let root = fs.root.clone();
        let cfg = fs.config.clone();
        drop(fs);
        if let Err(e) = missing.fetch(&root, &cfg) {
            log::error!("{missing}: {e:#}");
            return Err(errno(libc::EIO));
        }
    }
    Err(errno(libc::EAGAIN))
}

pub struct Progress {
    pub network: &'static str,
    pub retry: Option<Instant>,
    pub last_push: Option<(Oid, &'static str)>,
    pub last_conflict: Option<Oid>,
    pub pending_conflicts: usize,
    pub error: Option<Issue>,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            network: "idle",
            retry: None,
            last_push: None,
            last_conflict: None,
            pending_conflicts: 0,
            error: None,
        }
    }
}

pub(super) enum Event {
    Sync(Option<Reply>),
    Fetched(Result<Fetched>),
    Stop,
}

// One sync loop per branch. The control socket addresses all of them.
pub struct Worker {
    events: Vec<Sender<Event>>,
    server: Option<Server>,
    threads: Vec<JoinHandle<Result<()>>>,
}

impl Worker {
    pub fn start(state: Shared) -> Result<Self> {
        let mut events = Vec::new();
        let mut named = Vec::new();
        let mut loops = Vec::new();
        for (branch, target) in crate::branches::targets(&state)? {
            let (tx, rx) = mpsc::channel();
            events.push(tx.clone());
            named.push((branch, tx.clone()));
            loops.push((target, tx, rx));
        }
        let server = Server::start(state, named)
            .map_err(|e| {
                log::warn!("Mount control unavailable ({e:#})");
            })
            .ok();
        let mut worker = Self {
            events,
            server,
            threads: Vec::new(),
        };
        for (target, tx, rx) in loops {
            let spawned = thread::Builder::new()
                .name("gitfs-sync".into())
                .spawn(move || run(target, tx, rx));
            match spawned {
                Ok(thread) => worker.threads.push(thread),
                Err(e) => {
                    // Never leave another branch syncing after a failed start.
                    let _ = worker.finish();
                    return Err(e.into());
                }
            }
        }
        Ok(worker)
    }

    pub fn finish(self) -> Result<()> {
        drop(self.server);
        for events in &self.events {
            let _ = events.send(Event::Stop);
        }
        // Let every branch finish its final sync before reporting a failure.
        let results: Vec<_> = self.threads.into_iter().map(JoinHandle::join).collect();
        for result in results {
            result.map_err(|_| anyhow!("sync worker panicked"))??;
        }
        Ok(())
    }
}

fn run(state: Shared, events: Sender<Event>, rx: Receiver<Event>) -> Result<()> {
    let (root, cfg, gate) = {
        let fs = lock(&state)?;
        (fs.root.clone(), fs.config.clone(), fs.network.clone())
    };
    let transfers = gate.clone();
    let network = Repository::open(&root)?;
    let downloader = Repository::open(&root)?;
    let (fetch, requests) = mpsc::channel();
    thread::scope(|scope| -> Result<()> {
        thread::Builder::new()
            .name("gitfs-fetch".into())
            .spawn_scoped(scope, move || {
                while requests.recv().is_ok() {
                    let result = {
                        let _transfer = transfers.lock().unwrap_or_else(|e| e.into_inner());
                        failover::fetch(&downloader, &cfg)
                    };
                    if events.send(Event::Fetched(result)).is_err() {
                        break;
                    }
                }
            })?;
        // Dropping the request sender stops the downloader. Join it before
        // final sync so two network operations never update origin at once.
        schedule(&state, &network, fetch, rx)
    })?;
    let mut fs = lock(&state)?;
    fs.close_all();
    fs.commit().context("final commit")?;
    let cfg = fs.config.clone();
    let local = fs.repo.head()?.peel_to_commit()?.id();
    let remote = fs
        .repo
        .refname_to_id(&format!("refs/remotes/origin/{}", cfg.branch))?;
    drop(fs);
    if local != remote {
        let tip = {
            let _transfer = gate.lock().unwrap_or_else(|e| e.into_inner());
            failover::fetch(&network, &cfg).context("final fetch")?
        };
        apply(&state, &network, tip, None).context("final sync")?;
    }
    Ok(())
}

#[derive(Default)]
struct Backoff {
    failures: u32,
    retry: Option<Instant>,
}

impl Backoff {
    fn failed(
        &mut self,
        err: anyhow::Error,
        fallback: Issue,
        progress: &mut Progress,
        waiting: &mut Vec<Reply>,
    ) {
        let delay = Duration::from_secs(1 << self.failures.min(5));
        self.failures = self.failures.saturating_add(1);
        let issue = Issue::sync(&err, fallback);
        log::error!("{issue}, retrying in {delay:?}");
        self.retry = Some(Instant::now() + delay);
        progress.retry = self.retry;
        progress.error = Some(issue);
        respond(
            waiting,
            &format!("ERR {issue} (retry in {}s)", delay.as_secs()),
        );
    }
}

// A read-modify-write often closes the reader just before opening a writer.
// Applying a fetched tip in that gap makes a stale rewrite look like a
// deliberate revert. Give the writer one short chance to open. Bound the
// delay from fetch completion so a busy reader cannot starve the checkout.
fn checkout_delay(fs: &Filesystem, tip: Fetched, fetched: Instant, now: Instant) -> Duration {
    const WINDOW: Duration = Duration::from_millis(25);
    let remaining = WINDOW.saturating_sub(now.duration_since(fetched));
    if remaining.is_zero() || fs.config.read_only() {
        return Duration::ZERO;
    }
    let reading = fs.reading_current()
        || fs
            .last_reader_close
            .is_some_and(|at| now.duration_since(at) < WINDOW);
    if reading
        && let Some(head) = fs.repo.head().ok().and_then(|head| head.target())
        && head != tip.tip()
        && !fs
            .repo
            .graph_descendant_of(head, tip.tip())
            .unwrap_or(false)
    {
        return remaining;
    }
    Duration::ZERO
}

// One outstanding request at most. Only this loop starts a fetch or a push.
// Local commits can proceed during a slow fetch, even when origin is offline.
fn schedule(
    state: &Shared,
    network: &Repository,
    fetch: Sender<()>,
    rx: Receiver<Event>,
) -> Result<()> {
    let cfg = lock(state)?.config.clone();
    let mut last_fetch = Instant::now();
    let mut fetching = false;
    let mut refresh = false;
    let mut pending = None;
    let mut force = false;
    let mut waiting = Vec::<Reply>::new();
    let mut backoff = Backoff::default();
    let mut commit_backoff = Backoff::default();
    loop {
        let mut fs = lock(state)?;
        let busy = fs.busy();
        let mut committed = None;
        if busy && (force || !waiting.is_empty()) {
            respond(&mut waiting, "ERR close writable files before syncing");
            force = false;
        }
        let idle = !busy && fs.last_access.elapsed() >= cfg.merge.saturating_mul(cfg.min_idle);
        let interval = if idle { cfg.idle_fetch } else { cfg.fetch };
        let mut wait = cfg.merge.min(Duration::from_secs(1));
        if busy {
            wait = wait.min(Duration::from_millis(100));
        } else if !fs.batch.is_empty() {
            let delay = commit_backoff.retry.map_or_else(
                || cfg.merge.saturating_sub(fs.last_change.elapsed()),
                |at| at.saturating_duration_since(Instant::now()),
            );
            if force || delay.is_zero() {
                match fs.commit() {
                    Ok(paths) => {
                        if !paths.is_empty() {
                            committed = fs.invalidate.clone().map(|notify| (notify, paths));
                        }
                        commit_backoff = Backoff::default();
                        // An in-flight poll can predate both this commit and a
                        // change of origin. Require a post-commit fetch before
                        // integrating or publishing the new local tip.
                        refresh = true;
                    }
                    Err(err) => {
                        commit_backoff.failed(
                            err,
                            Issue::Failure(
                                "local commit",
                                "check disk space, permissions and unrelated staged changes",
                            ),
                            &mut fs.progress,
                            &mut waiting,
                        );
                        force = false;
                    }
                }
            } else {
                wait = wait.min(delay);
            }
        }
        let ready = !busy && fs.batch.is_empty();
        fs.progress.retry = commit_backoff.retry.into_iter().chain(backoff.retry).min();
        drop(fs);
        // A local commit changes virtual history directories without a
        // checkout. Notify outside the callback lock, before acknowledging sync.
        if let Some((notify, paths)) = committed {
            notify(paths)?;
        }
        if !fetching {
            let delay = backoff.retry.map_or_else(
                || interval.saturating_sub(last_fetch.elapsed()),
                |at| at.saturating_duration_since(Instant::now()),
            );
            if force
                || (refresh && backoff.retry.is_none())
                || (delay.is_zero() && !(ready && pending.is_some()))
            {
                lock(state)?.progress.network = "fetching";
                fetch.send(())?;
                force = false;
                fetching = true;
                refresh = false;
                pending = None;
                backoff.retry = None;
            } else if ready && let Some(tip) = pending.take() {
                let background = waiting.is_empty().then_some(last_fetch);
                match apply(state, network, tip, background) {
                    Ok(Apply::Done) => {
                        backoff = Backoff::default();
                        let notice = {
                            let mut fs = lock(state)?;
                            fs.progress.error = None;
                            fs.progress.retry = None;
                            (fs.progress.pending_conflicts, fs.progress.last_conflict)
                        };
                        for reply in waiting.drain(..) {
                            reply.synchronized(state, notice);
                        }
                        continue;
                    }
                    Ok(Apply::Busy) => {
                        pending = Some(tip);
                        continue;
                    }
                    Ok(Apply::Deferred(until)) => {
                        pending = Some(tip);
                        wait = wait.min(until.saturating_duration_since(Instant::now()));
                    }
                    Err(err) if err.is::<crate::fs::InvalidationFailure>() => {
                        respond(
                            &mut waiting,
                            &format!("ERR {}", crate::fs::InvalidationFailure),
                        );
                        return Err(err);
                    }
                    Err(err) => {
                        backoff.failed(
                            err,
                            Issue::Failure(
                                "integration",
                                "check the checkout for conflicts or unrelated local edits",
                            ),
                            &mut lock(state)?.progress,
                            &mut waiting,
                        );
                        continue;
                    }
                }
            } else {
                wait = wait.min(delay);
            }
        }
        match rx.recv_timeout(wait) {
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(Event::Sync(reply)) => {
                if let Some(reply) = reply {
                    waiting.push(reply);
                }
                force = true;
            }
            Ok(Event::Fetched(result)) => {
                lock(state)?.progress.network = "idle";
                fetching = false;
                last_fetch = Instant::now();
                // A manual request that arrived mid-fetch needs a new poll.
                if force {
                    continue;
                }
                match result {
                    Ok(_) if refresh => continue,
                    Ok(tip) => pending = Some(tip),
                    Err(err) => {
                        backoff.failed(
                            err,
                            Issue::Failure("fetch", "check the remote, branch and network access"),
                            &mut lock(state)?.progress,
                            &mut waiting,
                        );
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => (),
        }
    }
}

fn respond(waiting: &mut Vec<Reply>, message: &str) {
    for reply in waiting.drain(..) {
        reply.send(message);
    }
}

enum Apply {
    Done,
    Busy,
    Deferred(Instant),
}

fn apply(
    state: &Shared,
    network: &Repository,
    upstream: Fetched,
    background: Option<Instant>,
) -> Result<Apply> {
    let mut fs = lock(state)?;
    if fs.busy() || !fs.batch.is_empty() {
        return Ok(Apply::Busy);
    }
    // Check under the same lock as checkout so an open cannot slip between
    // the reader check and the update. A push alone needs no reader grace.
    if let Some(fetched) = background {
        let now = Instant::now();
        let delay = checkout_delay(&fs, upstream, fetched, now);
        if !delay.is_zero() {
            return Ok(Apply::Deferred(now + delay));
        }
    }
    let invalidate = fs.invalidate.clone();
    let mut paths = crate::fs::CheckoutChanges::default();
    let plan = fs.prepare_checkout(upstream.tip(), &mut paths, invalidate.is_some())?;
    // Retire cached lengths while the corresponding files are still on
    // disk. FSKit can reenter during revoke, including to look up another
    // copy of the old item. Only install under the lock after a clean pass.
    #[cfg(target_os = "macos")]
    if let Some(notify) = invalidate.as_ref()
        && !plan.retiring.is_empty()
    {
        fs.checkout_lookups = Some(Default::default());
        drop(fs);
        let retired = notify(crate::fs::CheckoutChanges {
            current: plan.retiring.clone(),
            ..Default::default()
        });
        fs = lock(state)?;
        let lookups = fs.checkout_lookups.take().expect("single sync worker");
        retired?;
        if fs.busy() || !fs.batch.is_empty() {
            return Ok(Apply::Busy);
        }
        if !lookups.is_disjoint(&plan.retiring) {
            // Yield to the scheduler so close, sync and stop can proceed.
            return Ok(Apply::Deferred(Instant::now() + Duration::from_millis(1)));
        }
    }
    let result = fs.install_checkout(plan, &mut paths, invalidate.is_some());
    if let Some(notify) = invalidate
        && !paths.is_empty()
    {
        // Opens during notification must drop old pages. On failure keep
        // dropping them on every open for the remainder of this mount.
        let reuse = std::mem::take(&mut fs.keep_pages);
        if reuse {
            fs.retire_readers(&paths.current);
        }
        // The kernel may need to finish a callback before it can invalidate
        // an inode. Never hold the callback lock across a notification.
        drop(fs);
        let invalidated = notify(paths)?;
        fs = lock(state)?;
        fs.keep_pages = reuse && invalidated;
    }
    if result? {
        let cfg = fs.config.clone();
        let head = fs.repo.head()?.peel_to_commit()?.id();
        fs.progress.network = "pushing";
        let gate = fs.network.clone();
        drop(fs);
        let result = {
            let _transfer = gate.lock().unwrap_or_else(|e| e.into_inner());
            failover::push(network, &cfg, upstream, head)
        };
        let mut fs = lock(state)?;
        fs.progress.network = "idle";
        let via = result.map_err(|err| {
            Issue::sync(
                &err,
                Issue::Failure("push", "check write access and branch protection"),
            )
        })?;
        fs.progress.last_push = Some((head, via));
    }
    Ok(Apply::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn fskit_rechecks_writes_before_replacing_a_cached_file() {
        use std::path::Path;

        for close in [false, true] {
            let f = crate::tests::fixture("");
            let remote = Repository::open(&f.fs.config.remote).unwrap();
            crate::tests::upstream(&remote, &[("file", Some(b"longer replacement"))]);
            let tip = Fetched::Origin(crate::repository::fetch(&f.fs.repo, &f.fs.config).unwrap());
            let network = Repository::open(&f.fs.root).unwrap();
            let state = Arc::new(Mutex::new(f.fs));
            let weak = Arc::downgrade(&state);
            let path = Path::new("/current/file");
            let old = lock(&state).unwrap().stat(path).unwrap().st_ino;
            lock(&state).unwrap().invalidate = Some(Arc::new(move |changes| {
                assert!(changes.current.contains(Path::new("file")));
                let state = weak.upgrade().unwrap();
                let mut fs = state.try_lock().expect("unlocked during FSKit callback");
                assert_eq!(fs.stat(path).unwrap().st_ino, old);
                let writer = fs.open(path, libc::O_RDWR, None).unwrap();
                if close {
                    fs.write(writer, b"my draft", 0).unwrap();
                    fs.release(writer).unwrap();
                }
                Ok(true)
            }));
            assert!(matches!(
                apply(&state, &network, tip, None).unwrap(),
                Apply::Busy
            ));
            let fs = lock(&state).unwrap();
            assert_eq!(fs.busy(), !close);
            assert_eq!(!fs.batch.is_empty(), close);
            let expected = if close { b"my draft" } else { b"original" };
            assert_eq!(std::fs::read(fs.root.join("file")).unwrap(), expected);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn fskit_retires_recached_items_but_unrelated_activity_does_not_block_sync() {
        use std::path::Path;

        let f = crate::tests::fixture("current_path=live");
        let remote = Repository::open(&f.fs.config.remote).unwrap();
        crate::tests::upstream(
            &remote,
            &[
                ("file", Some(b"longer replacement")),
                ("added", Some(b"new")),
            ],
        );
        let tip = Fetched::Origin(crate::repository::fetch(&f.fs.repo, &f.fs.config).unwrap());
        let network = Repository::open(&f.fs.root).unwrap();
        let state = Arc::new(Mutex::new(f.fs));
        let weak = Arc::downgrade(&state);
        let observations = Arc::new(Mutex::new(Vec::new()));
        let events = observations.clone();
        lock(&state).unwrap().invalidate = Some(Arc::new(move |changes| {
            let state = weak.upgrade().unwrap();
            let mut sizes = events.lock().unwrap();
            let mut fs = state.try_lock().expect("unlocked during FSKit callback");
            sizes.push(std::fs::metadata(fs.root.join("file")).unwrap().len());
            fs.stat(Path::new("/live/remove")).unwrap();
            if sizes.len() <= 2 {
                assert_eq!(changes.current.len(), 1);
                assert!(changes.current.contains(Path::new("file")));
                if sizes.len() == 1 {
                    fs.stat(Path::new("/live/file")).unwrap();
                }
            } else {
                assert!(changes.current.contains(Path::new("")));
                assert!(changes.current.contains(Path::new("added")));
                assert!(!changes.days.is_empty());
            }
            Ok(true)
        }));
        assert!(matches!(
            apply(&state, &network, tip, None).unwrap(),
            Apply::Deferred(_)
        ));
        assert!(matches!(
            apply(&state, &network, tip, None).unwrap(),
            Apply::Done
        ));
        assert_eq!(*observations.lock().unwrap(), [8, 8, 18]);
    }

    #[test]
    fn only_a_background_checkout_waits_for_an_open_reader() {
        let mut f = crate::tests::fixture("");
        let remote = Repository::open(&f.fs.config.remote).unwrap();
        let base = Fetched::Origin(f.fs.repo.head().unwrap().target().unwrap());
        crate::tests::upstream(&remote, &[("file", Some(b"peer"))]);
        let tip = Fetched::Origin(crate::repository::fetch(&f.fs.repo, &f.fs.config).unwrap());
        let network = Repository::open(&f.fs.root).unwrap();
        let reader =
            f.fs.open("/current/file".as_ref(), libc::O_RDONLY, None)
                .unwrap();
        let state = Arc::new(Mutex::new(f.fs));
        // Keep the window open even if the test thread is descheduled.
        let fetched = Instant::now() + Duration::from_secs(60);
        assert!(matches!(
            apply(&state, &network, tip, Some(fetched)).unwrap(),
            Apply::Deferred(_)
        ));
        assert!(matches!(
            apply(&state, &network, tip, None).unwrap(),
            Apply::Done
        ));
        let mut fs = lock(&state).unwrap();
        let now = Instant::now();
        assert!(checkout_delay(&fs, base, now, now).is_zero());
        fs.release(reader).unwrap();
    }

    #[test]
    fn background_checkout_gives_readers_a_bounded_window_to_write() {
        let mut f = crate::tests::fixture("");
        let fs = &mut f.fs;
        let path = std::path::Path::new("/current/file");
        let head = Fetched::Origin(fs.repo.head().unwrap().target().unwrap());
        let remote = Repository::open(&fs.config.remote).unwrap();
        crate::tests::upstream(&remote, &[("file", Some(b"peer"))]);
        let peer = Fetched::Origin(crate::repository::fetch(&fs.repo, &fs.config).unwrap());
        let first = Instant::now();
        assert!(checkout_delay(fs, peer, first, first).is_zero());
        let reader = fs.open(path, libc::O_RDONLY, None).unwrap();
        assert!(checkout_delay(fs, head, first, first).is_zero());
        assert!(!checkout_delay(fs, peer, first, first).is_zero());
        let later = first + Duration::from_secs(1);
        assert!(checkout_delay(fs, peer, first, later).is_zero());
        fs.release(reader).unwrap();
        let closed = fs.last_reader_close.unwrap();
        let grace = checkout_delay(fs, peer, closed, closed);
        assert!(!grace.is_zero());
        let writer = fs.open(path, libc::O_RDWR, None).unwrap();
        assert!(fs.busy());
        fs.release(writer).unwrap();
        assert!(checkout_delay(fs, peer, closed, closed + grace).is_zero());
    }

    #[test]
    fn local_commit_requires_a_newer_poll_before_push() {
        let f = crate::tests::fixture("merge_timeout=0.02,fetch_timeout=60");
        let base = f.fs.repo.refname_to_id("refs/heads/main").unwrap();
        let state = Arc::new(Mutex::new(f.fs));
        let network = Repository::open(&lock(&state).unwrap().root).unwrap();
        let (fetch, requests) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        thread::scope(|scope| {
            let (events, rx) = mpsc::channel();
            let shared = state.clone();
            let worker = scope.spawn(move || schedule(&shared, &network, fetch, rx));
            events.send(Event::Sync(None)).unwrap();
            requests.recv_timeout(timeout).unwrap();
            {
                let mut fs = lock(&state).unwrap();
                let id = fs
                    .open("/current/file".as_ref(), libc::O_RDWR, None)
                    .unwrap();
                fs.write(id, b"local", 0).unwrap();
                fs.release(id).unwrap();
            }
            let start = Instant::now();
            while lock(&state)
                .unwrap()
                .repo
                .refname_to_id("refs/heads/main")
                .unwrap()
                == base
            {
                assert!(start.elapsed() < timeout);
                thread::sleep(Duration::from_millis(10));
            }
            // Complete the pre-commit fetch. A push using this stale result
            // would advance origin/main before the next request.
            events
                .send(Event::Fetched(Ok(Fetched::Origin(base))))
                .unwrap();
            requests.recv_timeout(timeout).unwrap();
            assert_eq!(
                lock(&state)
                    .unwrap()
                    .repo
                    .refname_to_id("refs/remotes/origin/main")
                    .unwrap(),
                base
            );
            events.send(Event::Stop).unwrap();
            worker.join().unwrap().unwrap();
        });
    }
}
