mod cache;
mod config;
mod control;
mod diagnostic;
mod fs;
#[cfg(all(test, target_os = "macos"))]
mod fskit;
mod fuse;
mod history;
mod lfs;
mod logging;
mod repository;
#[cfg(target_os = "linux")]
mod search;
mod shallow;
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
    cfg.prepare()?;
    logging::init(&cfg)?;
    let cfg = Arc::new(cfg);
    let (checkout, repo) = Checkout::clone(&cfg)?;
    let fs = Filesystem::new(repo, cfg.clone()).with_context(|| {
        format!(
            "filesystem initialization failed, checkout retained at {}",
            checkout.path.display()
        )
    })?;
    fuse::mount(fs, &cfg).with_context(|| {
        format!(
            "mount stopped, checkout retained at {}",
            checkout.path.display()
        )
    })?;
    checkout.clean()
}

fn main() -> std::process::ExitCode {
    let status = if let Err(e) = run() {
        log::error!("{e:#}");
        eprintln!("gitfs: {e:#}");
        1u8
    } else {
        0
    };
    log::logger().flush();
    #[cfg(target_os = "macos")]
    if fuse::loaded() {
        // macFUSE 2.9 can call CFRelease(NULL) in its process destructor
        // after a denied mount. All workers, checkouts and Rust resources
        // owned by run() have already been finalized here.
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().flush();
        unsafe { libc::_exit(status.into()) };
    }
    status.into()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod workflow;
