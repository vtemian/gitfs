//! One bounded, in-memory index per opted-in read-only Linux mount.
//! Querying a directory xattr works through a bind mount, with no socket,
//! generated files in the tree or query-dependent page cache entries.
use crate::{fs::errno, lfs::Pointer};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::CString,
    io::{self, Read},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::Path,
};

pub const PREFIX: &str = "user.gitfs.search.";
const MAX_QUERY: usize = 255 - PREFIX.len();
const MAX_RESULT: usize = 65536;
const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const BUCKETS: usize = 4096;

pub fn client(dir: &Path, query: &str) -> Result<()> {
    ensure!(
        (1..=MAX_QUERY).contains(&query.len()),
        "search requires 1 to {MAX_QUERY} UTF-8 bytes"
    );
    let path = CString::new(dir.as_os_str().as_bytes())?;
    let attr = CString::new(format!("{PREFIX}{query}"))?;
    let mut buf = vec![0u8; MAX_RESULT];
    // One syscall, so the result cannot change between sizing and reading.
    let len = unsafe {
        libc::getxattr(
            path.as_ptr(),
            attr.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if len < 0 {
        let err = io::Error::last_os_error();
        let hint = match err.raw_os_error() {
            Some(libc::ENODATA | libc::ENOTSUP) => {
                "check that search_index names this directory on a read-only GitFS mount"
            }
            Some(libc::E2BIG) => "too many matches, narrow your search",
            Some(libc::EFBIG) => "directory exceeds the index limits (4096 entries or 8 MiB)",
            Some(libc::EACCES) => "search requires the mounted file owner and a readable directory",
            _ => "reading the search index",
        };
        return Err(err).with_context(|| format!("{}: {hint}", dir.display()));
    }
    let names: Vec<String> =
        serde_json::from_slice(&buf[..len as usize]).context("invalid search response")?;
    println!("{}", serde_json::to_string(&names)?);
    Ok(())
}

// For each group of 64 files, one mask per hashed three-byte sequence.
// Hash collisions only add candidates. Always verify the exact substring.
#[derive(Default)]
pub struct Index {
    files: Vec<(String, String)>,
    masks: Vec<Box<[u64]>>,
}

fn grams(text: &str) -> impl Iterator<Item = usize> + '_ {
    text.as_bytes().windows(3).map(|w| {
        let key = u32::from_be_bytes([0, w[0], w[1], w[2]]);
        (key.wrapping_mul(0x9e3779b1) >> (32 - BUCKETS.ilog2())) as usize
    })
}

impl Index {
    pub fn build(dir: &Path, lfs: bool, history_overlay: Option<&str>) -> io::Result<Self> {
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() {
            return Err(errno(libc::ENOTDIR));
        }
        if meta.permissions().mode() & 0o500 != 0o500 {
            return Err(errno(libc::EACCES));
        }
        let mut index = Self::default();
        let mut remaining = MAX_BYTES;
        for (i, entry) in dir.read_dir()?.enumerate() {
            if i >= MAX_ENTRIES {
                return Err(errno(libc::EFBIG));
            }
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.eq_ignore_ascii_case(".git")
                || name.eq_ignore_ascii_case(".keep")
                || history_overlay == Some(&name)
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            let file = crate::lfs::open_regular(&entry.path())?;
            let meta = file.metadata()?;
            if meta.permissions().mode() & 0o400 == 0 {
                continue;
            }
            if meta.len() > remaining as u64 {
                return Err(errno(libc::EFBIG));
            }
            let mut data = Vec::with_capacity(meta.len() as usize);
            file.take(remaining as u64 + 1).read_to_end(&mut data)?;
            remaining = remaining
                .checked_sub(data.len())
                .ok_or_else(|| errno(libc::EFBIG))?;
            if data.contains(&0) || (lfs && Pointer::parse(&data).is_some()) {
                continue;
            }
            if let Ok(text) = String::from_utf8(data) {
                index.files.push((name, text));
            }
        }
        index.files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        for group in index.files.chunks(64) {
            let mut masks = vec![0; BUCKETS];
            for (id, (_, text)) in group.iter().enumerate() {
                for gram in grams(text) {
                    masks[gram] |= 1 << id;
                }
            }
            index.masks.push(masks.into_boxed_slice());
        }
        Ok(index)
    }

    pub fn query(&self, query: &str) -> io::Result<Vec<u8>> {
        let mut hits = vec![];
        for (group, masks) in self.files.chunks(64).zip(&self.masks) {
            // Short queries have no trigrams, so check every file.
            let mut candidates = u64::MAX >> (64 - group.len());
            for gram in grams(query) {
                candidates &= masks[gram];
                if candidates == 0 {
                    break;
                }
            }
            while candidates != 0 {
                let (name, text) = &group[candidates.trailing_zeros() as usize];
                candidates &= candidates - 1;
                if text.contains(query) {
                    hits.push(name);
                }
            }
        }
        let json = serde_json::to_vec(&hits)?;
        if json.len() > MAX_RESULT {
            return Err(errno(libc::E2BIG));
        }
        Ok(json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn exact_matches_across_blocks_and_short_queries() {
        let tmp = tempfile::tempdir().unwrap();
        let mut files = vec![];
        for id in 0..130 {
            let name = format!("{id:03}.md");
            let body = format!("áβ {id} {}", if id % 2 == 0 { "abc bcd" } else { "abcd" });
            fs::write(tmp.path().join(&name), &body).unwrap();
            files.push((name, body));
        }
        let index = Index::build(tmp.path(), true, None).unwrap();
        for query in [
            "a", "bc", "abcd", "β", "áβ", "ABCD", "64", "missing", "0 abc", "129",
        ] {
            let wanted: Vec<_> = files
                .iter()
                .filter(|(_, body)| body.contains(query))
                .map(|(name, _)| name)
                .collect();
            assert_eq!(
                index.query(query).unwrap(),
                serde_json::to_vec(&wanted).unwrap()
            );
        }
    }

    #[test]
    fn visibility_and_limits() {
        let mut f = crate::tests::fixture("ro,search_index=.");
        let fs = &mut f.fs;
        let root = Path::new("/current");
        let uid = fs.config.uid;
        fs::write(fs.root.join(".keep"), "original").unwrap();
        fs::write(fs.root.join("binary"), b"original\0").unwrap();
        fs::write(
            fs.root.join("pointer"),
            format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 10000\n",
                "a".repeat(64)
            ),
        )
        .unwrap();
        symlink("file", fs.root.join("link")).unwrap();
        assert_eq!(
            fs.search(root, uid.wrapping_add(1).max(1), "orig")
                .unwrap_err()
                .raw_os_error(),
            Some(libc::EACCES)
        );
        assert!(fs.search(Path::new("/history"), uid, "orig").is_err());
        assert!(fs.search(root, uid, "").is_err());
        assert_eq!(fs.search(root, uid, "original").unwrap(), br#"["file"]"#);
        assert_eq!(fs.search(root, uid, "sha256").unwrap(), b"[]");

        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::File::create(dir.join("big"))
            .unwrap()
            .set_len(MAX_BYTES as u64 + 1)
            .unwrap();
        assert_eq!(
            Index::build(dir, true, None).err().unwrap().raw_os_error(),
            Some(libc::EFBIG)
        );
        fs::remove_file(dir.join("big")).unwrap();
        for id in 0..330 {
            fs::write(dir.join(format!("{id:03}{}", "x".repeat(200))), b"match").unwrap();
        }
        let index = Index::build(dir, true, None).unwrap();
        assert_eq!(
            index.query("match").unwrap_err().raw_os_error(),
            Some(libc::E2BIG)
        );
        assert_eq!(index.query("absent").unwrap(), b"[]");
    }
}
