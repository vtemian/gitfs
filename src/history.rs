use crate::fs::{errno, git_error, virtual_stat};
use chrono::{Local, TimeZone};
use git2::{Oid, Repository};
use indexmap::IndexMap;
use std::{
    collections::{BTreeMap, HashSet},
    ffi::{OsStr, OsString},
    io,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy)]
struct Snapshot {
    time: i64,
    tree: Oid,
}

#[derive(Clone, Copy)]
struct Entry {
    oid: Oid,
    mode: libc::mode_t,
    time: i64,
}

/// Only commits reachable from this mount's branch may be addressed.
/// Cache immutable tree entries by object ID, independent of the current HEAD.
#[derive(Default)]
pub struct History {
    head: Option<Oid>,
    days: BTreeMap<String, BTreeMap<String, Snapshot>>,
    entries: IndexMap<(Oid, PathBuf), (Oid, libc::mode_t)>,
    capacity: usize,
}

impl History {
    pub fn new(repo: &Repository, capacity: usize) -> anyhow::Result<Self> {
        let mut history = Self {
            capacity,
            ..Default::default()
        };
        history.refresh(repo, None)?;
        Ok(history)
    }

    pub fn refresh(
        &mut self,
        repo: &Repository,
        mut changed: Option<&mut HashSet<String>>,
    ) -> anyhow::Result<()> {
        let head = repo.head()?.peel_to_commit()?.id();
        if self.head == Some(head) {
            return Ok(());
        }
        let mut walk = repo.revwalk()?;
        walk.push(head)?;
        if let Some(old) = self.head {
            if repo.graph_descendant_of(head, old)? {
                walk.hide(old)?;
            } else {
                if let Some(days) = &mut changed {
                    days.extend(self.days.keys().cloned());
                }
                self.days.clear();
            }
        }
        for id in walk {
            let commit = repo.find_commit(id?)?;
            let time = commit.time().seconds();
            let Some(dt) = Local.timestamp_opt(time, 0).single() else {
                continue;
            };
            let day = dt.format("%Y-%m-%d").to_string();
            // Day directory timestamps depend on the commits in that day,
            // even if the new tip has an identical tree.
            if let Some(days) = &mut changed {
                days.insert(day.clone());
            }
            let name = format!("{}-{:.10}", dt.format("%H-%M-%S"), commit.id().to_string());
            self.days.entry(day).or_default().insert(
                name,
                Snapshot {
                    time,
                    tree: commit.tree_id(),
                },
            );
        }
        self.head = Some(head);
        Ok(())
    }

    fn day(&self, name: &OsStr) -> io::Result<&BTreeMap<String, Snapshot>> {
        name.to_str()
            .and_then(|n| self.days.get(n))
            .ok_or_else(|| errno(libc::ENOENT))
    }

    fn entry(&mut self, repo: &Repository, path: &Path) -> io::Result<Entry> {
        let mut parts = path.iter();
        let day = self.day(parts.next().ok_or_else(|| errno(libc::EISDIR))?)?;
        let name = parts.next().ok_or_else(|| errno(libc::EISDIR))?;
        let Snapshot { tree, time } = *name
            .to_str()
            .and_then(|n| day.get(n))
            .ok_or_else(|| errno(libc::ENOENT))?;
        let subpath = parts.as_path();
        if subpath.as_os_str().is_empty() {
            return Ok(Entry {
                oid: tree,
                mode: libc::S_IFDIR | 0o555,
                time,
            });
        }
        let key = (tree, subpath.to_owned());
        let (oid, mode) = if let Some(cached) = self.entries.shift_remove(&key) {
            cached
        } else {
            let entry = repo
                .find_tree(tree)
                .and_then(|t| t.get_path(subpath))
                .map_err(git_error)?;
            let mode = match entry.filemode() {
                0o040000 | 0o160000 => libc::S_IFDIR | 0o555,
                0o100755 => libc::S_IFREG | 0o555,
                0o120000 => libc::S_IFLNK | 0o444,
                _ => libc::S_IFREG | 0o444,
            };
            let oid = if entry.filemode() == 0o160000 {
                Oid::zero()
            } else {
                entry.id()
            };
            (oid, mode)
        };
        if self.capacity > 0 {
            self.entries.insert(key, (oid, mode));
            if self.entries.len() > self.capacity {
                self.entries.shift_remove_index(0);
            }
        }
        Ok(Entry { oid, mode, time })
    }

    pub fn stat(
        &mut self,
        repo: &Repository,
        path: &Path,
        mounted: i64,
        lfs: bool,
    ) -> io::Result<libc::stat> {
        let mut it = path.iter();
        let Some(day) = it.next() else {
            return Ok(virtual_stat(libc::S_IFDIR | 0o555, mounted));
        };
        if it.next().is_none() {
            let commits = self.day(day)?;
            let mut stat = virtual_stat(
                libc::S_IFDIR | 0o555,
                commits.values().next_back().unwrap().time,
            );
            stat.st_ctime = commits.values().next().unwrap().time;
            return Ok(stat);
        }
        let e = self.entry(repo, path)?;
        let mut stat = virtual_stat(e.mode, e.time);
        if e.mode & libc::S_IFMT != libc::S_IFDIR {
            stat.st_size = repo
                .odb()
                .and_then(|db| db.read_header(e.oid))
                .map_err(git_error)?
                .0 as i64;
            if lfs
                && e.mode & libc::S_IFMT == libc::S_IFREG
                && crate::lfs::Pointer::candidate(stat.st_size as u64)
                && let Some(ptr) =
                    crate::lfs::Pointer::parse(repo.find_blob(e.oid).map_err(git_error)?.content())
            {
                stat.st_size = ptr.size as i64;
            }
            stat.st_blocks = stat.st_size.div_euclid(512) + i64::from(stat.st_size % 512 != 0);
        }
        Ok(stat)
    }

    pub fn list(&mut self, repo: &Repository, path: &Path) -> io::Result<Vec<OsString>> {
        let mut it = path.iter();
        let Some(day) = it.next() else {
            return Ok(self.days.keys().rev().map(OsString::from).collect());
        };
        if it.next().is_none() {
            return Ok(self.day(day)?.keys().map(OsString::from).collect());
        }
        let e = self.entry(repo, path)?;
        if e.mode & libc::S_IFMT != libc::S_IFDIR {
            return Err(errno(libc::ENOTDIR));
        }
        if e.oid.is_zero() {
            return Ok(vec![]);
        }
        let tree = repo.find_tree(e.oid).map_err(git_error)?;
        Ok(tree
            .iter()
            .map(|item| OsString::from_vec(item.name_bytes().to_vec()))
            .collect())
    }

    pub fn blob(&mut self, repo: &Repository, path: &Path, link: bool) -> io::Result<Arc<[u8]>> {
        let e = self.entry(repo, path)?;
        match e.mode & libc::S_IFMT {
            libc::S_IFDIR => Err(errno(libc::EISDIR)),
            libc::S_IFLNK if !link => Err(errno(libc::ELOOP)),
            libc::S_IFREG if link => Err(errno(libc::EINVAL)),
            _ => Ok(repo.find_blob(e.oid).map_err(git_error)?.content().into()),
        }
    }
}
