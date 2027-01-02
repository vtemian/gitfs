//! Keep Git's checkout in pointer form. Only the mounted view exposes the payload.
use anyhow::{Context, Result, ensure};
use git2::Repository;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::{config::Config, diagnostic::Issue, failover, repository::Endpoint};

#[derive(Clone)]
pub struct Options {
    pub enabled: bool,
    pub threshold: u64,
    pub auto_fetch: bool,
    pub auto_push: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: true,
            threshold: 100 * 1024 * 1024,
            auto_fetch: true,
            auto_push: true,
        }
    }
}

const VERSION: &str = "version https://git-lfs.github.com/spec/v1";
const LEGACY: &str = "version https://hawser.github.com/spec/v1";
const MAX_POINTER: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pointer {
    oid: String,
    pub size: u64,
}

impl Pointer {
    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() > MAX_POINTER {
            return None;
        }
        let mut lines = std::str::from_utf8(data).ok()?.lines();
        if !matches!(lines.next()?, VERSION | LEGACY) {
            return None;
        }
        let oid = lines.next()?.strip_prefix("oid sha256:")?;
        let size = lines.next()?.strip_prefix("size ")?;
        if lines.next().is_some()
            || oid.len() != 64
            || !oid
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || !size.bytes().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        let size = size.parse().ok()?;
        (size <= i64::MAX as u64).then(|| Self {
            oid: oid.into(),
            size,
        })
    }

    pub fn candidate(len: u64) -> bool {
        (120..=MAX_POINTER as u64).contains(&len)
    }

    pub fn read(file: &File, len: u64) -> io::Result<Option<Self>> {
        Self::inspect(file, len, |_| {})
    }

    fn inspect(file: &File, len: u64, plain: impl FnOnce(&[u8])) -> io::Result<Option<Self>> {
        if !Self::candidate(len) {
            return Ok(None);
        }
        let mut bytes = [0; MAX_POINTER];
        file.read_exact_at(&mut bytes[..len as usize], 0)?;
        let data = &bytes[..len as usize];
        let pointer = Self::parse(data);
        if pointer.is_none() {
            plain(data);
        }
        Ok(pointer)
    }

    fn encode(&self) -> String {
        format!("{VERSION}\noid sha256:{}\nsize {}\n", self.oid, self.size)
    }

    fn path(&self, git: &Path) -> PathBuf {
        git.join("lfs/objects")
            .join(&self.oid[..2])
            .join(&self.oid[2..4])
            .join(&self.oid)
    }
}

fn digest(mut input: &File, mut output: impl Write) -> io::Result<Pointer> {
    let mut sha = Sha256::new();
    let mut buf = vec![0; 128 * 1024];
    let mut size = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
        output.write_all(&buf[..n])?;
        size += n as u64;
    }
    let oid = format!("{:x}", sha.finalize());
    Ok(Pointer { oid, size })
}

// Git LFS keeps objects in the Git directory that linked worktrees share,
// not in a worktree's own administrative directory.
fn storage(repo: &Repository) -> &Path {
    let git = repo.path();
    if repo.is_worktree() {
        git.ancestors().nth(2).unwrap_or(git)
    } else {
        git
    }
}

fn client(root: &Path, endpoint: &Endpoint, branch: &str) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_LFS_SKIP_SMUDGE")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "lfs.storage=lfs",
            "-c",
            "lfs.allowincompletepush=false",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(url) = endpoint.alternate {
        // Smudge has no remote argument. Its branch setting takes precedence
        // over remote.lfsdefault. Scope both to this invocation.
        cmd.arg("-c")
            .arg(format!("remote.gitfs-fallback.url={url}"))
            .args(["-c", "remote.lfsdefault=gitfs-fallback"])
            .args(["-c", "lfs.remote.autodetect=false"])
            .arg("-c")
            .arg(format!("branch.{branch}.remote=gitfs-fallback"));
    }
    cmd.arg("lfs");
    if let Some(key) = &endpoint.credentials.ssh_key {
        cmd.env("GITFS_LFS_KEY", key).env(
            "GIT_SSH_COMMAND",
            r#"ssh -o BatchMode=yes -o IdentitiesOnly=yes -i "$GITFS_LFS_KEY""#,
        );
    }
    cmd
}

fn transfer(cmd: &mut Command, input: Option<&str>) -> Result<()> {
    if input.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let action = if input.is_some() {
        "Git LFS download"
    } else {
        "Git LFS upload"
    };
    let mut child = cmd.stderr(Stdio::piped()).spawn().context(Issue::Failure(
        action,
        "check that git and git-lfs are installed",
    ))?;
    let wrote = if let Some(data) = input {
        child.stdin.take().unwrap().write_all(data.as_bytes())
    } else {
        Ok(())
    };
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(Issue::output(action, &output.stderr).into());
    }
    wrote?;
    Ok(())
}

pub fn push(repo: &Repository, cfg: &Config, endpoint: &Endpoint) -> Result<()> {
    if cfg.lfs.enabled && cfg.lfs.auto_push && storage(repo).join("lfs/objects").is_dir() {
        let mut cmd = client(
            repo.workdir().context("missing checkout")?,
            endpoint,
            &cfg.branch,
        );
        let remote = if endpoint.alternate.is_some() {
            "gitfs-fallback"
        } else {
            "origin"
        };
        transfer(cmd.args(["push", remote, "HEAD"]), None)?;
    }
    Ok(())
}

#[derive(Debug)]
pub struct Missing(Pointer);

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "missing LFS object {}", self.0.oid)
    }
}
impl std::error::Error for Missing {}

impl Missing {
    pub fn fetch(&self, root: &Path, cfg: &Config) -> Result<()> {
        let pointer = self.0.encode();
        let download = |endpoint: &Endpoint| {
            let mut cmd = client(root, endpoint, &cfg.branch);
            transfer(cmd.arg("smudge"), Some(&pointer))
        };
        if let Err(err) = download(&Endpoint::new(cfg, None)) {
            if !failover::unavailable(cfg, &err) {
                return Err(err);
            }
            download(&failover::alternate(cfg)?)?;
            log::info!(
                "Downloaded Git LFS object via {}",
                failover::fallback_name(cfg)
            );
        }
        ensure!(
            self.0.path(storage(&Repository::open(root)?)).is_file(),
            "Git LFS did not download {}",
            self.0.oid
        );
        Ok(())
    }
}

pub(crate) fn open_regular(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected regular file"));
    }
    Ok(file)
}

impl Pointer {
    pub fn from_path(path: &Path) -> io::Result<Option<Self>> {
        let meta = path.symlink_metadata()?;
        if !meta.is_file() || !Self::candidate(meta.len()) {
            return Ok(None);
        }
        Self::from_regular(path, meta.len())
    }

    pub fn from_regular(path: &Path, len: u64) -> io::Result<Option<Self>> {
        Self::read(&open_regular(path)?, len)
    }

    // Only the zero-message read path can consume this copy. Never save a
    // pointer as ordinary data, including a pointer to a missing object.
    #[cfg(target_os = "linux")]
    pub fn probe(path: &Path, len: u64, plain: impl FnOnce(&[u8])) -> io::Result<Option<Self>> {
        let file = open_regular(path)?;
        Self::inspect(&file, len, plain)
    }
}

// Cache only verification results, never payloads. An external replacement
// or in-place write to the checkout's LFS store invalidates this stamp.
#[derive(PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    ctime: i64,
    nanos: i64,
}

#[derive(Default)]
pub struct Cache {
    verified: indexmap::IndexMap<String, Stamp>,
    #[cfg(target_os = "macos")]
    items: std::collections::HashMap<u64, u64>,
}

impl Cache {
    pub fn open(&mut self, ptr: &Pointer, repo: &Repository, fetch: bool) -> io::Result<File> {
        let file = match open_regular(&ptr.path(storage(repo))) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound && fetch => {
                return Err(io::Error::other(Missing(ptr.clone())));
            }
            Err(e) => {
                log::error!("LFS object {} unavailable: {e}", ptr.oid);
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
        };
        let meta = file.metadata()?;
        let stamp = Stamp {
            dev: meta.dev(),
            ino: meta.ino(),
            ctime: meta.ctime(),
            nanos: meta.ctime_nsec(),
        };
        if meta.len() != ptr.size
            || (self.verified.get(&ptr.oid) != Some(&stamp) && digest(&file, io::sink())? != *ptr)
        {
            log::error!("Invalid size or SHA-256 for LFS object {}", ptr.oid);
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        self.verified.insert(ptr.oid.clone(), stamp);
        if self.verified.len() > 256 {
            self.verified.shift_remove_index(0);
        }
        Ok(file)
    }

    // A writable descriptor must never refer to the shared object store.
    pub fn expand(
        &mut self,
        ptr: &Pointer,
        repo: &Repository,
        path: &Path,
        fetch: bool,
    ) -> io::Result<()> {
        use std::io::Seek;
        let mut src = self.open(ptr, repo, fetch)?;
        src.rewind()?;
        let mut tmp = tempfile::NamedTempFile::new_in(repo.path())?;
        io::copy(&mut src, &mut tmp)?;
        self.replace(tmp, path)
    }

    // The local pointer and hydrated payload are two representations of
    // one FSKit item. A peer checkout does not go through this substitution.
    #[cfg(target_os = "macos")]
    pub fn item_inode(&self, inode: u64) -> u64 {
        self.items.get(&inode).copied().unwrap_or(inode)
    }

    fn replace(&mut self, tmp: tempfile::NamedTempFile, path: &Path) -> io::Result<()> {
        let old = path.symlink_metadata()?;
        tmp.as_file().set_permissions(old.permissions())?;
        tmp.as_file().sync_all()?;
        #[cfg(target_os = "macos")]
        let new = tmp.as_file().metadata()?.ino();
        tmp.persist(path)?;
        #[cfg(target_os = "macos")]
        if old.nlink() == 1 {
            let item = self.items.remove(&old.ino()).unwrap_or(old.ino());
            self.items.insert(new, item);
        }
        Ok(())
    }
}

// Cache bytes durably before substituting the Git pointer. A failed transfer
// leaves a recoverable local commit and the worker retries before Git push.
// Report the replacement immediately, even if a later commit step fails.
pub fn clean(
    repo: &Repository,
    index: &git2::Index,
    path: &Path,
    threshold: u64,
    cache: &mut Cache,
) -> Result<bool> {
    // Enumeration includes deleted entries. Do not follow a replacement
    // symlink through an ancestor of an old index path.
    let mut full = repo.workdir().context("missing checkout")?.to_owned();
    let mut parts = path.iter().peekable();
    let meta = loop {
        full.push(parts.next().context("empty index path")?);
        match full.symlink_metadata() {
            Ok(m) if parts.peek().is_none() => break m,
            Ok(m) if m.is_dir() => (),
            Ok(_) => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.into()),
        }
    };
    if !meta.is_file()
        || meta.len() == 0
        || path.ends_with(".gitattributes")
        || path.ends_with(".gitmodules")
        || path.ends_with(".lfsconfig")
        || path.ends_with(".gitignore")
    {
        return Ok(false);
    }
    let tracked =
        repo.get_attr_bytes(path, "filter", git2::AttrCheckFlags::FILE_THEN_INDEX)? == Some(b"lfs");
    if !tracked && (threshold == 0 || meta.len() < threshold) {
        // Preserve threshold-selected LFS files across truncation and
        // read/write opens on a mount using a different threshold.
        let Some(old) = index.get_path(path, 0) else {
            return Ok(false);
        };
        if !Pointer::candidate(old.file_size.into())
            || Pointer::parse(repo.find_blob(old.id)?.content()).is_none()
        {
            return Ok(false);
        }
    }
    let file = open_regular(&full)?;
    if Pointer::read(&file, meta.len())?.is_some() {
        return Ok(false);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(repo.path())?;
    let pointer = digest(&file, &mut tmp)?;
    ensure!(pointer.size == meta.len(), "LFS file changed while staging");
    let dest = pointer.path(storage(repo));
    fs::create_dir_all(dest.parent().unwrap())?;
    tmp.as_file().sync_all()?;
    tmp.persist(&dest)?;
    let mut text = tempfile::NamedTempFile::new_in(repo.path())?;
    text.write_all(pointer.encode().as_bytes())?;
    cache.replace(text, &full)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn v1_and_legacy_are_strict() {
        let p = Pointer {
            oid: "a".repeat(64),
            size: 456,
        };
        let text = p.encode();
        for v in [VERSION, LEGACY] {
            let input = text.replace(VERSION, v);
            assert!(Pointer::candidate(input.len() as u64));
            assert_eq!(Pointer::parse(input.as_bytes()), Some(p.clone()));
        }
        for bad in [
            text.replace("sha256:", "sha1:"),
            text.replace("aaaa", "../x"),
            text.replace("456", "-1"),
            text.replace("456", "9223372036854775808"),
            format!("{text}extra\n"),
        ] {
            assert_eq!(Pointer::parse(bad.as_bytes()), None);
        }
    }
}
