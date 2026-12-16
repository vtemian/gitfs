use crate::{fs::Filesystem, repository};
use anyhow::{Context, Result, anyhow};
use git2::{Oid, Repository};
use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub type Shared = Arc<Mutex<Filesystem>>;

fn lock(fs: &Shared) -> Result<MutexGuard<'_, Filesystem>> {
    fs.lock().map_err(|_| anyhow!("filesystem lock poisoned"))
}

enum Event {
    Fetched(Result<Oid>),
    Stop,
}

pub struct Worker {
    events: Sender<Event>,
    thread: JoinHandle<Result<()>>,
}

impl Worker {
    pub fn start(state: Shared) -> Result<Self> {
        let (events, rx) = mpsc::channel();
        let tx = events.clone();
        let thread = thread::Builder::new()
            .name("gitfs-sync".into())
            .spawn(move || run(state, tx, rx))?;
        Ok(Self { events, thread })
    }

    pub fn finish(self) -> Result<()> {
        let _ = self.events.send(Event::Stop);
        self.thread
            .join()
            .map_err(|_| anyhow!("sync worker panicked"))?
    }
}

fn run(state: Shared, events: Sender<Event>, rx: Receiver<Event>) -> Result<()> {
    let (root, cfg) = {
        let fs = lock(&state)?;
        (fs.root.clone(), fs.config.clone())
    };
    let network = Repository::open(&root)?;
    let downloader = Repository::open(&root)?;
    let (fetch, requests) = mpsc::channel();
    thread::scope(|scope| -> Result<()> {
        thread::Builder::new()
            .name("gitfs-fetch".into())
            .spawn_scoped(scope, move || {
                while requests.recv().is_ok() {
                    let result = repository::fetch(&downloader, &cfg);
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
        let tip = repository::fetch(&network, &cfg).context("final fetch")?;
        apply(&state, &network, tip).context("final sync")?;
    }
    Ok(())
}

#[derive(Default)]
struct Backoff {
    failures: u32,
    retry: Option<Instant>,
}

impl Backoff {
    fn failed(&mut self, err: anyhow::Error) {
        let delay = Duration::from_secs(1 << self.failures.min(5));
        self.failures = self.failures.saturating_add(1);
        log::error!("Sync failed ({err:#}), retrying in {delay:?}");
        self.retry = Some(Instant::now() + delay);
    }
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
    let mut pending = None;
    let mut backoff = Backoff::default();
    let mut commit_backoff = Backoff::default();
    loop {
        let mut fs = lock(state)?;
        let busy = fs.busy();
        let idle = !busy && fs.last_access.elapsed() >= cfg.merge.saturating_mul(cfg.min_idle);
        let interval = if idle { cfg.idle_fetch } else { cfg.fetch };
        let mut wait = cfg.merge.min(Duration::from_secs(1));
        let mut committed = false;
        if busy {
            wait = wait.min(Duration::from_millis(100));
        } else if !fs.batch.is_empty() {
            let delay = commit_backoff.retry.map_or_else(
                || cfg.merge.saturating_sub(fs.last_change.elapsed()),
                |at| at.saturating_duration_since(Instant::now()),
            );
            if delay.is_zero() {
                match fs.commit() {
                    Ok(()) => {
                        commit_backoff = Backoff::default();
                        committed = true;
                    }
                    Err(err) => commit_backoff.failed(err),
                }
            } else {
                wait = wait.min(delay);
            }
        }
        let ready = !busy && fs.batch.is_empty();
        drop(fs);
        if !fetching {
            let delay = backoff.retry.map_or_else(
                || interval.saturating_sub(last_fetch.elapsed()),
                |at| at.saturating_duration_since(Instant::now()),
            );
            if (committed && backoff.retry.is_none())
                || (delay.is_zero() && !(ready && pending.is_some()))
            {
                fetch.send(())?;
                fetching = true;
                pending = None;
                backoff.retry = None;
            } else if ready && let Some(tip) = pending.take() {
                match apply(state, network, tip) {
                    Ok(true) => backoff = Backoff::default(),
                    Ok(false) => pending = Some(tip),
                    Err(err) => backoff.failed(err),
                }
                continue;
            } else {
                wait = wait.min(delay);
            }
        }
        match rx.recv_timeout(wait) {
            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(Event::Fetched(result)) => {
                fetching = false;
                last_fetch = Instant::now();
                match result {
                    Ok(tip) => pending = Some(tip),
                    Err(err) => backoff.failed(err),
                }
            }
            Err(RecvTimeoutError::Timeout) => (),
        }
    }
}

fn apply(state: &Shared, network: &Repository, upstream: Oid) -> Result<bool> {
    let mut fs = lock(state)?;
    if fs.busy() || !fs.batch.is_empty() {
        return Ok(false);
    }
    let push = fs.integrate(upstream)?;
    let cfg = fs.config.clone();
    drop(fs);
    if push {
        repository::push(network, &cfg)?;
    }
    Ok(true)
}
