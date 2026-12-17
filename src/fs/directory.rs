//! Sorted working-tree names for read-only Linux mounts. Store the bytes
//! libfuse needs, without caching file types or other mutable attributes.
use std::{
    collections::HashSet,
    ffi::{CString, OsString},
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) type Names = Arc<[CString]>;

pub(super) struct DirectoryScan {
    pub names: Names,
    pub refresh: Option<Instant>,
}

struct Listing {
    names: Names,
    started: Instant,
    bytes: usize,
}

const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_DIRS: usize = 256;

#[derive(Default)]
pub(super) struct DirectoryCache {
    entries: indexmap::IndexMap<PathBuf, Listing>,
    bytes: usize,
}

impl DirectoryCache {
    pub fn get(&self, path: &Path, ttl: Duration) -> Option<Names> {
        let listing = self.entries.get(path)?;
        (listing.started.elapsed() < ttl).then(|| listing.names.clone())
    }

    pub fn insert(&mut self, path: &Path, items: Vec<OsString>, started: Instant) -> Names {
        let mut bytes = path.as_os_str().len() + items.len() * size_of::<CString>();
        let names: Names = items
            .into_iter()
            .map(|name| {
                bytes += name.len() + 1;
                CString::new(name.into_vec()).expect("directory name without NUL")
            })
            .collect();

        if let Some(old) = self.entries.shift_remove(path) {
            self.bytes -= old.bytes;
        }
        // Large enumerations live only on the open handle. The budget counts
        // paths, C string headers and name bytes, excluding allocator overhead.
        if bytes <= MAX_BYTES {
            while self.bytes + bytes > MAX_BYTES || self.entries.len() >= MAX_DIRS {
                let (_, old) = self.entries.shift_remove_index(0).unwrap();
                self.bytes -= old.bytes;
            }
            self.entries.insert(
                path.to_owned(),
                Listing {
                    names: names.clone(),
                    started,
                    bytes,
                },
            );
            self.bytes += bytes;
        }
        names
    }

    pub fn invalidate(&mut self, changed: &HashSet<PathBuf>) {
        if changed.is_empty() {
            return;
        }
        self.entries.retain(|path, listing| {
            if changed.contains(path) {
                self.bytes -= listing.bytes;
                false
            } else {
                true
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_and_eviction_do_not_affect_active_scans() {
        let mut cache = DirectoryCache::default();
        let now = Instant::now();
        let ttl = Duration::from_secs(30);
        let path = Path::new("notes");
        let held = cache.insert(path, vec!["first".into()], now);
        assert!(Arc::ptr_eq(&held, &cache.get(path, ttl).unwrap()));
        assert!(cache.get(path, Duration::ZERO).is_none());
        cache.invalidate(&[PathBuf::from("other")].into());
        assert!(cache.get(path, ttl).is_some());
        cache.invalidate(&[path.to_owned()].into());
        assert!(cache.get(path, ttl).is_none());
        assert_eq!(cache.bytes, 0);
        assert_eq!(&*held[0], c"first");

        for i in 0..=MAX_DIRS {
            cache.insert(Path::new(&i.to_string()), vec![], now);
        }
        assert_eq!(cache.entries.len(), MAX_DIRS);
        assert!(cache.get(Path::new("0"), ttl).is_none());
        let large = vec![OsString::from("x".repeat(240)); 9000];
        cache.insert(path, large.clone(), now);
        cache.insert(Path::new("large"), large.clone(), now);
        assert!(cache.get(path, ttl).is_none());
        let names = cache.insert(path, [large.clone(), large].concat(), now);
        assert_eq!(names.len(), 18000);
        assert!(cache.get(path, ttl).is_none());
        assert!(cache.bytes <= MAX_BYTES);
    }
}
