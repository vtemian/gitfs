mod branches;
mod cache;
mod config;
mod control;
mod diagnostic;
mod failover;
mod fs;
#[cfg(target_os = "macos")]
mod fskit;
#[cfg(target_os = "linux")]
mod fuse;
#[cfg(target_os = "macos")]
use fskit as platform;
#[cfg(target_os = "linux")]
use fuse as platform;
mod history;
mod lfs;
mod logging;
mod options;
mod repository;
mod search;
mod shallow;
mod startup;
mod worker;

use anyhow::{Context, Result};
use clap::Parser;
use config::Cli;
use fs::Filesystem;
use repository::Checkout;
use std::sync::Arc;

fn run() -> Result<()> {
    if let Some(result) = control::dispatch() {
        return result;
    }
    let mut cfg = Cli::parse().config()?;
    #[cfg(target_os = "macos")]
    if fskit::background(&cfg)? {
        return Ok(());
    }
    cfg.prepare()?;
    logging::init(&cfg)?;
    startup::init(&cfg);
    let cfg = Arc::new(cfg);
    let (checkout, repo) = Checkout::clone(&cfg)?;
    startup::phase(startup::HISTORY);
    let fs: Filesystem = branches::open(repo, &cfg).with_context(|| {
        format!(
            "filesystem initialization failed, checkout retained at {}",
            checkout.path.display()
        )
    })?;
    startup::phase(startup::FILESYSTEM);
    platform::mount(fs, &cfg).with_context(|| {
        format!(
            "mount stopped, checkout retained at {}",
            checkout.path.display()
        )
    })?;
    checkout.clean()
}

fn main() -> std::process::ExitCode {
    let status = if let Err(e) = run() {
        startup::finish();
        log::error!("{e:#}");
        eprintln!("gitfs: {e:#}");
        1u8
    } else {
        0
    };
    log::logger().flush();
    status.into()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod workflow;
