use std::{
    collections::HashSet,
    ffi::OsStr,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use git2::{
    Cred, CredentialType, Error, FetchOptions, IndexAddOption, MergeOptions, Oid, PushOptions,
    RemoteCallbacks, Repository, Signature,
    build::{CheckoutBuilder, RepoBuilder},
};

use crate::{
    config::{Config, Credentials},
    diagnostic::Issue,
    startup,
};

impl Credentials {
    fn callbacks(&self) -> RemoteCallbacks<'_> {
        let mut cb = RemoteCallbacks::new();
        let mut attempts = 0;
        cb.credentials(move |url, user, types| {
            attempts += 1;
            if attempts > 4 {
                return Err(Error::from_str("authentication failed"));
            }
            let ssh = if self.ssh_user.is_empty() {
                user.unwrap_or("git")
            } else {
                &self.ssh_user
            };
            if types.contains(CredentialType::SSH_KEY) {
                if let Some(key) = &self.ssh_key {
                    return Cred::ssh_key(ssh, None, key, None);
                }
                return Cred::ssh_key_from_agent(ssh);
            }
            if types.contains(CredentialType::USER_PASS_PLAINTEXT) {
                if !self.password.is_empty() {
                    let name = if self.username.is_empty() {
                        user.unwrap_or("")
                    } else {
                        &self.username
                    };
                    return Cred::userpass_plaintext(name, &self.password);
                }
                return Cred::credential_helper(&git2::Config::open_default()?, url, user);
            }
            if types.contains(CredentialType::USERNAME) {
                return Cred::username(ssh);
            }
            Cred::default()
        });
        cb
    }
}

// A concurrently spawned child can briefly inherit a copy of either lock
// descriptor. Explicitly unlock when the reservation or checkout ends so
// a clean remount need not wait for the child's exec or exit.
struct Reservation(std::fs::File);

impl Drop for Reservation {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// A checkout survives abnormal termination. Removing it is an explicit last step,
/// only after the worker reports that all local work is on the remote.
pub struct Checkout {
    pub path: PathBuf,
    temporary: bool,
    _lock: Option<Reservation>,
}

impl Checkout {
    pub(crate) fn clean_and_synced(repo: &Repository) -> Result<bool> {
        let mut status = git2::StatusOptions::new();
        status.include_ignored(true).include_untracked(true);
        let head = repo.head()?;
        let branch = head.shorthand().context("missing local branch")?;
        let remote = repo.refname_to_id(&format!("refs/remotes/origin/{branch}"))?;
        Ok(head.is_branch()
            && head.target() == Some(remote)
            && repo.statuses(Some(&mut status))?.is_empty())
    }

    // The marker is created only for dedicated checkouts made by this binary.
    // Never adopt an arbitrary repository, or merge into a recovery copy.
    fn reopen(path: PathBuf, cfg: &Config) -> Result<(Self, Repository)> {
        let lock = std::fs::File::open(path.join(".git/gitfs.lock"))
            .context("repo_path must be empty or a clean gitfs checkout")?;
        lock.try_lock().context("repo_path already in use")?;
        let lock = Reservation(lock);
        startup::phase(startup::UPDATE);
        let repo = Repository::open(&path)?;
        ensure!(
            repo.workdir().context("bare checkout")?.canonicalize()? == path,
            "repo_path belongs to another branch or remote"
        );
        let depth = match repo.config()?.get_i32("gitfs.depth") {
            Err(e) if e.code() == git2::ErrorCode::NotFound => 0,
            value => value?,
        };
        ensure!(
            depth == cfg.depth,
            "repo_path was created with depth={depth}, use a separate checkout for a different depth"
        );
        Self::resume(&repo, cfg)?;
        // Branches from an earlier selection may still hold local work.
        ensure!(
            crate::branches::synced(&repo)?,
            "repo_path contains unsynchronized work on another branch, recover it before remounting"
        );
        Ok((
            Self {
                path,
                temporary: false,
                _lock: Some(lock),
            },
            repo,
        ))
    }

    // Only a clean, published checkout may follow its upstream at mount.
    pub(crate) fn resume(repo: &Repository, cfg: &Config) -> Result<()> {
        ensure!(
            repo.find_remote("origin")?.url() == Some(&cfg.remote)
                && repo.head()?.shorthand() == Some(&cfg.branch),
            "repo_path belongs to another branch or remote"
        );
        ensure!(
            Self::clean_and_synced(repo)?,
            "repo_path contains unsynchronized work, recover it before remounting"
        );
        let tracking = repo.refname_to_id(&format!("refs/remotes/origin/{}", cfg.branch))?;
        let upstream = crate::failover::fetch(repo, cfg)?.tip();
        ensure!(
            upstream == tracking || repo.graph_descendant_of(upstream, tracking)?,
            "upstream history was rewritten, use a fresh checkout"
        );
        prepare_integration(repo, cfg, upstream, None)?.install(repo, cfg)?;
        Ok(())
    }

    pub fn clone(cfg: &Config) -> Result<(Self, Repository)> {
        // Lock the directory itself before checking for an existing checkout.
        // libgit2 needs an empty destination, so a lock file cannot live in it yet.
        let _reservation;
        let path = if let Some(path) = &cfg.repo {
            ensure!(!path.starts_with(&cfg.mount), "checkout inside mount point");
            std::fs::create_dir_all(path)?;
            let path = path.canonicalize()?;
            ensure!(
                !cfg.mount.starts_with(&path) && !path.starts_with(&cfg.mount),
                "checkout and mount point must not overlap"
            );
            let directory = std::fs::File::open(&path)?;
            directory.try_lock().context("repo_path already in use")?;
            _reservation = Reservation(directory);
            if path.read_dir()?.next().is_some() {
                return Self::reopen(path.clone(), cfg)
                    .with_context(|| format!("cannot reuse checkout at {}", path.display()));
            }
            path
        } else {
            let base = Path::new("/var/lib/gitfs");
            let mut builder = tempfile::Builder::new();
            builder.prefix("gitfs-");
            let tmp = if base.is_dir() {
                builder.tempdir_in(base).or_else(|_| builder.tempdir())?
            } else {
                builder.tempdir()?
            };
            let canonical = tmp.path().canonicalize()?;
            ensure!(
                !canonical.starts_with(&cfg.mount),
                "temporary checkout inside mount point"
            );
            let _ = tmp.keep();
            canonical
        };
        let mut checkout = Self {
            path,
            temporary: cfg.repo.is_none(),
            _lock: None,
        };
        log::info!(
            "Cloning branch {} into {}",
            cfg.branch,
            checkout.path.display()
        );
        let repo = match clone_branch(cfg, &checkout.path) {
            Ok(repo) => repo,
            Err(e) => {
                if checkout.temporary {
                    let _ = std::fs::remove_dir_all(&checkout.path);
                }
                return Err(e);
            }
        };
        if cfg.depth > 0 {
            repo.config()?.set_i32("gitfs.depth", cfg.depth)?;
        }
        ensure!(repo.head()?.is_branch(), "expected a checked-out branch");
        if !checkout.temporary {
            let lock = std::fs::File::create_new(repo.path().join("gitfs.lock"))?;
            lock.try_lock()?;
            checkout._lock = Some(Reservation(lock));
        }
        Ok((checkout, repo))
    }

    pub fn clean(self) -> Result<()> {
        if self.temporary {
            let repo = Repository::open(&self.path)?;
            ensure!(
                Self::clean_and_synced(&repo)? && crate::branches::synced(&repo)?,
                "checkout retained at {} because there are unsynchronized changes",
                self.path.display()
            );
            drop(repo);
            std::fs::remove_dir_all(self.path)?;
        }
        Ok(())
    }
}

fn clone_branch(cfg: &Config, path: &Path) -> Result<Repository> {
    if crate::shallow::needs_git(cfg) {
        return crate::shallow::clone(cfg, path);
    }
    startup::phase(startup::FETCH);
    let mut callbacks = cfg.credentials.callbacks();
    callbacks.transfer_progress(|stats| {
        startup::transfer(&stats);
        true
    });
    let mut opts = FetchOptions::new();
    opts.remote_callbacks(callbacks);
    let mut checkout = CheckoutBuilder::new();
    checkout.progress(|_, done, total| startup::checkout(done, total));
    RepoBuilder::new()
        .branch(&cfg.branch)
        .fetch_options(opts)
        .with_checkout(checkout)
        .clone(&cfg.remote, path)
        .map_err(|e| Issue::git("clone", &e))
        .with_context(|| format!("could not clone branch {}", cfg.branch))
}

// Keep the URL and credential selection together across libgit2, Git and LFS.
// An alternate endpoint is scoped to one transfer and never edits origin.
pub struct Endpoint<'a> {
    pub alternate: Option<&'a str>,
    pub credentials: std::borrow::Cow<'a, Credentials>,
}

impl<'a> Endpoint<'a> {
    pub fn new(cfg: &'a Config, alternate: Option<&'a str>) -> Self {
        let credentials = match alternate {
            Some(_) => std::borrow::Cow::Owned(Credentials::default()),
            None => std::borrow::Cow::Borrowed(&cfg.credentials),
        };
        Self {
            alternate,
            credentials,
        }
    }

    fn remote<'r>(&self, repo: &'r Repository) -> Result<git2::Remote<'r>> {
        match self.alternate {
            Some(url) => repo
                .remote_anonymous(url)
                .map_err(|_| Issue::Failure("remote", "invalid fallback URL").into()),
            None => Ok(repo.find_remote("origin")?),
        }
    }

    pub fn fetch(&self, repo: &Repository, cfg: &Config, reference: &str) -> Result<Oid> {
        let spec = format!("+refs/heads/{}:{reference}", cfg.branch);
        if !crate::shallow::fetch(repo, cfg, self, &spec)? {
            let mut opts = FetchOptions::new();
            opts.remote_callbacks(self.credentials.callbacks());
            self.remote(repo)?
                .fetch(&[&spec], Some(&mut opts), None)
                .map_err(|e| Issue::git("fetch", &e))?;
        }
        Ok(repo.refname_to_id(reference)?)
    }

    pub fn push(&self, repo: &Repository, cfg: &Config) -> Result<()> {
        crate::lfs::push(repo, cfg, self)?;
        // git2 passes only the callback's numeric error code back to libgit2.
        // Keep a rejection separate from any later error on the connection.
        let mut rejected = false;
        let mut cb = self.credentials.callbacks();
        cb.push_update_reference(|_, reason| {
            if reason.is_some() {
                rejected = true;
                return Err(Error::from_str("remote rejected update"));
            }
            Ok(())
        });
        let mut opts = PushOptions::new();
        opts.remote_callbacks(cb);
        let name = format!("refs/heads/{}", cfg.branch);
        let result = self
            .remote(repo)?
            .push(&[&format!("{name}:{name}")], Some(&mut opts));
        drop(opts);
        Issue::push_result(result, rejected)?;
        log::info!("Pushed {}", cfg.branch);
        Ok(())
    }
}

pub fn fetch(repo: &Repository, cfg: &Config) -> Result<Oid> {
    let reference = format!("refs/remotes/origin/{}", cfg.branch);
    Endpoint::new(cfg, None).fetch(repo, cfg, &reference)
}

pub fn push(repo: &Repository, cfg: &Config) -> Result<()> {
    Endpoint::new(cfg, None).push(repo, cfg)
}

#[derive(Default)]
pub struct Batch {
    paths: HashSet<PathBuf>,
    links: HashSet<(u64, u64)>,
    added: usize,
    removed: usize,
    first: Option<String>,
}

impl Batch {
    pub fn track_links(&mut self, metadata: &std::fs::Metadata) {
        if metadata.is_file() && metadata.nlink() > 1 {
            self.links.insert((metadata.dev(), metadata.ino()));
        }
    }

    pub fn change(&mut self, add: Option<&Path>, remove: Option<&Path>, message: String) {
        self.first = self.is_empty().then_some(message);
        if let Some(path) = add {
            self.added += 1;
            self.paths.insert(path.into());
        }
        if let Some(path) = remove {
            self.removed += 1;
            self.paths.insert(path.into());
        }
    }

    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.paths.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    fn message(&self) -> String {
        if let Some(msg) = &self.first {
            return msg.clone();
        }
        let mut msg = format!("Update {} items.", self.paths.len());
        if self.added > 0 {
            msg += &format!(" Added {} items.", self.added);
        }
        if self.removed > 0 {
            msg += &format!(" Removed {} items.", self.removed);
        }
        msg
    }

    pub fn commit(
        &mut self,
        repo: &Repository,
        cfg: &Config,
        lfs: &mut crate::lfs::Cache,
        mut replaced: impl FnMut(&Path),
    ) -> Result<()> {
        if self.is_empty() {
            return Ok(());
        }
        let mut index = repo.index()?;
        index.read(true)?;
        let head = repo.head()?.peel_to_commit()?;
        let root = repo.workdir().context("missing checkout")?;
        let touched = |path: &Path| path.ancestors().any(|parent| self.paths.contains(parent));
        let tracked = |path: &Path| {
            touched(path)
                || (!self.links.is_empty()
                    && root
                        .join(path)
                        .symlink_metadata()
                        .is_ok_and(|m| self.links.contains(&(m.dev(), m.ino()))))
        };
        // Refuse to publish or discard changes staged by another process.
        let staged = repo.diff_tree_to_index(Some(&head.tree()?), Some(&index), None)?;
        ensure!(
            staged
                .deltas()
                .all(|d| d.new_file().path().is_some_and(tracked)),
            "checkout has unrelated staged changes"
        );
        // Discover the exact set before libgit2 can store any payload blobs.
        // Include files below renamed directories and surviving hard links.
        if cfg.lfs.enabled {
            let mut candidates = Vec::new();
            index.add_all(
                ["*"],
                IndexAddOption::FORCE,
                Some(&mut |path, _| {
                    if tracked(path) {
                        candidates.push(path.to_owned());
                    }
                    1 // enumerate only
                }),
            )?;
            for path in candidates {
                if crate::lfs::clean(repo, &index, &path, cfg.lfs.threshold, lfs)? {
                    replaced(&path);
                }
            }
        }
        // Include tracked aliases of changed inodes, even after an unlink.
        index.update_all(["*"], Some(&mut |path, _| i32::from(!tracked(path))))?;
        // Check ignores when accepting mutations. A subsequent .gitignore edit
        // in this batch must not silently discard already accepted writes or
        // the .keep files of renamed directories. Don't sweep unrelated files
        // from an explicit checkout into the commit.
        index.add_all(
            ["*"],
            IndexAddOption::FORCE,
            Some(&mut |path, _| i32::from(!touched(path))),
        )?;
        let tree = repo.find_tree(index.write_tree()?)?;
        index.write()?;
        if tree.id() != head.tree_id() {
            let sig = Signature::now(&cfg.name, &cfg.email)?;
            let msg = self.message();
            let id = repo.commit(Some("HEAD"), &sig, &sig, &msg, &tree, &[&head])?;
            log::info!("Committed {id} {msg}");
        }
        *self = Self::default();
        Ok(())
    }
}

// FileFavor overrides merge drivers. Only take its output for ordinary text
// with a common ancestor, never for opaque blobs or structural conflicts.
fn text_conflict(repo: &Repository, conflict: &git2::IndexConflict) -> Result<bool> {
    let (Some(base), Some(ours), Some(theirs)) =
        (&conflict.ancestor, &conflict.our, &conflict.their)
    else {
        return Ok(false);
    };
    for entry in [base, ours, theirs] {
        if entry.path != ours.path || !matches!(entry.mode, 0o100644 | 0o100755) {
            return Ok(false);
        }
        let blob = repo.find_blob(entry.id)?;
        if blob.is_binary() || crate::lfs::Pointer::parse(blob.content()).is_some() {
            return Ok(false);
        }
    }
    let path = Path::new(OsStr::from_bytes(&ours.path));
    let driver = repo.get_attr_bytes(path, "merge", git2::AttrCheckFlags::FILE_THEN_INDEX)?;
    Ok(matches!(
        git2::AttrValue::from_bytes(driver),
        git2::AttrValue::Unspecified | git2::AttrValue::True | git2::AttrValue::String("text")
    ))
}

// FileFavor also affects recursive merges of multiple bases. Use the original
// virtual ancestor for each conflicting text file so neither side looks
// unchanged merely because it won the conflict while constructing that base.
fn virtual_base<'a>(
    repo: &'a Repository,
    ours: &git2::Tree<'_>,
    index: &git2::Index,
) -> Result<git2::Tree<'a>> {
    let mut ancestor = git2::Index::new()?;
    ancestor.read_tree(ours)?;
    for entry in index.conflicts()? {
        let conflict = entry?;
        if text_conflict(repo, &conflict)?
            && let Some(mut base) = conflict.ancestor
        {
            base.flags &= !0x3000;
            ancestor.add(&base)?;
        }
    }
    Ok(repo.find_tree(ancestor.write_tree_to(repo)?)?)
}

fn merge_tree(
    repo: &Repository,
    local: &git2::Commit<'_>,
    remote: &git2::Commit<'_>,
) -> Result<(Oid, usize)> {
    let bases = repo
        .merge_bases(local.id(), remote.id())
        .context(Issue::Failure(
            "integration",
            "no common ancestor, check for rewritten history or use a deeper clone",
        ))?;
    let mut options = MergeOptions::new();
    options.find_renames(false);
    let mut index = repo.merge_commits(local, remote, Some(&options))?;
    let conflicts = index.conflicts()?.collect::<Result<Vec<_>, _>>()?;
    let count = conflicts.len();
    if count > 0 {
        log::warn!(
            "Resolving {} conflicts in favor of local edits (local {}, upstream {})",
            count,
            local.id(),
            remote.id()
        );
    }
    // Keep the normal index for clean paths and conflict detection. Lazily
    // compute one second index for the entire merge, like git merge -X ours.
    let mut favored = None;
    for mut c in conflicts {
        let mut combined = false;
        if text_conflict(repo, &c)? {
            if favored.is_none() {
                options.file_favor(git2::FileFavor::Ours);
                favored = Some(if bases.len() == 1 {
                    repo.merge_commits(local, remote, Some(&options))?
                } else {
                    let ours = local.tree()?;
                    let tree = virtual_base(repo, &ours, &index)?;
                    repo.merge_trees(&tree, &ours, &remote.tree()?, Some(&options))?
                });
            }
            if let (Some(index), Some(ours)) = (&favored, &mut c.our)
                && let Some(merged) = index.get_path(Path::new(OsStr::from_bytes(&ours.path)), 0)
            {
                combined = merged.id != ours.id;
                ours.id = merged.id;
                ours.file_size = merged.file_size;
            }
        }
        let entry = c
            .our
            .as_ref()
            .or(c.their.as_ref())
            .or(c.ancestor.as_ref())
            .context("empty merge conflict")?;
        log::debug!(
            "Conflict at {:?}, {}",
            OsStr::from_bytes(&entry.path),
            if combined {
                "keeping independent edits from both sides"
            } else if c.our.is_some() {
                "keeping local file"
            } else {
                "omitting incoming file"
            }
        );
        for (stage, entry) in [(1, &c.ancestor), (2, &c.our), (3, &c.their)] {
            if let Some(entry) = entry {
                index.remove(Path::new(OsStr::from_bytes(&entry.path)), stage)?;
            }
        }
        if let Some(mut ours) = c.our {
            // In a file/directory collision libgit2 can leave incoming children
            // at stage zero. Otherwise write_tree silently prefers that tree.
            index.remove_dir(Path::new(OsStr::from_bytes(&ours.path)), 0)?;
            ours.flags &= !0x3000; // clear the two index stage bits
            index.add(&ours)?;
        }
    }
    ensure!(!index.has_conflicts(), "unresolved merge conflicts");
    Ok((index.write_tree_to(repo)?, count))
}

pub struct Integration {
    previous: Oid,
    #[cfg(target_os = "macos")]
    pub retiring: HashSet<PathBuf>,
    pub push: bool,
    pub head: Oid,
    pub conflicts: usize,
}

impl Integration {
    /// Only publish the prepared result if we're still on its starting tip.
    pub fn install(&self, repo: &Repository, cfg: &Config) -> Result<()> {
        if self.previous == self.head {
            return Ok(());
        }
        let mut head = repo.head()?;
        ensure!(
            head.shorthand() == Some(&cfg.branch) && head.target() == Some(self.previous),
            "checkout changed during sync"
        );
        let next = repo.find_commit(self.head)?;
        repo.checkout_tree(next.as_object(), Some(CheckoutBuilder::new().safe()))?;
        head.set_target(self.head, "gitfs sync")?;
        log::info!("Updated checkout to {}", self.head);
        Ok(())
    }
}

/// Resolve the exact target and its diff without changing HEAD or working files.
pub fn prepare_integration(
    repo: &Repository,
    cfg: &Config,
    upstream: Oid,
    changed: Option<&mut HashSet<PathBuf>>,
) -> Result<Integration> {
    let head = repo.head()?;
    ensure!(
        head.shorthand() == Some(&cfg.branch),
        "checkout changed branches"
    );
    let local = head.peel_to_commit()?;
    let (ahead, behind) = if local.id() == upstream {
        (0, 0)
    } else {
        repo.graph_ahead_behind(local.id(), upstream)?
    };
    log::debug!(
        "Syncing {} with {upstream}: {ahead} ahead, {behind} behind",
        local.id()
    );
    if behind == 0 {
        return Ok(Integration {
            previous: local.id(),
            #[cfg(target_os = "macos")]
            retiring: HashSet::new(),
            push: ahead > 0,
            head: local.id(),
            conflicts: 0,
        });
    }
    let remote = repo.find_commit(upstream)?;
    let (target, conflicts) = if ahead == 0 {
        (upstream, 0)
    } else {
        let (tree, count) = merge_tree(repo, &local, &remote)?;
        let tree = repo.find_tree(tree)?;
        let sig = Signature::now(&cfg.name, &cfg.email)?;
        let msg = format!("Merge origin/{} into {}", cfg.branch, cfg.branch);
        (
            repo.commit(None, &sig, &sig, &msg, &tree, &[&local, &remote])?,
            count,
        )
    };
    #[cfg(target_os = "macos")]
    let mut retiring = HashSet::new();
    // Compare the actual checkout target (including our merge resolution)
    // before touching disk. Even a failed checkout can modify some paths.
    if let Some(paths) = changed {
        let next = repo.find_commit(target)?;
        let diff = repo.diff_tree_to_tree(Some(&local.tree()?), Some(&next.tree()?), None)?;
        for delta in diff.deltas() {
            // Only old entries can have a stale file ID. New names and
            // parent directories still need notification after checkout.
            #[cfg(target_os = "macos")]
            if delta.old_file().exists()
                && let Some(path) = delta.old_file().path()
            {
                retiring.insert(path.to_owned());
            }
            for path in [delta.old_file().path(), delta.new_file().path()]
                .into_iter()
                .flatten()
            {
                for parent in path.ancestors() {
                    if !paths.insert(parent.to_owned()) {
                        break;
                    }
                }
            }
        }
    }
    Ok(Integration {
        previous: local.id(),
        #[cfg(target_os = "macos")]
        retiring,
        push: ahead > 0,
        head: target,
        conflicts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn criss_cross_merges_keep_the_local_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init_bare(dir.path()).unwrap();
        let commit = |text: &[u8], time, parents: &[&git2::Commit<'_>]| {
            let mut builder = repo.treebuilder(None).unwrap();
            builder
                .insert("note", repo.blob(text).unwrap(), 0o100644)
                .unwrap();
            let tree = repo.find_tree(builder.write().unwrap()).unwrap();
            let sig =
                Signature::new("Writer", "a@example.test", &git2::Time::new(time, 0)).unwrap();
            let id = repo
                .commit(None, &sig, &sig, "edit", &tree, parents)
                .unwrap();
            repo.find_commit(id).unwrap()
        };
        let root = commit(b"owner pending\n\n## Tests\ntodo\n", 1, &[]);
        let a = commit(b"owner A\n\n## Tests\ntodo\n", 2, &[&root]);
        let b = commit(b"owner B\n\n## Tests\ntodo\n", 3, &[&root]);
        // Both agents merged independently and resolved the same line differently.
        let ab = commit(b"owner A\n\n## Tests\ntodo\n", 4, &[&a, &b]);
        let ba = commit(b"owner B\n\n## Tests\ndone\n", 5, &[&b, &a]);
        let combined = commit(b"owner A\n\n## Tests\ndone\n", 6, &[&ab, &ba]);
        for (local, remote, want) in [(&ab, &ba, &combined), (&ba, &ab, &ba)] {
            let (tree, conflicts) = merge_tree(&repo, local, remote).unwrap();
            assert_eq!(conflicts, 1);
            assert_eq!(tree, want.tree_id());
        }
    }

    #[test]
    fn clone_reservation_unlocks_with_an_inherited_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let file = std::fs::File::open(dir.path()).unwrap();
        file.try_lock().unwrap();
        let _inherited = file.try_clone().unwrap();
        let next = std::fs::File::open(dir.path()).unwrap();
        let reservation = Reservation(file);
        assert!(next.try_lock().is_err());
        drop(reservation);
        next.try_lock().unwrap();
    }

    #[test]
    fn clean_checkout_can_be_reopened_while_a_child_holds_a_duplicate() {
        let f = crate::tests::fixture("");
        let mut cfg = (*f.fs.config).clone();
        cfg.repo = Some(f.fs.root.with_file_name("remount"));
        // Exercise both initial clone and reuse of the existing checkout.
        for _ in 0..2 {
            let (checkout, repo) = Checkout::clone(&cfg).unwrap();
            let _inherited = checkout._lock.as_ref().unwrap().0.try_clone().unwrap();
            assert!(Checkout::clone(&cfg).is_err());
            drop(repo);
            checkout.clean().unwrap();
            let (reopened, _) = Checkout::clone(&cfg).unwrap();
            reopened.clean().unwrap();
        }
    }

    #[test]
    fn temporary_cleanup_checks_for_uncommitted_and_unpushed_data() {
        let f = crate::tests::fixture("");
        let mut cfg = (*f.fs.config).clone();
        for case in ["clean", "ignored", "unpushed"] {
            cfg.repo = Some(f.fs.root.parent().unwrap().join(case));
            let (mut checkout, repo) = Checkout::clone(&cfg).unwrap();
            checkout.temporary = true;
            let path = checkout.path.clone();
            if case == "ignored" {
                std::fs::write(path.join("important.tmp"), b"saved").unwrap();
            } else if case == "unpushed" {
                let mut batch = Batch::default();
                std::fs::write(path.join("file"), b"local").unwrap();
                batch.change(Some(Path::new("file")), None, "local".into());
                batch
                    .commit(&repo, &cfg, &mut Default::default(), |_| {})
                    .unwrap();
            }
            drop(repo);
            assert_eq!(checkout.clean().is_ok(), case == "clean");
            assert_eq!(path.exists(), case != "clean");
        }
    }
}
