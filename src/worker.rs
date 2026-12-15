use crate::{fs::Filesystem, repository};
use anyhow::{Context, Result, anyhow};
use git2::Repository;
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

pub struct Worker {
    stop: Sender<()>,
    thread: JoinHandle<Result<()>>,
}

impl Worker {
    pub fn start(state: Shared) -> Result<Self> {
        let (stop, rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("gitfs-sync".into())
            .spawn(move || run(state, rx))?;
        Ok(Self { stop, thread })
    }
    pub fn finish(self) -> Result<()> {
        let _ = self.stop.send(());
        self.thread
            .join()
            .map_err(|_| anyhow!("sync worker panicked"))?
    }
}

fn run(state: Shared, stop: Receiver<()>) -> Result<()> {
    let cfg = lock(&state)?.config.clone();
    // Only the worker touches this handle. Network I/O never holds the FUSE lock.
    let network = Repository::open(&lock(&state)?.root)?;
    let mut last_fetch = Instant::now();
    let mut retry: Option<Instant> = None;
    let mut failures = 0u32;
    let mut deferred = false;
    loop {
        let wait = {
            let fs = lock(&state)?;
            let idle = fs.last_access.elapsed() >= cfg.merge.saturating_mul(cfg.min_idle);
            let delay = if idle { cfg.idle_fetch } else { cfg.fetch };
            let mut wait = delay.saturating_sub(last_fetch.elapsed());
            if !fs.batch.is_empty() {
                wait = wait.min(cfg.merge.saturating_sub(fs.last_change.elapsed()));
            }
            if deferred {
                wait = Duration::ZERO;
            }
            if let Some(deadline) = retry {
                wait = deadline.saturating_duration_since(Instant::now());
            }
            if fs.busy() {
                wait = cfg.merge;
            }
            // Recheck the idle state even when there have been no network events.
            wait.min(cfg.merge).min(Duration::from_secs(1))
        };
        match stop.recv_timeout(wait) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                let mut fs = lock(&state)?;
                fs.close_all();
                fs.commit().context("final commit")?;
                let local = fs.repo.head()?.peel_to_commit()?.id();
                let remote = fs
                    .repo
                    .refname_to_id(&format!("refs/remotes/origin/{}", cfg.branch))?;
                if local == remote {
                    return Ok(());
                }
                drop(fs);
                sync(&state, &network, true).context("final sync")?;
                return Ok(());
            }
            Err(RecvTimeoutError::Timeout) => (),
        }
        let fs = lock(&state)?;
        if fs.busy() {
            continue;
        }
        let idle = fs.last_access.elapsed() >= cfg.merge.saturating_mul(cfg.min_idle);
        let poll = last_fetch.elapsed() >= if idle { cfg.idle_fetch } else { cfg.fetch };
        let dirty = !fs.batch.is_empty();
        let due = dirty && fs.last_change.elapsed() >= cfg.merge;
        if retry.is_some_and(|t| t > Instant::now())
            || (retry.is_none() && !poll && !due && !deferred)
        {
            continue;
        }
        if dirty && !due {
            // A fetch may be due before a batch has settled. Respect the quiet period.
            let delay = cfg.merge.saturating_sub(fs.last_change.elapsed());
            drop(fs);
            retry = Some(Instant::now() + delay);
            continue;
        }
        drop(fs);
        match sync(&state, &network, false) {
            Ok(done) => {
                last_fetch = Instant::now();
                failures = 0;
                retry = None;
                deferred = !done;
            }
            Err(e) => {
                let delay = Duration::from_secs(1 << failures.min(5));
                failures = failures.saturating_add(1);
                log::error!("Sync failed ({e:#}), retrying in {delay:?}");
                retry = Some(Instant::now() + delay);
            }
        }
    }
}

/// Return false if a writer arrived during the fetch. The next quiet period will
/// commit those writes before trying the checkout again.
fn sync(state: &Shared, network: &Repository, final_sync: bool) -> Result<bool> {
    let cfg = {
        let mut fs = lock(state)?;
        if !final_sync
            && (fs.busy() || (!fs.batch.is_empty() && fs.last_change.elapsed() < fs.config.merge))
        {
            return Ok(false);
        }
        fs.commit()?;
        fs.config.clone()
    };
    let upstream = repository::fetch(network, &cfg)?;
    let push = {
        let mut fs = lock(state)?;
        if fs.busy() || !fs.batch.is_empty() {
            return Ok(false);
        }
        fs.integrate(upstream)?
    };
    if push {
        repository::push(network, &cfg)?;
    }
    Ok(true)
}
