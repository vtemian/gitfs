use git2::Repository;
use nix::sys::{
    stat::{UtimensatFlags, lstat, utimensat},
    time::TimeSpec,
};
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::{DirBuilderExt, FileExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use crate::{
    config::Config,
    history::History,
    lfs::Pointer,
    repository::{self, Batch},
};

pub fn errno(code: i32) -> io::Error {
    io::Error::from_raw_os_error(code)
}
pub fn git_error(e: git2::Error) -> io::Error {
    if e.code() == git2::ErrorCode::NotFound {
        return errno(libc::ENOENT);
    }
    log::error!("Git object lookup failed: {e}");
    errno(libc::EIO)
}

pub fn virtual_stat(mode: libc::mode_t, time: i64) -> libc::stat {
    // All fields of the system stat record are numeric, including padding.
    let mut s: libc::stat = unsafe { std::mem::zeroed() };
    s.st_mode = mode;
    s.st_nlink = if mode & libc::S_IFMT == libc::S_IFDIR {
        2
    } else {
        1
    };
    s.st_mtime = time;
    s.st_atime = time;
    s.st_ctime = time;
    s.st_blksize = 4096;
    s
}

#[derive(Debug, PartialEq)]
enum View<'a> {
    Root,
    Current(&'a Path),
    History(&'a Path),
}

#[cfg(target_os = "linux")]
mod directory;
#[cfg(target_os = "linux")]
use directory::{DirectoryCache, DirectoryScan, Names};
#[cfg(target_os = "linux")]
pub(crate) type DirectoryPage = (Names, bool);

#[cfg(target_os = "linux")]
mod probe;
#[cfg(target_os = "linux")]
use probe::Probes;

enum Handle {
    Working {
        file: File,
        path: PathBuf,
        writable: bool,
        append: bool,
        dirty: Option<String>,
    },
    Snapshot(Arc<[u8]>),
    Object(File, Option<PathBuf>),
    #[cfg(target_os = "linux")]
    Directory(Option<DirectoryScan>),
    Stale,
}

#[derive(Debug)]
pub struct InvalidationFailure;

impl std::fmt::Display for InvalidationFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("inode invalidation failed, remount the filesystem")
    }
}
impl std::error::Error for InvalidationFailure {}

#[derive(Default)]
pub struct CheckoutChanges {
    pub current: std::collections::HashSet<PathBuf>,
    pub days: std::collections::HashSet<String>,
    /// The branch directory that owns these paths, in the branches layout.
    pub branch: Option<OsString>,
}

impl CheckoutChanges {
    pub fn is_empty(&self) -> bool {
        self.current.is_empty() && self.days.is_empty()
    }

    /// Map a mount path of the single-branch layout below the owning branch.
    pub fn rebase(&self, path: &Path) -> PathBuf {
        let Some(branch) = &self.branch else {
            return path.to_owned();
        };
        let mut full = Path::new("/").join(branch);
        if let Ok(rest) = path.strip_prefix("/")
            && !rest.as_os_str().is_empty()
        {
            full.push(rest);
        }
        full
    }
}

pub type Invalidate =
    Arc<dyn Fn(CheckoutChanges) -> Result<bool, InvalidationFailure> + Send + Sync>;

pub struct Filesystem {
    pub invalidate: Option<Invalidate>,
    pub keep_pages: bool,
    pub config: Arc<Config>,
    pub repo: Repository,
    pub root: PathBuf,
    history: History,
    lfs: crate::lfs::Cache,
    mounted: i64,
    hard_ignore: Vec<glob::Pattern>,
    submodules: Vec<PathBuf>,
    handles: HashMap<u64, Handle>,
    #[cfg(target_os = "linux")]
    reader: Option<(PathBuf, Handle)>,
    #[cfg(target_os = "linux")]
    probes: Option<Probes>,
    index: Option<crate::search::Index>,
    index_path: Option<PathBuf>,
    #[cfg(target_os = "linux")]
    directories: DirectoryCache,
    #[cfg(target_os = "linux")]
    listed: indexmap::IndexMap<PathBuf, Instant>,
    next: u64,
    pub batch: Batch,
    pub progress: crate::worker::Progress,
    pub last_change: Instant,
    pub last_access: Instant,
    /// Set only on the root of the branches layout. Every path-based call
    /// is forwarded to the branch that owns the path.
    pub branches: Option<crate::branches::Router>,
    /// Branches share one object database. One network transfer at a time.
    pub network: Arc<std::sync::Mutex<()>>,
    pub last_reader_close: Option<Instant>,
    #[cfg(target_os = "macos")]
    pub checkout_lookups: Option<std::collections::HashSet<PathBuf>>,
}

impl Filesystem {
    pub fn new(repo: Repository, config: Arc<Config>) -> anyhow::Result<Self> {
        let history = History::new(&repo, config.cache_size)?;
        Self::build(repo, config, history)
    }

    // The root of the branches layout owns no tree and no history of its own.
    pub fn router(
        repo: Repository,
        config: Arc<Config>,
        router: crate::branches::Router,
    ) -> anyhow::Result<Self> {
        let mut state = Self::build(repo, config, History::default())?;
        state.branches = Some(router);
        Ok(state)
    }

    fn build(repo: Repository, config: Arc<Config>, history: History) -> anyhow::Result<Self> {
        let root = repo.workdir().unwrap().to_path_buf();
        let hard_ignore = config
            .hard_ignore
            .iter()
            .map(|p| glob::Pattern::new(p.trim_start_matches('/')))
            .collect::<Result<_, _>>()?;
        if !config.ignore.is_empty() {
            repo.add_ignore_rule(&config.ignore)?;
        }
        let mut state = Self {
            invalidate: None,
            keep_pages: false,
            root,
            repo,
            // Config validates each component and excludes the history
            // overlay. Both transports use absolute paths within the mount.
            index_path: config.search_index.as_ref().map(|dir| {
                let mut path = Path::new("/").join(&config.current);
                if !dir.as_os_str().is_empty() {
                    path.push(dir);
                }
                path
            }),
            config,
            history,
            lfs: crate::lfs::Cache::default(),
            hard_ignore,
            submodules: vec![],
            mounted: chrono::Local::now().timestamp(),
            handles: HashMap::new(),
            next: 1,
            #[cfg(target_os = "linux")]
            reader: None,
            #[cfg(target_os = "linux")]
            probes: None,
            index: None,
            #[cfg(target_os = "linux")]
            directories: Default::default(),
            #[cfg(target_os = "linux")]
            listed: Default::default(),
            batch: Batch::default(),
            progress: Default::default(),
            last_change: Instant::now(),
            last_access: Instant::now(),
            branches: None,
            network: Default::default(),
            last_reader_close: None,
            #[cfg(target_os = "macos")]
            checkout_lookups: None,
        };
        state.update_submodules()?;
        Ok(state)
    }

    fn update_submodules(&mut self) -> anyhow::Result<()> {
        self.submodules = self
            .repo
            .submodules()?
            .iter()
            .map(|s| s.path().to_owned())
            .collect();
        Ok(())
    }

    pub fn pending_paths(&self) -> usize {
        let open = self.handles.values().filter_map(|h| match h {
            Handle::Working {
                path,
                dirty: Some(_),
                ..
            } => Some(path),
            _ => None,
        });
        self.batch
            .paths()
            .chain(open)
            .collect::<std::collections::HashSet<_>>()
            .len()
    }

    pub fn writers(&self) -> impl Iterator<Item = &Path> {
        self.handles.values().filter_map(|h| match h {
            Handle::Working {
                path,
                writable: true,
                ..
            } => Some(path.as_path()),
            _ => None,
        })
    }

    pub fn busy(&self) -> bool {
        if let Some(router) = &self.branches {
            return router.busy();
        }
        self.writers().next().is_some()
    }

    pub fn reading_current(&self) -> bool {
        self.handles.values().any(Handle::current_reader)
    }

    pub fn commit(&mut self) -> anyhow::Result<CheckoutChanges> {
        let index = &mut self.index;
        self.batch
            .commit(&self.repo, &self.config, &mut self.lfs, |path| {
                Self::index_change(index, &self.config, path);
            })?;
        let mut paths = CheckoutChanges::default();
        self.history.refresh(&self.repo, Some(&mut paths.days))?;
        Ok(paths)
    }

    #[cfg(test)]
    pub fn integrate(&mut self, upstream: git2::Oid) -> anyhow::Result<bool> {
        self.checkout(upstream, None)
    }

    #[cfg(test)]
    pub fn checkout(
        &mut self,
        upstream: git2::Oid,
        changed: Option<&mut CheckoutChanges>,
    ) -> anyhow::Result<bool> {
        let mut paths = CheckoutChanges::default();
        let notify = changed.is_some();
        let paths = changed.unwrap_or(&mut paths);
        let plan = self.prepare_checkout(upstream, paths, notify)?;
        self.install_checkout(plan, paths, notify)
    }

    pub fn prepare_checkout(
        &self,
        upstream: git2::Oid,
        paths: &mut CheckoutChanges,
        notify: bool,
    ) -> anyhow::Result<repository::Integration> {
        // Share the actual merge diff with the search index and OS notifier.
        let changed = (notify || self.index.is_some()).then_some(&mut paths.current);
        repository::prepare_integration(&self.repo, &self.config, upstream, changed)
    }

    pub fn install_checkout(
        &mut self,
        plan: repository::Integration,
        paths: &mut CheckoutChanges,
        notify: bool,
    ) -> anyhow::Result<bool> {
        #[cfg(target_os = "linux")]
        {
            self.reader.take();
            if let Some(probes) = &mut self.probes {
                probes.clear();
            }
        }
        let result = plan.install(&self.repo, &self.config);
        if let (Some(index), Some(dir)) = (&mut self.index, &self.config.search_index)
            && (result.is_err() || !index.invalidate(dir, &paths.current))
        {
            self.index = None;
        }
        // A failed checkout may have modified the worktree too. Only evict
        // reusable names. Active scans still own their original enumeration.
        #[cfg(target_os = "linux")]
        if notify {
            self.directories.invalidate(&paths.current);
        } else {
            self.directories = DirectoryCache::default();
        }
        result?;
        if plan.conflicts > 0 {
            self.progress.pending_conflicts += plan.conflicts;
            self.progress.last_conflict = Some(plan.head);
        }
        self.history
            .refresh(&self.repo, notify.then_some(&mut paths.days))?;
        self.update_submodules()?;
        Ok(plan.push)
    }

    fn view<'a>(&self, path: &'a Path) -> io::Result<View<'a>> {
        let path = path.strip_prefix("/").map_err(|_| errno(libc::EINVAL))?;
        if path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(errno(libc::EACCES));
        }
        if let Ok(p) = path.strip_prefix(&self.config.history) {
            return Ok(View::History(p));
        }
        if self.config.current == "/" {
            return Ok(View::Current(path));
        }
        if path.as_os_str().is_empty() {
            return Ok(View::Root);
        }
        path.strip_prefix(&self.config.current)
            .map(View::Current)
            .map_err(|_| errno(libc::ENOENT))
    }

    // Both adapters supply normalized paths. Recheck every parent because a remote
    // checkout can replace a directory by a symlink between two kernel requests.
    fn local(&self, relative: &Path) -> io::Result<PathBuf> {
        let mut full = self.root.clone();
        let mut parts = relative.iter().peekable();
        while let Some(part) = parts.next() {
            if part.eq_ignore_ascii_case(".git") || part.eq_ignore_ascii_case(".keep") {
                return Err(errno(libc::ENOENT));
            }
            full.push(part);
            if parts.peek().is_some() && !full.symlink_metadata()?.is_dir() {
                return Err(errno(libc::ENOTDIR));
            }
            #[cfg(target_os = "macos")]
            if let Ok(m) = full.symlink_metadata() {
                // APFS accepts aliases that differ in case or Unicode normalization.
                // In a linked worktree .git is a file, so compare identity alone.
                use std::os::unix::fs::MetadataExt;
                let git = self.root.join(".git").symlink_metadata()?;
                if (m.dev(), m.ino()) == (git.dev(), git.ino()) {
                    return Err(errno(libc::ENOENT));
                }
            }
        }
        Ok(full)
    }

    fn writable<'a>(&self, path: &'a Path) -> io::Result<(&'a Path, PathBuf)> {
        let relative = match self.view(path) {
            Ok(View::Current(p)) if !p.as_os_str().is_empty() => p,
            Err(e) if e.raw_os_error() != Some(libc::ENOENT) => return Err(e),
            _ => return Err(errno(libc::EROFS)),
        };
        let full = self.local(relative)?;
        if relative.iter().any(|p| {
            let name = p.as_bytes();
            [b".keep".as_slice(), b".gitmodules"].iter().any(|suffix| {
                name[name.len().saturating_sub(suffix.len())..].eq_ignore_ascii_case(suffix)
            })
        }) || self.submodules.iter().any(|p| relative.starts_with(p))
            || self.hard_ignore.iter().any(|pat| {
                relative.ancestors().any(|p| {
                    pat.matches_path(p)
                        || p.file_name()
                            .and_then(OsStr::to_str)
                            .is_some_and(|s| pat.matches(s))
                })
            })
            || self
                .repo
                .status_should_ignore(relative)
                .map_err(git_error)?
        {
            return Err(errno(libc::EACCES));
        }
        Ok((relative, full))
    }

    fn record(&mut self, add: Option<&Path>, remove: Option<&Path>, message: String) {
        self.batch.change(add, remove, message);
        self.last_change = Instant::now();
    }

    // An old working descriptor can refill the shared kernel page cache
    // after invalidation. Retire only affected readers, never snapshots.
    pub fn retire_readers(&mut self, changed: &std::collections::HashSet<PathBuf>) {
        for handle in self.handles.values_mut() {
            let path = match handle {
                Handle::Working {
                    path,
                    writable: false,
                    ..
                }
                | Handle::Object(_, Some(path)) => path,
                _ => continue,
            };
            if changed.contains(path) {
                *handle = Handle::Stale;
            }
        }
    }

    // A read handle for an ordinary working file already passed the LFS
    // pointer check in open(). Stat that descriptor, even after a rename.
    // Snapshots and LFS payloads still need their virtual path attributes.
    pub fn open_file_stat(&self, id: u64) -> io::Result<Option<libc::stat>> {
        if let Some(router) = &self.branches {
            return router.open_file_stat(id);
        }
        let file = match self.handles.get(&id) {
            Some(Handle::Working {
                file,
                #[cfg(target_os = "linux")]
                    writable: false,
                ..
            }) => file,
            Some(Handle::Stale) => return Err(errno(libc::ESTALE)),
            _ => return Ok(None),
        };
        let mut s = nix::sys::stat::fstat(file)?;
        s.st_uid = self.config.uid;
        s.st_gid = self.config.gid;
        Ok(Some(s))
    }

    #[cfg(target_os = "linux")]
    pub fn enable_probe_reuse(&mut self) {
        if let Some(router) = &self.branches {
            return router.enable_probe_reuse();
        }
        self.probes = Some(Probes::default());
    }

    fn working_pointer(
        &mut self,
        _path: &Path,
        full: &Path,
        stat: &libc::stat,
    ) -> io::Result<Option<Pointer>> {
        let size = stat.st_size as u64;
        #[cfg(target_os = "linux")]
        if let Some(probes) = &mut self.probes {
            return probes.inspect(_path, full, stat);
        }
        Pointer::from_regular(full, size)
    }

    fn track_change(&mut self, metadata: &fs::Metadata) {
        self.batch.track_links(metadata);
        if let Some(index) = &mut self.index {
            index.modified(metadata);
        }
    }

    fn index_change(index: &mut Option<crate::search::Index>, config: &Config, path: &Path) {
        if let (Some(warm), Some(dir)) = (index.as_mut(), &config.search_index) {
            if dir.starts_with(path) {
                // A directory or an ancestor was removed or replaced.
                *index = None;
                return;
            }
            if path.components().count() <= dir.components().count() + 1 {
                warm.namespace_changed();
            }
            if path.parent() == Some(dir.as_path())
                && let Some(name) = path.file_name()
            {
                warm.mark(name);
            }
        }
    }

    pub fn search(&mut self, path: &Path, uid: u32, query: &str) -> io::Result<&[u8]> {
        if let Some(router) = &mut self.branches {
            router.search(path, uid, query, self.config.search_index.is_some())?;
            return Ok(self.branches.as_ref().map_or(&[][..], |r| r.answer()));
        }
        let Some(dir) = &self.config.search_index else {
            return Err(errno(libc::ENOSYS));
        };
        if self.index_path.as_ref().map(|p| p.as_os_str()) != Some(path.as_os_str()) {
            return Err(errno(libc::ENODATA));
        }
        // Every mounted file has this owner. Directory read permission
        // alone must never expose other users' files through allow_other.
        if uid != self.config.uid && uid != 0 {
            return Err(errno(libc::EACCES));
        }
        if crate::search::validate_query(query).is_err() {
            return Err(errno(libc::EINVAL));
        }
        // Never expose a partially refreshed index after an error.
        if let Some(mut index) = self.index.take_if(|index| index.pending())
            && index.refresh(&self.local(dir)?, self.config.lfs.enabled)?
        {
            self.index = Some(index);
        }
        if self.index.is_none() {
            let overlay = (self.config.current == "/" && dir.as_os_str().is_empty())
                .then_some(self.config.history.as_str());
            self.index = Some(crate::search::Index::build(
                &self.local(dir)?,
                self.config.lfs.enabled,
                overlay,
            )?);
        }
        self.index.as_mut().unwrap().query(query)
    }

    pub fn stat(&mut self, path: &Path) -> io::Result<libc::stat> {
        if let Some(router) = &self.branches {
            return router.stat(path, &self.config, self.mounted);
        }
        let mut s = match self.view(path)? {
            View::Root => virtual_stat(libc::S_IFDIR | 0o555, self.mounted),
            View::History(p) => {
                self.history
                    .stat(&self.repo, p, self.mounted, self.config.lfs.enabled)?
            }
            View::Current(p) => {
                let full = self.local(p)?;
                let mut s = lstat(&full)?;
                #[cfg(target_os = "macos")]
                {
                    if let Some(paths) = &mut self.checkout_lookups {
                        paths.insert(p.to_owned());
                    }
                    s.st_ino = self.lfs.item_inode(s.st_ino);
                }
                if self.config.lfs.enabled
                    && s.st_mode & libc::S_IFMT == libc::S_IFREG
                    && Pointer::candidate(s.st_size as u64)
                    && let Some(ptr) = self.working_pointer(path, &full, &s)?
                {
                    s.st_size = ptr.size as i64;
                    s.st_blocks = ptr.size.div_ceil(512) as i64;
                }
                s
            }
        };
        s.st_uid = self.config.uid;
        s.st_gid = self.config.gid;
        Ok(s)
    }

    #[cfg(any(test, target_os = "linux"))]
    pub fn access(&mut self, path: &Path, mode: i32) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.access(path, mode);
        }
        self.stat(path)?;
        if mode & libc::W_OK != 0 {
            match self.view(path)? {
                View::Current(p) if p.as_os_str().is_empty() => (),
                _ => {
                    self.writable(path)?;
                }
            }
        }
        Ok(())
    }

    pub fn list(&mut self, path: &Path) -> io::Result<Vec<OsString>> {
        if let Some(router) = &self.branches {
            return router.list(path);
        }
        match self.view(path)? {
            View::Root => Ok(vec![
                self.config.current.clone().into(),
                self.config.history.clone().into(),
            ]),
            View::History(p) => self.history.list(&self.repo, p),
            View::Current(p) => {
                let full = self.local(p)?;
                if !full.symlink_metadata()?.is_dir() {
                    return Err(errno(libc::ENOTDIR));
                }
                let overlay = self.config.current == "/" && p.as_os_str().is_empty();
                let mut names = Vec::new();
                for item in full.read_dir()? {
                    let name = item?.file_name();
                    if name.eq_ignore_ascii_case(".git")
                        || name.eq_ignore_ascii_case(".keep")
                        || (overlay && name == OsStr::new(&self.config.history))
                    {
                        continue;
                    }
                    names.push(name);
                }
                if overlay {
                    names.push(self.config.history.clone().into());
                }
                names.sort();
                Ok(names)
            }
        }
    }

    pub fn readlink(&mut self, path: &Path) -> io::Result<PathBuf> {
        if let Some(router) = &self.branches {
            return router.readlink(path);
        }
        match self.view(path)? {
            View::Root => Err(errno(libc::EINVAL)),
            View::History(p) => {
                Ok(OsString::from_vec(self.history.blob(&self.repo, p, true)?.to_vec()).into())
            }
            View::Current(p) => fs::read_link(self.local(p)?),
        }
    }

    pub fn open(&mut self, path: &Path, flags: i32, create: Option<u32>) -> io::Result<u64> {
        self.open_checked(path, flags, create, None)
    }

    // FSKit lookup and open are separate callbacks. Validate inside the
    // owning checkout's lock, including when a request retries after LFS I/O.
    fn check_inode(&mut self, path: &Path, inode: Option<u64>) -> io::Result<()> {
        if let Some(expected) = inode
            && expected != 0
            && self.stat(path)?.st_ino != expected
        {
            return Err(errno(libc::ESTALE));
        }
        Ok(())
    }

    pub fn open_checked(
        &mut self,
        path: &Path,
        flags: i32,
        create: Option<u32>,
        inode: Option<u64>,
    ) -> io::Result<u64> {
        if let Some(router) = &self.branches {
            return router.open(path, flags, create, inode);
        }
        self.check_inode(path, inode)?;
        let handle = self.open_handle(path, flags, create)?;
        Ok(self.insert_handle(handle))
    }

    fn insert_handle(&mut self, handle: Handle) -> u64 {
        let id = self.next;
        self.next += 1;
        self.handles.insert(id, handle);
        id
    }

    #[cfg(target_os = "linux")]
    pub fn opendir(&mut self) -> u64 {
        if let Some(router) = &mut self.branches {
            return router.opendir();
        }
        self.insert_handle(Handle::Directory(None))
    }

    // With nonzero cookies we own pagination. Pin the names, never their
    // attributes: a checkout may change a file between two directory pages.
    #[cfg(target_os = "linux")]
    pub fn directory_page(
        &mut self,
        id: u64,
        path: &Path,
        start: usize,
        plus: bool,
    ) -> io::Result<Option<(Names, bool)>> {
        if let Some(router) = &mut self.branches {
            return router.directory_page(id, path, start, plus);
        }
        if start == 0 {
            let View::Current(relative) = self.view(path)? else {
                return Ok(None);
            };
            let ttl = self.config.attribute_timeout();
            let now = Instant::now();
            let refresh = plus && self.listed.get(path).is_none_or(|t| t.elapsed() >= ttl);
            let names = match self.directories.get(relative, ttl) {
                Some(names) => names,
                None => {
                    let names = self.list(path)?;
                    self.directories.insert(relative, names, now)
                }
            };
            let Some(Handle::Directory(slot)) = self.handles.get_mut(&id) else {
                return Err(errno(libc::EBADF));
            };
            *slot = Some(DirectoryScan {
                names,
                refresh: refresh.then_some(now),
            });
        }
        let Some(Handle::Directory(Some(scan))) = self.handles.get(&id) else {
            return Ok(None);
        };
        // A partial scan must not suppress metadata on the next full scan.
        // Include "." and ".." in the offset. Never slide the deadline.
        if plus
            && start == scan.names.len() + 2
            && let Some(started) = scan.refresh
        {
            self.listed.shift_remove(path);
            if self.listed.len() >= 256 {
                self.listed.shift_remove_index(0);
            }
            self.listed.insert(path.to_owned(), started);
        }
        Ok(Some((scan.names.clone(), scan.refresh.is_some())))
    }

    fn open_handle(&mut self, path: &Path, flags: i32, create: Option<u32>) -> io::Result<Handle> {
        let access = flags & libc::O_ACCMODE;
        let writable = access != libc::O_RDONLY
            || create.is_some()
            || flags & (libc::O_TRUNC | libc::O_CREAT | libc::O_APPEND) != 0;
        let handle = if !writable && let View::History(p) = self.view(path)? {
            let data = self.history.blob(&self.repo, p, false)?;
            if self.config.lfs.enabled
                && let Some(ptr) = Pointer::parse(&data)
            {
                Handle::Object(
                    self.lfs
                        .open(&ptr, &self.repo, self.config.lfs.auto_fetch)?,
                    None,
                )
            } else {
                Handle::Snapshot(data)
            }
        } else {
            let (relative, full) = if writable {
                self.writable(path)?
            } else {
                let View::Current(p) = self.view(path)? else {
                    return Err(errno(libc::EISDIR));
                };
                (p, self.local(p)?)
            };
            let mut expanded = false;
            if writable
                && create.is_none()
                && flags & libc::O_TRUNC == 0
                && self.config.lfs.enabled
                && let Some(ptr) = Pointer::from_path(&full)?
            {
                self.lfs
                    .expand(&ptr, &self.repo, &full, self.config.lfs.auto_fetch)?;
                Self::index_change(&mut self.index, &self.config, relative);
                expanded = true;
            }
            let mut opts = OpenOptions::new();
            opts.read(access != libc::O_WRONLY)
                .write(writable)
                .custom_flags(
                    libc::O_NOFOLLOW | (flags & (libc::O_SYNC | libc::O_NONBLOCK | libc::O_APPEND)),
                )
                .truncate(flags & libc::O_TRUNC != 0);
            if let Some(mode) = create {
                opts.create_new(true).mode(mode & 0o777);
            }
            let file = opts.open(&full)?;
            if create.is_some() {
                Self::index_change(&mut self.index, &self.config, relative);
            }
            let metadata = file.metadata()?;
            if !metadata.is_file() {
                return Err(errno(libc::EISDIR));
            }
            let dirty = if create.is_some() {
                Some(format!("Created /{}", relative.display()))
            } else if flags & libc::O_TRUNC != 0 || expanded {
                self.track_change(&metadata);
                Some(format!("Update /{}", relative.display()))
            } else {
                None
            };
            if !writable
                && self.config.lfs.enabled
                && let Some(ptr) = Pointer::read(&file, metadata.len())?
            {
                Handle::Object(
                    self.lfs
                        .open(&ptr, &self.repo, self.config.lfs.auto_fetch)?,
                    Some(relative.into()),
                )
            } else {
                Handle::Working {
                    file,
                    path: relative.into(),
                    writable,
                    append: flags & libc::O_APPEND != 0,
                    dirty,
                }
            }
        };
        Ok(handle)
    }

    // Zero-message opens have no corresponding RELEASE. Keep at most one
    // multi-request reader to avoid expanding a whole snapshot per chunk.
    // Checkout discards it under the same lock before changing the tree.
    #[cfg(target_os = "linux")]
    pub fn read_path(&mut self, path: &Path, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        if let Some(router) = &self.branches {
            return router.read_path(path, buf, offset);
        }
        let probe = self.probes.as_mut().and_then(|p| p.take(path));
        // A newer probe supersedes even a saved multi-request reader.
        // On expiry or inode mismatch, always fall back to a fresh open.
        let reader = self.reader.take().filter(|_| probe.is_none());
        if let Some(probe) = probe
            && let View::Current(relative) = self.view(path)?
            && let Some(n) = probe.read(
                &self.local(relative)?,
                self.config.attribute_timeout(),
                buf,
                offset,
            )?
        {
            return Ok(n);
        }
        let handle = match reader {
            Some((p, handle)) if p == path => handle,
            _ => self.open_handle(path, libc::O_RDONLY, None)?,
        };
        let size = Self::read_handle(&handle, buf, offset)?;
        if size == buf.len() {
            self.reader = Some((path.to_owned(), handle));
        }
        Ok(size)
    }

    pub fn read(&self, id: u64, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        if let Some(router) = &self.branches {
            return router.read(id, buf, offset);
        }
        let handle = self.handles.get(&id).ok_or_else(|| errno(libc::EBADF))?;
        Self::read_handle(handle, buf, offset)
    }

    fn read_handle(handle: &Handle, buf: &mut [u8], offset: u64) -> io::Result<usize> {
        match handle {
            Handle::Working { file, .. } | Handle::Object(file, _) => file.read_at(buf, offset),
            Handle::Stale => Err(errno(libc::ESTALE)),
            #[cfg(target_os = "linux")]
            Handle::Directory(_) => Err(errno(libc::EISDIR)),
            Handle::Snapshot(data) => {
                let tail = data.get(offset as usize..).unwrap_or_default();
                let len = buf.len().min(tail.len());
                buf[..len].copy_from_slice(&tail[..len]);
                Ok(len)
            }
        }
    }

    fn check_size(config: &Config, len: u64) -> io::Result<()> {
        if config.max_size > 0 && len > config.max_size || len > i64::MAX as u64 {
            return Err(errno(libc::EFBIG));
        }
        Ok(())
    }

    pub fn write(&mut self, id: u64, data: &[u8], offset: u64) -> io::Result<usize> {
        if let Some(router) = &self.branches {
            return router.write(id, data, offset);
        }
        match self
            .handles
            .get_mut(&id)
            .ok_or_else(|| errno(libc::EBADF))?
        {
            Handle::Working {
                file,
                path,
                writable: true,
                append,
                dirty,
            } => {
                let metadata = file.metadata()?;
                let offset = if *append { metadata.len() } else { offset };
                Self::check_size(
                    &self.config,
                    offset
                        .checked_add(data.len() as u64)
                        .ok_or_else(|| errno(libc::EFBIG))?,
                )?;
                if self.config.max_offset > 0 && offset > self.config.max_offset {
                    return Err(errno(libc::EFBIG));
                }
                // pwrite does not honor O_APPEND on every supported OS.
                let n = if *append {
                    file.write(data)?
                } else {
                    file.write_at(data, offset)?
                };
                *dirty = Some(format!("Update /{}", path.display()));
                self.track_change(&metadata);
                Ok(n)
            }
            Handle::Working { .. } => Err(errno(libc::EBADF)),
            Handle::Snapshot(_) | Handle::Object(..) => Err(errno(libc::EROFS)),
            #[cfg(target_os = "linux")]
            Handle::Directory(_) => Err(errno(libc::EISDIR)),
            Handle::Stale => Err(errno(libc::ESTALE)),
        }
    }

    pub fn flush(&mut self, id: u64, sync: bool, datasync: bool) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.flush(id, sync, datasync);
        }
        let handle = self.handles.get(&id).ok_or_else(|| errno(libc::EBADF))?;
        if let Handle::Working {
            file,
            path,
            writable: true,
            ..
        } = handle
        {
            if datasync {
                file.sync_data()?;
            } else {
                file.sync_all()?;
            }
            if sync {
                let p = path.clone();
                self.record(Some(&p), None, format!("Fsync /{}", p.display()));
            }
        }
        Ok(())
    }

    pub fn release(&mut self, id: u64) -> io::Result<()> {
        if let Some(router) = &mut self.branches {
            return router.release(id);
        }
        let handle = self.handles.remove(&id).ok_or_else(|| errno(libc::EBADF))?;
        if handle.current_reader() {
            self.last_reader_close = Some(Instant::now());
        }
        if let Handle::Working {
            path,
            dirty: Some(msg),
            ..
        } = handle
        {
            self.record(Some(&path), None, msg);
        }
        Ok(())
    }

    pub fn close_all(&mut self) {
        for id in self.handles.keys().copied().collect::<Vec<_>>() {
            let _ = self.release(id);
        }
    }

    #[cfg(any(test, target_os = "linux"))]
    pub fn truncate(&mut self, path: &Path, size: u64, handle: Option<u64>) -> io::Result<()> {
        self.truncate_checked(path, size, handle, None)
    }

    pub fn truncate_checked(
        &mut self,
        path: &Path,
        size: u64,
        handle: Option<u64>,
        inode: Option<u64>,
    ) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.truncate(path, size, handle, inode);
        }
        if handle.is_none() {
            self.check_inode(path, inode)?;
        }
        let (p, full) = self.writable(path)?;
        Self::check_size(&self.config, size)?;
        if let Some(id) = handle {
            match self.handles.get_mut(&id) {
                Some(Handle::Working {
                    file,
                    writable: true,
                    dirty,
                    ..
                }) => {
                    let metadata = file.metadata()?;
                    file.set_len(size)?;
                    *dirty = Some(format!("Update /{}", p.display()));
                    self.track_change(&metadata);
                }
                _ => return Err(errno(libc::EBADF)),
            }
        } else {
            if size > 0
                && self.config.lfs.enabled
                && let Some(ptr) = Pointer::from_path(&full)?
            {
                self.lfs
                    .expand(&ptr, &self.repo, &full, self.config.lfs.auto_fetch)?;
                Self::index_change(&mut self.index, &self.config, p);
            }
            let file = OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(full)?;
            let metadata = file.metadata()?;
            file.set_len(size)?;
            self.track_change(&metadata);
            self.record(Some(p), None, format!("Update /{}", p.display()));
        }
        Ok(())
    }

    pub fn mkdir(&mut self, path: &Path, mode: u32) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.mkdir(path, mode);
        }
        let (p, full) = self.writable(path)?;
        fs::DirBuilder::new().mode(mode & 0o777).create(&full)?;
        Self::index_change(&mut self.index, &self.config, p);
        // Directory-only ignore rules can first match once the directory exists.
        if let Err(e) = self.writable(path) {
            let _ = fs::remove_dir(&full);
            return Err(e);
        }
        if let Err(e) = File::create_new(full.join(".keep")) {
            let _ = fs::remove_dir(&full);
            return Err(e);
        }
        self.record(
            Some(&p.join(".keep")),
            None,
            format!("Create the /{} directory", p.display()),
        );
        Ok(())
    }

    pub fn rmdir(&mut self, path: &Path) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.rmdir(path);
        }
        let (p, full) = self.writable(path)?;
        if !full.symlink_metadata()?.is_dir() {
            return Err(errno(libc::ENOTDIR));
        }
        let mut keep = false;
        for entry in full.read_dir()? {
            let entry = entry?;
            if entry.file_name() != ".keep"
                || !entry.file_type()?.is_file()
                || entry.metadata()?.len() != 0
            {
                return Err(errno(libc::ENOTEMPTY));
            }
            keep = true;
        }
        if keep {
            fs::remove_file(full.join(".keep"))?;
        }
        if let Err(e) = fs::remove_dir(&full) {
            if keep {
                let _ = File::create_new(full.join(".keep"));
            }
            return Err(e);
        }
        Self::index_change(&mut self.index, &self.config, p);
        self.record(
            None,
            Some(p),
            format!("Delete the /{} directory", p.display()),
        );
        Ok(())
    }

    pub fn unlink(&mut self, path: &Path) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.unlink(path);
        }
        let (p, full) = self.writable(path)?;
        fs::remove_file(full)?;
        Self::index_change(&mut self.index, &self.config, p);
        self.record(None, Some(p), format!("Deleted /{}", p.display()));
        Ok(())
    }

    pub fn rename(&mut self, old: &Path, new: &Path) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.rename(old, new);
        }
        let (p, src) = self.writable(old)?;
        let (q, dst) = self.writable(new)?;
        // Moving an ancestor would relocate the gitlink without also updating
        // the protected .gitmodules mapping. Sibling paths remain writable.
        if self
            .submodules
            .iter()
            .any(|s| s.starts_with(p) || s.starts_with(q))
        {
            return Err(errno(libc::EACCES));
        }
        fs::rename(src, dst)?;
        Self::index_change(&mut self.index, &self.config, q);
        Self::index_change(&mut self.index, &self.config, p);
        for handle in self.handles.values_mut() {
            if let Handle::Working { path, .. } = handle
                && let Ok(rest) = path.strip_prefix(p)
            {
                *path = if rest.as_os_str().is_empty() {
                    q.into()
                } else {
                    q.join(rest)
                };
            }
        }
        self.record(
            Some(q),
            Some(p),
            format!("Rename /{} to /{}", p.display(), q.display()),
        );
        Ok(())
    }

    pub fn symlink(&mut self, target: &Path, path: &Path) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.symlink(target, path);
        }
        let (p, full) = self.writable(path)?;
        std::os::unix::fs::symlink(target, full)?;
        Self::index_change(&mut self.index, &self.config, p);
        self.record(
            Some(p),
            None,
            format!(
                "Create symlink to {} for /{}",
                target.display(),
                p.display()
            ),
        );
        Ok(())
    }

    pub fn link(&mut self, old: &Path, new: &Path) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.link(old, new);
        }
        let (p, src) = self.writable(old)?;
        let (q, dst) = self.writable(new)?;
        fs::hard_link(src, dst)?;
        Self::index_change(&mut self.index, &self.config, q);
        self.record(
            Some(q),
            None,
            format!("Create link to /{} for /{}", p.display(), q.display()),
        );
        Ok(())
    }

    pub fn chmod(&mut self, path: &Path, mode: u32) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.chmod(path, mode);
        }
        let (p, full) = self.writable(path)?;
        let mode = mode & 0o7777;
        let metadata = full.symlink_metadata()?;
        // A snapshot copy can finish with fchmod(0444), or 0400 under
        // umask 077. Keep the owner able to read files for staging, and
        // never grant shared write access or special permission bits.
        if metadata.is_file() {
            if mode & 0o400 == 0 || mode & !0o755 != 0 {
                return Err(errno(libc::EINVAL));
            }
        } else if !matches!(mode, 0o644 | 0o755) {
            return Err(errno(libc::EINVAL));
        }
        if metadata.is_symlink() {
            return Err(errno(libc::ELOOP));
        }
        fs::set_permissions(full, fs::Permissions::from_mode(mode))?;
        self.track_change(&metadata);
        self.record(
            Some(p),
            None,
            format!("Chmod to {mode:04o} on /{}", p.display()),
        );
        Ok(())
    }

    pub fn chown(&mut self, path: &Path, uid: u32, gid: u32) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.chown(path, uid, gid);
        }
        let (_, full) = self.writable(path)?;
        std::os::unix::fs::lchown(
            &full,
            (uid != u32::MAX).then_some(uid),
            (gid != u32::MAX).then_some(gid),
        )?;
        if let Some(index) = &mut self.index {
            match full.symlink_metadata() {
                Ok(metadata) => index.modified(&metadata),
                Err(_) => self.index = None,
            }
        }
        Ok(())
    }

    pub fn utimens(&self, path: &Path, times: [libc::timespec; 2]) -> io::Result<()> {
        if let Some(router) = &self.branches {
            return router.utimens(path, times);
        }
        let (_, full) = self.writable(path)?;
        utimensat(
            nix::fcntl::AT_FDCWD,
            &full,
            &TimeSpec::from(times[0]),
            &TimeSpec::from(times[1]),
            UtimensatFlags::NoFollowSymlink,
        )?;
        Ok(())
    }
}

impl Handle {
    fn current_reader(&self) -> bool {
        matches!(
            self,
            Self::Working {
                writable: false,
                ..
            } | Self::Object(_, Some(_))
        )
    }
}

#[test]
fn search_keeps_warm_index_across_checkouts_without_a_notifier() {
    let mut f = crate::tests::fixture("ro,search_index=.");
    let fs = &mut f.fs;
    let dir = Path::new("/current");
    let remote = Repository::open(&fs.config.remote).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), br#"["file"]"#);
    let tip = repository::fetch(&fs.repo, &fs.config).unwrap();
    fs.integrate(tip).unwrap();
    assert!(!fs.index.as_ref().unwrap().pending());
    crate::tests::upstream(&remote, &[("file", None), ("new", Some(b"original"))]);
    let tip = repository::fetch(&fs.repo, &fs.config).unwrap();
    fs.integrate(tip).unwrap();
    assert!(fs.index.as_ref().unwrap().pending());
    assert_eq!(fs.search(dir, 0, "original").unwrap(), br#"["new"]"#);
}
