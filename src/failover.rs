//! A successful fetch selects the transport for this sync only. The next
//! poll always starts at origin. Never retry a rejected write on another URL.
use crate::{
    config::Config,
    diagnostic::Issue,
    repository::{self, Endpoint},
};
use anyhow::{Result, ensure};
use git2::{Oid, Repository};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fetched {
    Origin(Oid),
    Fallback(Oid),
}

impl Fetched {
    pub fn tip(self) -> Oid {
        match self {
            Self::Origin(id) | Self::Fallback(id) => id,
        }
    }
}

pub fn unavailable(cfg: &Config, error: &anyhow::Error) -> bool {
    cfg.fallback_url.is_some()
        && matches!(error.downcast_ref::<Issue>(), Some(Issue::Connection(_)))
}

pub fn alternate(cfg: &Config) -> Result<Endpoint<'_>> {
    let url = cfg
        .fallback_url
        .as_ref()
        .ok_or(Issue::Failure("sync", "missing fallback URL"))?;
    Ok(Endpoint::new(cfg, Some(url.as_str())))
}

fn track(repo: &Repository, cfg: &Config, old: Oid, new: Oid) -> Result<()> {
    let name = format!("refs/remotes/origin/{}", cfg.branch);
    repo.reference_matching(&name, new, true, old, "gitfs: sync via fallback")?;
    Ok(())
}

fn fetch_alternate(repo: &Repository, cfg: &Config) -> Result<Oid> {
    // Don't overwrite the last known origin tip with a stale mirror or
    // unrelated repository. A failed transfer must never reuse a stale ref.
    const CANDIDATE: &str = "refs/gitfs/fallback";
    let old = repo.refname_to_id(&format!("refs/remotes/origin/{}", cfg.branch))?;
    if let Ok(mut stale) = repo.find_reference(CANDIDATE) {
        stale.delete()?;
    }
    let tip = alternate(cfg)?.fetch(repo, cfg, CANDIDATE)?;
    repo.find_reference(CANDIDATE)?.delete()?;
    ensure!(
        tip == old || repo.graph_descendant_of(tip, old)?,
        Issue::Failure(
            "fetch",
            "fallback branch does not contain the last known origin tip"
        )
    );
    track(repo, cfg, old, tip)?;
    Ok(tip)
}

pub fn fetch(repo: &Repository, cfg: &Config) -> Result<Fetched> {
    match repository::fetch(repo, cfg) {
        Err(err) if unavailable(cfg, &err) => {
            let tip = fetch_alternate(repo, cfg)?;
            log::info!("Fetched via {}", fallback_name(cfg));
            Ok(Fetched::Fallback(tip))
        }
        result => result.map(Fetched::Origin),
    }
}

// Use fixed labels in logs and status. Never include a URL or Git's stderr.
pub fn fallback_name(cfg: &Config) -> &'static str {
    match cfg.fallback_url.as_ref().map(url::Url::scheme) {
        Some("https") => "fallback HTTPS",
        Some("ssh") => "fallback SSH",
        _ => "fallback",
    }
}

fn origin_name(repo: &Repository) -> &'static str {
    let Ok(remote) = repo.find_remote("origin") else {
        return "origin";
    };
    let url = remote
        .pushurl()
        .or_else(|| remote.url())
        .unwrap_or_default();
    match url.split_once("://") {
        Some(("https", _)) => "origin HTTPS",
        Some(("http", _)) => "origin HTTP",
        Some(("ssh", _)) => "origin SSH",
        None if url
            .split_once(':')
            .is_some_and(|(host, _)| !host.contains('/')) =>
        {
            "origin SSH"
        }
        _ => "origin",
    }
}

pub fn push(repo: &Repository, cfg: &Config, fetched: Fetched, head: Oid) -> Result<&'static str> {
    if let Fetched::Origin(base) = fetched {
        match repository::push(repo, cfg) {
            Ok(()) => {
                if cfg.fallback_url.is_none() {
                    return Ok("origin");
                }
                let via = origin_name(repo);
                log::info!("Pushed via {via}");
                return Ok(via);
            }
            Err(err) if unavailable(cfg, &err) => (),
            Err(err) => return Err(err),
        }
        // The server might have accepted the update before the link broke.
        // Confirm it or let the worker integrate a competing update first.
        let tip = fetch_alternate(repo, cfg)?;
        if tip == head {
            log::info!("Confirmed push via {}", fallback_name(cfg));
            return Ok(fallback_name(cfg));
        }
        ensure!(
            tip == base,
            Issue::Failure(
                "push",
                "upstream changed, retry sync to integrate before pushing"
            )
        );
    }
    alternate(cfg)?.push(repo, cfg)?;
    track(repo, cfg, fetched.tip(), head)?;
    log::info!("Pushed via {}", fallback_name(cfg));
    Ok(fallback_name(cfg))
}
