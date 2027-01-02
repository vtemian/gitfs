//! Stable checkout names, independent of the mount point. Checkout owns the
//! lifetime lock and refuses to reuse dirty or divergent repositories.
use crate::config::Config;
use anyhow::{Context, Result, ensure};
use nix::unistd::Uid;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

fn private_directory(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(|| format!("creating cache directory {}", path.display()))?;
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.uid() == Uid::effective().as_raw() && meta.mode() & 0o077 == 0,
        "cache directory {} must be a private directory owned by the mounting user (mode 0700)",
        path.display()
    );
    Ok(())
}

pub fn checkout(cfg: &Config, root: Option<PathBuf>) -> Result<PathBuf> {
    let root = match root {
        Some(path) => path,
        None => env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".cache"))
            })
            .context("set cache_dir to a private directory when HOME is unset")?
            .join("gitfs"),
    };
    ensure!(!root.starts_with(&cfg.mount), "cache inside mount point");
    private_directory(&root)?;
    let root = root.canonicalize()?;
    ensure!(!root.starts_with(&cfg.mount), "cache inside mount point");
    let mut hash = Sha256::new();
    hash.update(cfg.remote.as_bytes());
    hash.update([0]);
    hash.update(cfg.branch.as_bytes());
    hash.update([0]);
    hash.update(cfg.depth.to_be_bytes());
    // Keep single-branch names stable. Each branch selection owns a checkout.
    for branch in &cfg.branches {
        hash.update([0]);
        hash.update(branch.as_bytes());
    }
    let path = root.join(format!("{:x}", hash.finalize()));
    private_directory(&path)?;
    Ok(path)
}
