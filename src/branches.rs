//! Opt-in layout with one directory per selected branch at the mount root.
//! Every branch after the first is a linked worktree of the first checkout.
//! They share one object database, while each keeps its own HEAD, index,
//! pending batch and sync worker. A path belongs to exactly one branch.
use crate::{
    config::Config,
    fs::{Filesystem, errno, virtual_stat},
    repository::{self, Checkout},
    worker::{Shared, lock},
};
use anyhow::{Context, Result, ensure};
use git2::{BranchType, ErrorCode, Repository, WorktreeAddOptions};
use std::{
    ffi::OsString,
    io,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};

// Handle numbers cross the FSKit channel as JSON. Keep the branch number
// and the per-branch counter below 2^53 together.
const SHIFT: u32 = 48;
const LIMIT: usize = 16;
const WORKTREES: &str = "gitfs-branches";

/// A branch name is one directory. Escape `/`, and `%` itself, so the mapping
/// is reversible and never reads as a path inside another branch.
pub fn directory(branch: &str) -> String {
    branch.replace('%', "%25").replace('/', "%2F")
}

pub fn validate(branches: &[String], depth: i32) -> Result<()> {
    ensure!(
        depth == 0,
        "branches requires a full clone, remove the depth option"
    );
    ensure!(
        branches.len() <= LIMIT,
        "branches accepts at most {LIMIT} names"
    );
    for (i, branch) in branches.iter().enumerate() {
        ensure!(
            git2::Branch::name_is_valid(branch)?,
            "invalid branch in branches"
        );
        // Case-insensitive volumes would merge both checkouts and both names.
        let name = directory(branch);
        ensure!(
            branches[..i]
                .iter()
                .all(|other| !directory(other).eq_ignore_ascii_case(&name)),
            "branches lists {branch} more than once"
        );
    }
    Ok(())
}

/// Cleanup of a temporary checkout must also account for every worktree.
pub fn synced(primary: &Repository) -> Result<bool> {
    for name in primary.worktrees()?.iter().flatten() {
        let repo = Repository::open_from_worktree(&primary.find_worktree(name)?)?;
        if !Checkout::clean_and_synced(&repo)? {
            return Ok(false);
        }
    }
    Ok(true)
}

// Worktrees live in the checkout's Git directory. They share its lock, its
// lifetime and its volume, and never appear in the first branch's status.
fn attach(primary: &Repository, cfg: &Config) -> Result<Repository> {
    let name = directory(&cfg.branch);
    let parent = primary.path().join(WORKTREES);
    if !parent.try_exists()? {
        std::fs::create_dir(&parent)?;
    }
    ensure!(
        parent.symlink_metadata()?.is_dir(),
        "expected a private branch worktree directory"
    );
    let path = parent.join(&name);
    if path.try_exists()? {
        ensure!(path.symlink_metadata()?.is_dir(), "invalid branch worktree");
        let repo = Repository::open(&path)?;
        ensure!(
            repo.is_worktree()
                && repo.workdir() == Some(path.as_path())
                && repo.path().ancestors().nth(2) == Some(primary.path()),
            "repo_path belongs to another branch or remote"
        );
        Checkout::resume(&repo, cfg)?;
        return Ok(repo);
    }
    log::info!("Adding branch {} to {}", cfg.branch, path.display());
    let tip = repository::fetch(primary, cfg)
        .with_context(|| format!("could not fetch branch {}", cfg.branch))?;
    let branch = match primary.find_branch(&cfg.branch, BranchType::Local) {
        Ok(branch) => branch,
        Err(e) if e.code() == ErrorCode::NotFound => {
            primary.branch(&cfg.branch, &primary.find_commit(tip)?, false)?
        }
        Err(e) => return Err(e.into()),
    };
    let reference = branch.into_reference();
    let mut options = WorktreeAddOptions::new();
    options.reference(Some(&reference));
    let worktree = primary
        .worktree(&name, &path, Some(&options))
        .with_context(|| format!("could not check out branch {}", cfg.branch))?;
    Ok(Repository::open_from_worktree(&worktree)?)
}

/// Build the filesystem for either layout from the first branch's checkout.
pub fn open(repo: Repository, cfg: &Arc<Config>) -> Result<Filesystem> {
    if cfg.branches.is_empty() {
        return Filesystem::new(repo, cfg.clone());
    }
    let network = Arc::new(Mutex::new(()));
    let mut branches = Vec::new();
    for (i, name) in cfg.branches.iter().enumerate() {
        let mut single = Config::clone(cfg);
        single.branch = name.clone();
        single.branches.clear();
        let tree = if i == 0 {
            Repository::open(repo.workdir().context("bare checkout")?)?
        } else {
            attach(&repo, &single)?
        };
        let mut fs = Filesystem::new(tree, Arc::new(single))?;
        fs.network = network.clone();
        branches.push(Branch {
            name: name.clone(),
            directory: directory(name).into(),
            state: Arc::new(Mutex::new(fs)),
        });
    }
    Filesystem::router(
        repo,
        cfg.clone(),
        Router {
            branches,
            answer: Vec::new(),
            #[cfg(target_os = "linux")]
            directories: Default::default(),
            #[cfg(target_os = "linux")]
            next: 1,
        },
    )
}

/// One sync target per branch. A single-branch mount is its own target.
/// Kernel notifications of a branch apply below that branch's directory.
pub fn targets(state: &Shared) -> Result<Vec<(Option<String>, Shared)>> {
    let mut fs = lock(state)?;
    let notify = fs.invalidate.clone();
    let Some(router) = &fs.branches else {
        return Ok(vec![(None, state.clone())]);
    };
    let mut targets = Vec::new();
    for branch in &router.branches {
        if let Some(notify) = notify.clone() {
            let directory = branch.directory.clone();
            lock(&branch.state)?.invalidate = Some(Arc::new(move |mut changes| {
                changes.branch = Some(directory.clone());
                notify(changes)
            }));
        }
        targets.push((Some(branch.name.clone()), branch.state.clone()));
    }
    // Page reuse is revoked per checkout. Branches don't share that state.
    fs.keep_pages = false;
    Ok(targets)
}

struct Branch {
    name: String,
    directory: OsString,
    state: Shared,
}

pub struct Router {
    branches: Vec<Branch>,
    answer: Vec<u8>,
    // Linux opens a directory before naming it. Bind the branch on first use.
    #[cfg(target_os = "linux")]
    directories: std::collections::HashMap<u64, Option<(usize, u64)>>,
    #[cfg(target_os = "linux")]
    next: u64,
}

fn read_only<T>() -> io::Result<T> {
    Err(errno(libc::EROFS))
}

impl Router {
    pub fn states(&self) -> impl Iterator<Item = &Shared> {
        self.branches.iter().map(|branch| &branch.state)
    }

    fn route(&self, path: &Path) -> io::Result<Option<(usize, PathBuf)>> {
        let relative = path.strip_prefix("/").map_err(|_| errno(libc::EINVAL))?;
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(errno(libc::EACCES));
        }
        let mut parts = relative.iter();
        let Some(first) = parts.next() else {
            return Ok(None);
        };
        let index = self
            .branches
            .iter()
            .position(|branch| branch.directory == first)
            .ok_or_else(|| errno(libc::ENOENT))?;
        Ok(Some((index, Path::new("/").join(parts.as_path()))))
    }

    fn branch(&self, index: usize) -> io::Result<MutexGuard<'_, Filesystem>> {
        let mut fs = self.branches[index]
            .state
            .lock()
            .map_err(|_| errno(libc::EIO))?;
        fs.last_access = Instant::now();
        Ok(fs)
    }

    // The root is read-only, including for names that are not a branch.
    fn owned(&self, path: &Path) -> io::Result<Option<(usize, PathBuf)>> {
        match self.route(path) {
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(None),
            route => route,
        }
    }

    // None is the mount root, which only lists the branch directories.
    fn enter<T>(
        &self,
        path: &Path,
        operation: impl FnOnce(&mut Filesystem, &Path) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let Some((index, rest)) = self.route(path)? else {
            return Ok(None);
        };
        operation(&mut *self.branch(index)?, &rest).map(Some)
    }

    fn mutate(
        &self,
        path: &Path,
        operation: impl FnOnce(&mut Filesystem, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some((index, rest)) = self.owned(path)? else {
            return read_only();
        };
        operation(&mut *self.branch(index)?, &rest)
    }

    // A rename or hard link can never move content between two branches.
    fn pair(
        &self,
        old: &Path,
        new: &Path,
        operation: impl FnOnce(&mut Filesystem, &Path, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let (Some((from, old)), Some((to, new))) = (self.owned(old)?, self.owned(new)?) else {
            return read_only();
        };
        if from != to {
            return Err(errno(libc::EXDEV));
        }
        operation(&mut *self.branch(from)?, &old, &new)
    }

    fn owner(&self, id: u64) -> io::Result<(usize, u64)> {
        let index = (id >> SHIFT) as usize;
        if index == 0 || index > self.branches.len() {
            return Err(errno(libc::EBADF));
        }
        Ok((index - 1, id & ((1 << SHIFT) - 1)))
    }

    fn handle<T>(
        &self,
        id: u64,
        operation: impl FnOnce(&mut Filesystem, u64) -> io::Result<T>,
    ) -> io::Result<T> {
        let (index, id) = self.owner(id)?;
        operation(&mut *self.branch(index)?, id)
    }

    pub fn busy(&self) -> bool {
        self.states()
            .any(|state| state.lock().map_or(true, |fs| fs.busy()))
    }

    pub fn stat(&self, path: &Path, config: &Config, mounted: i64) -> io::Result<libc::stat> {
        if let Some(stat) = self.enter(path, |fs, path| fs.stat(path))? {
            return Ok(stat);
        }
        let mut stat = virtual_stat(libc::S_IFDIR | 0o555, mounted);
        stat.st_uid = config.uid;
        stat.st_gid = config.gid;
        Ok(stat)
    }

    #[cfg(any(test, target_os = "linux"))]
    pub fn access(&self, path: &Path, mode: i32) -> io::Result<()> {
        match self.enter(path, |fs, path| fs.access(path, mode))? {
            None if mode & libc::W_OK != 0 => read_only(),
            _ => Ok(()),
        }
    }

    pub fn list(&self, path: &Path) -> io::Result<Vec<OsString>> {
        Ok(self
            .enter(path, |fs, path| fs.list(path))?
            .unwrap_or_else(|| self.branches.iter().map(|b| b.directory.clone()).collect()))
    }

    pub fn readlink(&self, path: &Path) -> io::Result<PathBuf> {
        self.enter(path, |fs, path| fs.readlink(path))?
            .ok_or_else(|| errno(libc::EINVAL))
    }

    pub fn open(
        &self,
        path: &Path,
        flags: i32,
        create: Option<u32>,
        inode: Option<u64>,
    ) -> io::Result<u64> {
        let writable = flags & libc::O_ACCMODE != libc::O_RDONLY
            || create.is_some()
            || flags & (libc::O_TRUNC | libc::O_CREAT | libc::O_APPEND) != 0;
        let route = if writable {
            self.owned(path)?
        } else {
            self.route(path)?
        };
        let Some((index, rest)) = route else {
            return Err(errno(if writable { libc::EROFS } else { libc::EISDIR }));
        };
        let id = self
            .branch(index)?
            .open_checked(&rest, flags, create, inode)?;
        Ok(((index as u64 + 1) << SHIFT) | id)
    }

    pub fn open_file_stat(&self, id: u64) -> io::Result<Option<libc::stat>> {
        if id >> SHIFT == 0 {
            return Ok(None);
        }
        self.handle(id, |fs, id| fs.open_file_stat(id))
    }

    pub fn read(&self, id: u64, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        self.handle(id, |fs, id| fs.read(id, buf, offset))
    }

    pub fn write(&self, id: u64, data: &[u8], offset: u64) -> io::Result<usize> {
        self.handle(id, |fs, id| fs.write(id, data, offset))
    }

    pub fn flush(&self, id: u64, sync: bool, datasync: bool) -> io::Result<()> {
        self.handle(id, |fs, id| fs.flush(id, sync, datasync))
    }

    pub fn release(&mut self, id: u64) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(bound) = self.directories.remove(&id) {
            return match bound {
                Some((index, id)) => self.branch(index)?.release(id),
                None => Ok(()),
            };
        }
        self.handle(id, |fs, id| fs.release(id))
    }

    pub fn truncate(
        &self,
        path: &Path,
        size: u64,
        handle: Option<u64>,
        inode: Option<u64>,
    ) -> io::Result<()> {
        let Some((index, rest)) = self.owned(path)? else {
            return read_only();
        };
        let handle = match handle.map(|id| self.owner(id)).transpose()? {
            Some((owner, _)) if owner != index => return Err(errno(libc::EBADF)),
            handle => handle.map(|(_, id)| id),
        };
        self.branch(index)?
            .truncate_checked(&rest, size, handle, inode)
    }

    pub fn mkdir(&self, path: &Path, mode: u32) -> io::Result<()> {
        self.mutate(path, |fs, path| fs.mkdir(path, mode))
    }

    pub fn rmdir(&self, path: &Path) -> io::Result<()> {
        self.mutate(path, |fs, path| fs.rmdir(path))
    }

    pub fn unlink(&self, path: &Path) -> io::Result<()> {
        self.mutate(path, |fs, path| fs.unlink(path))
    }

    pub fn rename(&self, old: &Path, new: &Path) -> io::Result<()> {
        self.pair(old, new, |fs, old, new| fs.rename(old, new))
    }

    pub fn symlink(&self, target: &Path, path: &Path) -> io::Result<()> {
        self.mutate(path, |fs, path| fs.symlink(target, path))
    }

    pub fn link(&self, old: &Path, new: &Path) -> io::Result<()> {
        self.pair(old, new, |fs, old, new| fs.link(old, new))
    }

    pub fn chmod(&self, path: &Path, mode: u32) -> io::Result<()> {
        self.mutate(path, |fs, path| fs.chmod(path, mode))
    }

    pub fn chown(&self, path: &Path, uid: u32, gid: u32) -> io::Result<()> {
        self.mutate(path, |fs, path| fs.chown(path, uid, gid))
    }

    pub fn utimens(&self, path: &Path, times: [libc::timespec; 2]) -> io::Result<()> {
        self.mutate(path, |fs, path| fs.utimens(path, times))
    }

    // Each branch indexes its own directory. Copy the answer out of its lock.
    pub fn search(&mut self, path: &Path, uid: u32, query: &str, indexed: bool) -> io::Result<()> {
        let Some((index, rest)) = self.route(path)? else {
            return Err(errno(if indexed { libc::ENODATA } else { libc::ENOSYS }));
        };
        let answer = self.branch(index)?.search(&rest, uid, query)?.to_vec();
        self.answer = answer;
        Ok(())
    }

    pub fn answer(&self) -> &[u8] {
        &self.answer
    }

    #[cfg(target_os = "linux")]
    pub fn enable_probe_reuse(&self) {
        for state in self.states() {
            if let Ok(mut fs) = state.lock() {
                fs.enable_probe_reuse();
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub fn opendir(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        self.directories.insert(id, None);
        id
    }

    #[cfg(target_os = "linux")]
    pub fn directory_page(
        &mut self,
        id: u64,
        path: &Path,
        start: usize,
        plus: bool,
    ) -> io::Result<Option<crate::fs::DirectoryPage>> {
        let bound = *self
            .directories
            .get(&id)
            .ok_or_else(|| errno(libc::EBADF))?;
        let Some((index, rest)) = self.route(path)? else {
            return Ok(None);
        };
        let mut fs = self.branch(index)?;
        let handle = match bound {
            Some((owner, handle)) if owner == index => handle,
            _ => fs.opendir(),
        };
        let page = fs.directory_page(handle, &rest, start, plus);
        drop(fs);
        if let Some((owner, stale)) = bound.filter(|b| *b != (index, handle)) {
            let _ = self.branch(owner)?.release(stale);
        }
        self.directories.insert(id, Some((index, handle)));
        page
    }

    #[cfg(target_os = "linux")]
    pub fn read_path(&self, path: &Path, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        self.enter(path, |fs, path| fs.read_path(path, buf, offset))?
            .ok_or_else(|| errno(libc::EISDIR))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Cli, tests::upstream, worker::Worker};
    use clap::Parser;
    use git2::{Oid, RepositoryInitOptions};
    use std::time::Duration;

    const LOGIN: &str = "feature/login";

    struct Mount {
        tmp: tempfile::TempDir,
        remote: Repository,
        checkout: Checkout,
        fs: Filesystem,
    }

    fn peer(remote: &Repository, branch: &str, changes: &[(&str, Option<&[u8]>)]) -> Oid {
        remote.set_head(&format!("refs/heads/{branch}")).unwrap();
        let id = upstream(remote, changes);
        remote.set_head("refs/heads/main").unwrap();
        id
    }

    fn open_in(dir: &Path, options: &str) -> Result<(Checkout, Filesystem)> {
        let args = [
            "gitfs".to_owned(),
            dir.join("remote.git").display().to_string(),
            dir.join("mnt").display().to_string(),
            "-o".into(),
            format!(
                "repo_path={},committer_name=Local,committer_email=local@example.test,sentry_dsn=",
                dir.join("clone").display()
            ),
            "-o".into(),
            options.into(),
        ];
        let mut cfg = Cli::try_parse_from(args)?.config()?;
        cfg.prepare()?;
        let (checkout, repo) = Checkout::clone(&cfg)?;
        Ok((checkout, open(repo, &Arc::new(cfg))?))
    }

    fn mount(options: &str) -> Mount {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::create_dir(dir.join("mnt")).unwrap();
        let remote = Repository::init_opts(
            dir.join("remote.git"),
            RepositoryInitOptions::new().bare(true).initial_head("main"),
        )
        .unwrap();
        let base = upstream(&remote, &[("file", Some(b"original"))]);
        remote
            .branch(LOGIN, &remote.find_commit(base).unwrap(), false)
            .unwrap();
        peer(
            &remote,
            LOGIN,
            &[("file", Some(b"login")), ("form", Some(b"fields"))],
        );
        let (checkout, fs) = open_in(
            dir,
            format!("branches=main:{LOGIN},{options}").trim_end_matches(','),
        )
        .unwrap();
        Mount {
            tmp,
            remote,
            checkout,
            fs,
        }
    }

    fn tip(repo: &Repository, branch: &str) -> Oid {
        repo.refname_to_id(&format!("refs/heads/{branch}")).unwrap()
    }

    fn published(repo: &Repository, branch: &str, path: &str) -> Option<Vec<u8>> {
        let tree = repo.find_commit(tip(repo, branch)).unwrap().tree().unwrap();
        let id = tree.get_path(Path::new(path)).ok()?.id();
        Some(repo.find_blob(id).unwrap().content().to_vec())
    }

    fn write(fs: &mut Filesystem, path: &str, data: &[u8]) {
        let path = Path::new(path);
        let id = if fs.stat(path).is_ok() {
            fs.open(path, libc::O_RDWR | libc::O_TRUNC, None)
        } else {
            fs.open(path, libc::O_RDWR, Some(0o644))
        }
        .unwrap();
        assert_eq!(fs.write(id, data, 0).unwrap(), data.len());
        fs.release(id).unwrap();
    }

    fn read(fs: &mut Filesystem, path: &str) -> Vec<u8> {
        let id = fs.open(path.as_ref(), libc::O_RDONLY, None).unwrap();
        let mut data = [0; 512];
        let len = fs.read(id, &mut data, 0).unwrap();
        fs.release(id).unwrap();
        data[..len].to_vec()
    }

    fn code<T>(result: io::Result<T>) -> Option<i32> {
        result.err().and_then(|e| e.raw_os_error())
    }

    fn wait_for(mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < Duration::from_secs(10), "timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn state(fs: &Filesystem, index: usize) -> Shared {
        fs.branches
            .as_ref()
            .unwrap()
            .states()
            .nth(index)
            .unwrap()
            .clone()
    }

    #[test]
    fn slashes_and_percent_signs_map_to_one_reversible_directory() {
        assert_eq!(directory("main"), "main");
        assert_eq!(directory(LOGIN), "feature%2Flogin");
        assert_eq!(directory("a%2Fb"), "a%252Fb");
        assert_ne!(directory("a%2Fb"), directory("a/b"));
    }

    #[test]
    fn selected_branches_are_sibling_directories() {
        let mut m = mount("");
        let fs = &mut m.fs;
        assert_eq!(fs.list("/".as_ref()).unwrap(), ["main", "feature%2Flogin"]);
        assert_eq!(fs.list("/main".as_ref()).unwrap(), ["current", "history"]);
        for dir in ["/", "/main", "/feature%2Flogin", "/feature%2Flogin/current"] {
            let stat = fs.stat(dir.as_ref()).unwrap();
            assert_eq!(stat.st_mode & libc::S_IFMT, libc::S_IFDIR, "{dir}");
            assert_eq!(stat.st_uid, fs.config.uid);
        }
        assert_eq!(read(fs, "/main/current/file"), b"original");
        assert_eq!(read(fs, "/feature%2Flogin/current/file"), b"login");
        assert_eq!(read(fs, "/feature%2Flogin/current/form"), b"fields");
        assert_eq!(
            code(fs.stat("/main/current/form".as_ref())),
            Some(libc::ENOENT)
        );
        assert_eq!(
            fs.list("/feature%2Flogin/current".as_ref()).unwrap(),
            ["file", "form"]
        );
        assert_eq!(fs.list("/main/history".as_ref()).unwrap().len(), 1);
        // A slash in a branch name never becomes a directory level.
        for missing in [
            "/feature",
            "/feature/login",
            "/current",
            "/history",
            "/Main",
        ] {
            assert_eq!(code(fs.stat(missing.as_ref())), Some(libc::ENOENT));
            assert_eq!(code(fs.list(missing.as_ref())), Some(libc::ENOENT));
        }
        assert_eq!(code(fs.stat("/main/../main".as_ref())), Some(libc::EACCES));
        assert_eq!(code(fs.readlink("/".as_ref())), Some(libc::EINVAL));
        assert_eq!(
            code(fs.open("/".as_ref(), libc::O_RDONLY, None)),
            Some(libc::EISDIR)
        );
        fs.access("/".as_ref(), libc::R_OK).unwrap();
        fs.access("/main/current".as_ref(), libc::W_OK).unwrap();
        assert_eq!(code(fs.access("/".as_ref(), libc::W_OK)), Some(libc::EROFS));
    }

    #[test]
    fn the_root_and_branch_directories_are_read_only() {
        let mut m = mount("");
        let fs = &mut m.fs;
        assert_eq!(code(fs.mkdir("/new".as_ref(), 0o755)), Some(libc::EROFS));
        assert_eq!(code(fs.rmdir("/main".as_ref())), Some(libc::EROFS));
        assert_eq!(code(fs.unlink("/main".as_ref())), Some(libc::EROFS));
        assert_eq!(
            code(fs.open("/new".as_ref(), libc::O_WRONLY, Some(0o644))),
            Some(libc::EROFS)
        );
        assert_eq!(
            code(fs.open("/new".as_ref(), libc::O_RDONLY, None)),
            Some(libc::ENOENT)
        );
        assert_eq!(
            code(fs.rename("/main".as_ref(), "/other".as_ref())),
            Some(libc::EROFS)
        );
        assert_eq!(
            code(fs.symlink("file".as_ref(), "/link".as_ref())),
            Some(libc::EROFS)
        );
        assert_eq!(
            code(fs.truncate("/new".as_ref(), 0, None)),
            Some(libc::EROFS)
        );
        // The worktrees live inside the first checkout's Git directory.
        assert_eq!(
            code(fs.stat("/main/current/.git".as_ref())),
            Some(libc::ENOENT)
        );
        assert_eq!(
            code(fs.stat("/feature%2Flogin/current/.git".as_ref())),
            Some(libc::ENOENT)
        );
        assert!(m.checkout.path.join(".git/gitfs-branches").is_dir());
    }

    // The worktree's .git is a file. No other name may reach it either.
    #[cfg(target_os = "macos")]
    #[test]
    fn aliases_of_a_worktree_git_file_stay_hidden() {
        let mut m = mount("");
        let root = state(&m.fs, 1).lock().unwrap().root.clone();
        let pointer = std::fs::read(root.join(".git")).unwrap();
        std::fs::hard_link(root.join(".git"), root.join("alias")).unwrap();
        let fs = &mut m.fs;
        for path in [
            "/feature%2Flogin/current/alias",
            "/feature%2Flogin/current/.GIT",
        ] {
            assert_eq!(code(fs.stat(path.as_ref())), Some(libc::ENOENT));
            assert_eq!(
                code(fs.open(path.as_ref(), libc::O_RDONLY, None)),
                Some(libc::ENOENT)
            );
            assert_eq!(
                code(fs.open(path.as_ref(), libc::O_WRONLY | libc::O_TRUNC, None)),
                Some(libc::ENOENT)
            );
            assert_eq!(code(fs.unlink(path.as_ref())), Some(libc::ENOENT));
        }
        assert_eq!(std::fs::read(root.join(".git")).unwrap(), pointer);
        assert_eq!(read(fs, "/feature%2Flogin/current/file"), b"login");
    }

    #[test]
    fn root_layout_keeps_history_inside_each_branch() {
        let mut m = mount("current_path=/");
        let fs = &mut m.fs;
        assert_eq!(fs.list("/main".as_ref()).unwrap(), ["file", "history"]);
        fs.access("/main".as_ref(), libc::W_OK).unwrap();
        assert_eq!(read(fs, "/feature%2Flogin/form"), b"fields");
        write(fs, "/feature%2Flogin/note", b"draft");
        assert_eq!(code(fs.stat("/main/note".as_ref())), Some(libc::ENOENT));
    }

    #[test]
    fn search_answers_from_the_branch_that_owns_the_directory() {
        let mut m = mount("search_index=.");
        let fs = &mut m.fs;
        let uid = fs.config.uid;
        let main = Path::new("/main/current");
        let login = Path::new("/feature%2Flogin/current");
        assert_eq!(fs.search(main, uid, "original").unwrap(), br#"["file"]"#);
        assert_eq!(fs.search(login, uid, "original").unwrap(), b"[]");
        assert_eq!(fs.search(login, uid, "fields").unwrap(), br#"["form"]"#);
        write(fs, "/feature%2Flogin/current/note", b"fields too");
        assert_eq!(
            fs.search(login, uid, "fields").unwrap(),
            br#"["form","note"]"#
        );
        assert_eq!(fs.search(main, uid, "fields").unwrap(), b"[]");
        for other in ["/", "/main", "/main/history"] {
            assert_eq!(
                code(fs.search(other.as_ref(), uid, "fields")),
                Some(libc::ENODATA)
            );
        }
        let mut plain = mount("");
        assert_eq!(
            code(plain.fs.search("/".as_ref(), uid, "fields")),
            Some(libc::ENOSYS)
        );
    }

    #[test]
    fn stale_items_cannot_open_or_truncate_a_replacement_on_a_sibling_branch() {
        let mut m = mount("");
        let file = "/feature%2Flogin/current/file";
        let path = Path::new(file);
        let old = m.fs.stat(path).unwrap().st_ino;
        m.fs.rename(path, "/feature%2Flogin/current/old".as_ref())
            .unwrap();
        write(&mut m.fs, file, b"replacement");
        assert_ne!(m.fs.stat(path).unwrap().st_ino, old);
        assert_eq!(
            code(m.fs.open_checked(path, libc::O_RDWR, None, Some(old))),
            Some(libc::ESTALE)
        );
        assert_eq!(
            code(m.fs.truncate_checked(path, 0, None, Some(old))),
            Some(libc::ESTALE)
        );
        assert_eq!(read(&mut m.fs, file), b"replacement");
        let current = m.fs.stat(path).unwrap().st_ino;
        m.fs.truncate_checked(path, 3, None, Some(current)).unwrap();
        assert_eq!(read(&mut m.fs, file), b"rep");
    }

    #[test]
    fn handles_and_moves_stay_inside_their_branch() {
        let mut m = mount("");
        let fs = &mut m.fs;
        let main = fs
            .open("/main/current/file".as_ref(), libc::O_RDWR, None)
            .unwrap();
        let login = fs
            .open("/feature%2Flogin/current/file".as_ref(), libc::O_RDWR, None)
            .unwrap();
        assert_ne!(main, login);
        assert!(fs.busy());
        let mut data = [0; 16];
        assert_eq!(fs.read(login, &mut data, 0).unwrap(), 5);
        assert_eq!(fs.read(main, &mut data, 0).unwrap(), 8);
        let reader = fs
            .open(
                "/feature%2Flogin/current/file".as_ref(),
                libc::O_RDONLY,
                None,
            )
            .unwrap();
        assert_eq!(fs.open_file_stat(reader).unwrap().unwrap().st_size, 5);
        fs.release(reader).unwrap();
        assert_eq!(
            code(fs.truncate("/main/current/file".as_ref(), 2, Some(login))),
            Some(libc::EBADF)
        );
        fs.truncate("/main/current/file".as_ref(), 4, Some(main))
            .unwrap();
        fs.write(login, b"LOGIN", 0).unwrap();
        fs.flush(login, true, false).unwrap();
        fs.release(main).unwrap();
        fs.release(login).unwrap();
        assert!(!fs.busy());
        for bad in [0, 7, login, 9 << SHIFT] {
            assert_eq!(code(fs.read(bad, &mut data, 0)), Some(libc::EBADF));
        }
        assert_eq!(read(fs, "/main/current/file"), b"orig");
        assert_eq!(read(fs, "/feature%2Flogin/current/file"), b"LOGIN");
        for (old, new) in [
            ("/main/current/file", "/feature%2Flogin/current/moved"),
            ("/feature%2Flogin/current/form", "/main/current/form"),
        ] {
            assert_eq!(
                code(fs.rename(old.as_ref(), new.as_ref())),
                Some(libc::EXDEV)
            );
            assert_eq!(code(fs.link(old.as_ref(), new.as_ref())), Some(libc::EXDEV));
        }
        fs.rename(
            "/feature%2Flogin/current/form".as_ref(),
            "/feature%2Flogin/current/renamed".as_ref(),
        )
        .unwrap();
        fs.mkdir("/main/current/dir".as_ref(), 0o755).unwrap();
        assert_eq!(
            fs.list("/feature%2Flogin/current".as_ref()).unwrap(),
            ["file", "renamed"]
        );
        assert_eq!(fs.list("/main/current".as_ref()).unwrap(), ["dir", "file"]);
    }

    #[test]
    fn edits_are_committed_and_pushed_only_to_the_owning_branch() {
        let mut m = mount("merge_timeout=0.03,fetch_timeout=0.05,min_idle_times=100");
        let main = tip(&m.remote, "main");
        write(&mut m.fs, "/feature%2Flogin/current/file", b"edited");
        write(&mut m.fs, "/feature%2Flogin/current/new", b"added");
        assert_eq!(read(&mut m.fs, "/main/current/file"), b"original");
        let shared: Shared = Arc::new(Mutex::new(m.fs));
        let worker = Worker::start(shared.clone()).unwrap();
        wait_for(|| published(&m.remote, LOGIN, "new").is_some());
        assert_eq!(published(&m.remote, LOGIN, "file").unwrap(), b"edited");
        assert_eq!(tip(&m.remote, "main"), main);
        // Each branch follows only its own upstream.
        peer(&m.remote, "main", &[("file", Some(b"peer"))]);
        wait_for(|| read(&mut shared.lock().unwrap(), "/main/current/file") == b"peer");
        {
            let mut fs = shared.lock().unwrap();
            assert_eq!(read(&mut fs, "/feature%2Flogin/current/file"), b"edited");
            assert_eq!(
                code(fs.stat("/main/current/new".as_ref())),
                Some(libc::ENOENT)
            );
            write(&mut fs, "/main/current/final", b"shutdown");
            write(&mut fs, "/feature%2Flogin/current/final", b"login shutdown");
        }
        // Shutdown publishes the pending work of every branch.
        worker.finish().unwrap();
        assert_eq!(published(&m.remote, "main", "final").unwrap(), b"shutdown");
        assert_eq!(
            published(&m.remote, LOGIN, "final").unwrap(),
            b"login shutdown"
        );
        assert_eq!(published(&m.remote, "main", "new"), None);
        let fs = shared.lock().unwrap();
        assert!(synced(&fs.repo).unwrap());
    }

    #[test]
    fn branches_share_one_object_database() {
        let mut m = mount("");
        write(&mut m.fs, "/feature%2Flogin/current/file", b"shared");
        let login = state(&m.fs, 1);
        let mut branch = login.lock().unwrap();
        branch.commit().unwrap();
        let commit = branch.repo.head().unwrap().target().unwrap();
        assert!(branch.repo.is_worktree());
        assert!(branch.root.join(".git").is_file());
        assert!(!branch.repo.path().join("objects").exists());
        // The first checkout reads the commit without any transfer.
        assert_eq!(tip(&m.fs.repo, LOGIN), commit);
        assert!(m.fs.repo.find_commit(commit).is_ok());
        assert_eq!(tip(&m.fs.repo, "main"), tip(&m.remote, "main"));
        assert!(!synced(&m.fs.repo).unwrap());
        assert!(Checkout::clean_and_synced(&m.fs.repo).unwrap());
    }

    #[test]
    fn lfs_objects_of_every_branch_live_in_the_shared_store() {
        let mut m = mount("lfs_size_threshold=0");
        write(
            &mut m.fs,
            "/feature%2Flogin/current/.gitattributes",
            b"*.bin filter=lfs diff=lfs merge=lfs -text\n",
        );
        write(&mut m.fs, "/feature%2Flogin/current/data.bin", b"abc");
        let login = state(&m.fs, 1);
        login.lock().unwrap().commit().unwrap();
        let oid = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let pointer = published(&m.fs.repo, LOGIN, "data.bin").unwrap();
        assert!(String::from_utf8(pointer).unwrap().contains(oid));
        let object = format!("lfs/objects/ba/78/{oid}");
        assert!(m.fs.repo.path().join(&object).is_file());
        assert!(!login.lock().unwrap().repo.path().join("lfs").exists());
        let path = "/feature%2Flogin/current/data.bin";
        assert_eq!(read(&mut m.fs, path), b"abc");
        assert_eq!(m.fs.stat(path.as_ref()).unwrap().st_size, 3);
        m.fs.truncate(path.as_ref(), 2, None).unwrap();
        login.lock().unwrap().commit().unwrap();
        assert_eq!(read(&mut m.fs, path), b"ab");
        assert!(
            login
                .lock()
                .unwrap()
                .repo
                .statuses(None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn refuse_redirected_worktrees_and_unexpected_remotes_before_fetching() {
        let m = mount("");
        let sibling = state(&m.fs, 1);
        let fs = lock(&sibling).unwrap();
        let mut cfg = Config::clone(&fs.config);
        cfg.remote = "other.git".to_owned();
        let error = Checkout::resume(&fs.repo, &cfg).unwrap_err();
        assert!(error.to_string().contains("another branch or remote"));
        let parent = m.fs.repo.path().join(WORKTREES);
        let redirected = m.tmp.path().join("elsewhere");
        std::fs::rename(&parent, &redirected).unwrap();
        std::os::unix::fs::symlink(&redirected, &parent).unwrap();
        let error = attach(&m.fs.repo, &fs.config).err().unwrap();
        assert!(
            error
                .to_string()
                .contains("private branch worktree directory")
        );
    }

    #[test]
    fn remount_follows_upstream_and_refuses_unpublished_work() {
        let m = mount("");
        let dir = m.tmp.path();
        let options = format!("branches=main:{LOGIN}");
        drop(m.fs);
        m.checkout.clean().unwrap();
        peer(&m.remote, LOGIN, &[("form", Some(b"more fields"))]);
        let (checkout, mut fs) = open_in(dir, &options).unwrap();
        assert_eq!(
            read(&mut fs, "/feature%2Flogin/current/form"),
            b"more fields"
        );
        assert_eq!(read(&mut fs, "/main/current/file"), b"original");
        // A different selection needs its own checkout.
        let worktree = state(&fs, 1).lock().unwrap().root.clone();
        drop(fs);
        checkout.clean().unwrap();
        assert!(open_in(dir, &format!("branch={LOGIN}")).is_err());
        std::fs::write(worktree.join("form"), "unsaved").unwrap();
        // Even a selection without that branch must not strand its work.
        for selection in [options.as_str(), "branch=main", "branches=main"] {
            let error = open_in(dir, selection).err().unwrap();
            assert!(format!("{error:#}").contains("unsynchronized work"));
        }
        assert_eq!(std::fs::read(worktree.join("form")).unwrap(), b"unsaved");
    }

    #[test]
    fn a_branch_missing_from_the_remote_fails_the_mount() {
        let m = mount("");
        let dir = m.tmp.path();
        drop(m.fs);
        m.checkout.clean().unwrap();
        std::fs::remove_dir_all(dir.join("clone")).unwrap();
        let error = open_in(dir, "branches=main:absent").err().unwrap();
        assert!(format!("{error:#}").contains("could not fetch branch absent"));
    }

    #[test]
    fn notifications_name_paths_below_the_owning_branch() {
        let m = mount("");
        let (sent, received) = std::sync::mpsc::channel();
        let mut root = m.fs;
        root.keep_pages = true;
        root.invalidate = Some(Arc::new(move |changes| {
            sent.send((
                changes.rebase("/current".as_ref()),
                changes.rebase("/".as_ref()),
                changes.rebase("/history".as_ref()),
            ))
            .unwrap();
            Ok(true)
        }));
        let shared: Shared = Arc::new(Mutex::new(root));
        let targets = targets(&shared).unwrap();
        let names: Vec<_> = targets.iter().map(|(name, _)| name.clone()).collect();
        assert_eq!(names, [Some("main".to_owned()), Some(LOGIN.to_owned())]);
        assert!(!shared.lock().unwrap().keep_pages);
        let notify = targets[1].1.lock().unwrap().invalidate.clone().unwrap();
        assert!(notify(Default::default()).unwrap());
        let paths = received.recv().unwrap();
        assert_eq!(paths.0, Path::new("/feature%2Flogin/current"));
        assert_eq!(paths.1.as_os_str(), "/feature%2Flogin");
        assert_eq!(paths.2, Path::new("/feature%2Flogin/history"));
        let single = crate::fs::CheckoutChanges::default();
        assert_eq!(single.rebase("/current".as_ref()), Path::new("/current"));
    }
}
