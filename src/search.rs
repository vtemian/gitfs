//! One bounded, in-memory index per opted-in read-only Linux mount.
//! Querying a directory xattr works through a bind mount, with no socket,
//! generated files in the tree or query-dependent page cache entries.
use crate::{fs::errno, lfs::Pointer};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeSet, HashSet, VecDeque},
    ffi::CString,
    fs::OpenOptions,
    io::{self, BufRead, Read, Write},
    os::unix::fs::OpenOptionsExt,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::{Path, PathBuf},
};

use libc::{ERANGE, fgetxattr};
#[path = "search/reader.rs"]
mod reader;
use reader::Reader;

pub const PREFIX: &str = "user.gitfs.search.";
const MAX_QUERY: usize = 255 - PREFIX.len();
const MAX_RESULT: usize = 65536;
// At most 256 KiB of answer bytes plus four short query keys per index.
const MAX_ANSWERS: usize = 4;
const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const BUCKETS: usize = 4096;

fn attribute(query: &str) -> Result<CString> {
    ensure!(
        (1..=MAX_QUERY).contains(&query.len()),
        "search requires 1 to {MAX_QUERY} UTF-8 bytes"
    );
    Ok(CString::new(format!("{PREFIX}{query}"))?)
}

fn failure(dir: &Path, err: io::Error) -> anyhow::Error {
    let hint = match err.raw_os_error() {
        Some(libc::ENODATA | libc::ENOTSUP) => {
            "check that search_index names this directory on a read-only GitFS mount"
        }
        Some(libc::E2BIG) => "too many matches, narrow your search",
        Some(libc::EFBIG) => "directory exceeds the index limits (4096 entries or 8 MiB)",
        Some(libc::EACCES) => "search requires the mounted file owner and a readable directory",
        _ => "reading the search index",
    };
    anyhow::Error::new(err).context(format!("{}: {hint}", dir.display()))
}

fn output(out: &mut impl Write, bytes: &[u8]) -> Result<()> {
    // Treat other filesystems' xattr contents as untrusted.
    // A compact array of unescaped names can be validated by borrowing
    // the strings and then forwarded verbatim. Normalize other responses
    // so even pretty-printed JSON cannot inject extra output lines.
    if bytes.iter().any(|b| *b == b'\\' || b.is_ascii_whitespace()) {
        let names: Vec<String> =
            serde_json::from_slice(bytes).context("invalid search response")?;
        writeln!(out, "{}", serde_json::to_string(&names)?)?;
    } else {
        serde_json::from_slice::<Vec<&str>>(bytes).context("invalid search response")?;
        out.write_all(bytes)?;
        out.write_all(b"\n")?;
    }
    out.flush()?;
    Ok(())
}

pub fn client(dir: &Path, query: Option<&str>) -> Result<()> {
    let mut out = io::stdout().lock();
    if let Some(q) = query {
        let attr = attribute(q)?;
        let path = CString::new(dir.as_os_str().as_bytes())?;
        let mut buf = vec![0u8; MAX_RESULT];
        let len = unsafe {
            libc::getxattr(
                path.as_ptr(),
                attr.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if len < 0 {
            return Err(failure(dir, io::Error::last_os_error()));
        }
        return output(&mut out, &buf[..len as usize]);
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(dir)
        .with_context(|| format!("opening search directory {}", dir.display()))?;
    let mut reader = Reader::new(file);
    let mut input = io::stdin().lock();
    let mut line = String::new();
    loop {
        line.clear();
        // Limit even an unterminated input line. Allow a trailing CRLF.
        if input
            .by_ref()
            .take((MAX_QUERY + 2) as u64)
            .read_line(&mut line)?
            == 0
        {
            break;
        }
        let q = line
            .strip_suffix('\n')
            .map_or(line.as_str(), |q| q.strip_suffix('\r').unwrap_or(q));
        let attr = attribute(q)?;
        let bytes = reader.read(&attr).map_err(|e| failure(dir, e))?;
        output(&mut out, bytes)?;
    }
    Ok(())
}

// For each group of 64 files, one mask per hashed three-byte sequence.
// Hash collisions only add candidates. Always verify the exact substring.
#[derive(Default)]
pub struct Index {
    files: Vec<Document>,
    masks: Vec<Box<[u64]>>,
    dirty: BTreeSet<usize>,
    remaining: usize,
    answers: VecDeque<(String, Vec<u8>)>,
}

struct Document {
    name: String,
    text: String,
    // Membership changes rebuild the index. Only names requiring JSON
    // escaping need a separately encoded copy across content refreshes.
    escaped: Option<Box<str>>,
}

impl Document {
    fn new(name: String, text: String) -> io::Result<Self> {
        let escaped = if name.bytes().any(|b| matches!(b, 0..=31 | b'"' | b'\\')) {
            Some(serde_json::to_string(&name)?.into_boxed_str())
        } else {
            None
        };
        Ok(Self {
            name,
            text,
            escaped,
        })
    }

    fn append(&self, out: &mut Vec<u8>) {
        if let Some(encoded) = &self.escaped {
            out.extend_from_slice(encoded.as_bytes());
        } else {
            out.push(b'"');
            out.extend_from_slice(self.name.as_bytes());
            out.push(b'"');
        }
    }
}

fn grams(text: &str) -> impl DoubleEndedIterator<Item = usize> + '_ {
    text.as_bytes().windows(3).map(|w| {
        let key = u32::from_be_bytes([0, w[0], w[1], w[2]]);
        (key.wrapping_mul(0x9e3779b1) >> (32 - BUCKETS.ilog2())) as usize
    })
}

fn read_text(path: &Path, lfs: bool, remaining: &mut usize) -> io::Result<Option<String>> {
    let file = crate::lfs::open_regular(path)?;
    let meta = file.metadata()?;
    if meta.permissions().mode() & 0o400 == 0 {
        return Ok(None);
    }
    if meta.len() > *remaining as u64 {
        return Err(errno(libc::EFBIG));
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(*remaining as u64 + 1).read_to_end(&mut data)?;
    *remaining = remaining
        .checked_sub(data.len())
        .ok_or_else(|| errno(libc::EFBIG))?;
    if data.contains(&0) || (lfs && Pointer::parse(&data).is_some()) {
        return Ok(None);
    }
    Ok(String::from_utf8(data).ok())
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
            if let Some(text) = read_text(&entry.path(), lfs, &mut remaining)? {
                index.files.push(Document::new(name, text)?);
            }
        }
        index.remaining = remaining;
        index.files.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        for group in index.files.chunks(64) {
            let mut masks = vec![0; BUCKETS];
            for (id, doc) in group.iter().enumerate() {
                for gram in grams(&doc.text) {
                    masks[gram] |= 1 << id;
                }
            }
            index.masks.push(masks.into_boxed_slice());
        }
        Ok(index)
    }

    // Git's diff includes both sides of renames and all ancestors. An
    // unknown direct child could change membership, so rebuild in that case.
    // Repeated checkouts can accumulate pending edits before the next query.
    pub fn invalidate(&mut self, dir: &Path, changes: &HashSet<PathBuf>) -> bool {
        if !changes.contains(dir) {
            return true;
        }
        // Invalidate both hits and misses before refreshing any file. The
        // caller drops the whole index for membership changes or failures.
        self.answers.clear();
        let mut found = false;
        for path in changes.iter().filter(|p| p.parent() == Some(dir)) {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                return false;
            };
            let Ok(id) = self
                .files
                .binary_search_by(|doc| doc.name.as_str().cmp(name))
            else {
                return false;
            };
            self.dirty.insert(id);
            found = true;
        }
        found
    }

    pub fn pending(&self) -> bool {
        !self.dirty.is_empty()
    }

    // The caller discards the whole index on any failure, including when a
    // former text file disappears or turns into a link, binary or pointer.
    pub fn refresh(&mut self, dir: &Path, lfs: bool) -> bool {
        if !dir
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o500 == 0o500)
        {
            return false;
        }
        for id in std::mem::take(&mut self.dirty) {
            let Document {
                name, text: old, ..
            } = &mut self.files[id];
            self.remaining += old.len();
            let Ok(Some(new)) = read_text(&dir.join(name), lfs, &mut self.remaining) else {
                return false;
            };
            let masks = &mut self.masks[id / 64];
            let bit = 1u64 << (id % 64);
            for gram in grams(old) {
                masks[gram] &= !bit;
            }
            for gram in grams(&new) {
                masks[gram] |= bit;
            }
            *old = new;
        }
        true
    }

    pub fn query(&mut self, query: &str) -> io::Result<&[u8]> {
        if self.pending() {
            return Err(errno(libc::EAGAIN));
        }
        if let Some(i) = self.answers.iter().position(|(key, _)| key == query) {
            return Ok(&self.answers[i].1);
        }
        // Evict before building so a miss can reuse both allocations.
        // Never install a truncated or failed reply.
        let (mut key, mut json) = if self.answers.len() == MAX_ANSWERS {
            self.answers.pop_front().unwrap()
        } else {
            (String::new(), Vec::with_capacity(256))
        };
        key.clear();
        key.push_str(query);
        json.clear();
        json.push(b'[');
        for (group, masks) in self.files.chunks(64).zip(&self.masks) {
            // Short queries have no trigrams, so check every file.
            let mut candidates = u64::MAX >> (64 - group.len());
            // Identifiers often share a long prefix. Test the final
            // trigram first, then verify every surviving match as usual.
            for gram in grams(query).rev() {
                candidates &= masks[gram];
                if candidates == 0 {
                    break;
                }
            }
            while candidates != 0 {
                let doc = &group[candidates.trailing_zeros() as usize];
                candidates &= candidates - 1;
                if doc.text.contains(query) {
                    if json.len() > 1 {
                        json.push(b',');
                    }
                    doc.append(&mut json);
                    // Reserve one byte for the closing bracket.
                    if json.len() >= MAX_RESULT {
                        return Err(errno(libc::E2BIG));
                    }
                }
            }
        }
        json.push(b']');
        if json.capacity() > MAX_RESULT {
            json.shrink_to_fit();
        }
        self.answers.push_back((key, json));
        Ok(&self.answers.back().unwrap().1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn client_validates_before_forwarding_a_single_line() {
        let mut out = Vec::new();
        for bad in [
            &b"[null]"[..],
            b"[1]",
            b"{}",
            br#"["\z"]"#,
            b"[\"\xff\"]",
            b"[]\n[]",
            b"[\"a\"]trailing",
        ] {
            assert!(output(&mut out, bad).is_err());
            assert!(out.is_empty());
        }
        output(&mut out, br#"["case-0017.md"]"#).unwrap();
        output(&mut out, b"[\n \"a\\nb\", \"two words\"\n]").unwrap();
        assert_eq!(out, b"[\"case-0017.md\"]\n[\"a\\nb\",\"two words\"]\n");
    }

    #[test]
    fn answer_cache_bounds_and_refresh_include_misses() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("note");
        fs::write(&path, "red").unwrap();
        let mut index = Index::build(tmp.path(), false, None).unwrap();
        for n in 0..15 {
            assert_eq!(index.query(&n.to_string()).unwrap(), b"[]");
        }
        assert_eq!(index.query("blue").unwrap(), b"[]");
        assert_eq!(index.query("red").unwrap(), br#"["note"]"#);
        assert_eq!(index.answers.len(), MAX_ANSWERS);
        fs::write(&path, "blue").unwrap();
        let changes = HashSet::from([PathBuf::new(), PathBuf::from("note")]);
        assert!(index.invalidate(Path::new(""), &changes));
        assert!(index.answers.is_empty());
        assert_eq!(
            index.query("red").unwrap_err().raw_os_error(),
            Some(libc::EAGAIN)
        );
        assert!(index.refresh(tmp.path(), false));
        assert_eq!(index.query("red").unwrap(), b"[]");
        assert_eq!(index.query("blue").unwrap(), br#"["note"]"#);
    }

    #[test]
    fn escaped_filenames_keep_raw_order_across_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let names = [
            "\u{1}ctrl",
            "\t",
            "\n",
            "\"first",
            "A",
            "\\",
            "a",
            "Ω",
            "🙂",
        ];
        for name in names {
            fs::write(dir.join(name), "shared").unwrap();
        }
        let mut index = Index::build(dir, false, None).unwrap();
        assert_eq!(
            index.query("shared").unwrap(),
            serde_json::to_vec(&names).unwrap()
        );
        for name in names {
            fs::write(dir.join(name), "edited").unwrap();
            let paths = HashSet::from([PathBuf::new(), PathBuf::from(name)]);
            assert!(index.invalidate(Path::new(""), &paths));
        }
        assert!(index.refresh(dir, false));
        assert_eq!(index.query("shared").unwrap(), b"[]");
        assert_eq!(
            index.query("edited").unwrap(),
            serde_json::to_vec(&names).unwrap()
        );
    }

    #[test]
    fn exact_json_limit_includes_quotes_commas_and_brackets() {
        let tmp = tempfile::tempdir().unwrap();
        // 255 entries cost 256 bytes each including the comma. The last
        // costs 255 bytes. The two brackets replace the missing first comma.
        for n in 0..255 {
            fs::write(
                tmp.path().join(format!("{n:03}{}", "x".repeat(250))),
                "all exact",
            )
            .unwrap();
        }
        fs::write(tmp.path().join("y".repeat(252)), "all exact").unwrap();
        fs::write(tmp.path().join("z"), "all").unwrap();
        let mut index = Index::build(tmp.path(), false, None).unwrap();
        let bytes = index.query("exact").unwrap().to_vec();
        assert_eq!(bytes.len(), MAX_RESULT);
        assert_eq!(
            serde_json::from_slice::<Vec<String>>(&bytes).unwrap().len(),
            256
        );
        assert_eq!(
            index.query("all").unwrap_err().raw_os_error(),
            Some(libc::E2BIG)
        );
        assert_eq!(index.query("exact").unwrap(), bytes);
    }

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
        let mut index = Index::build(tmp.path(), true, None).unwrap();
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
    fn refresh_accumulates_edits_and_rechecks_membership() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for n in 0..130 {
            fs::write(dir.join(format!("{n:03}")), "same text").unwrap();
        }
        let mut index = Index::build(dir, true, None).unwrap();
        let changed = |name: &str| HashSet::from([PathBuf::new(), PathBuf::from(name)]);
        for name in ["001", "064", "129", "064"] {
            fs::write(dir.join(name), "different text").unwrap();
            assert!(index.invalidate(Path::new(""), &changed(name)));
        }
        assert!(index.pending());
        assert!(index.refresh(dir, true));
        assert!(!index.pending());
        for q in ["same", "different", "text", "missing"] {
            assert_eq!(
                index.query(q).unwrap(),
                Index::build(dir, true, None).unwrap().query(q).unwrap()
            );
        }
        assert!(!index.invalidate(Path::new(""), &changed("new")));
        fs::remove_file(dir.join("064")).unwrap();
        symlink("001", dir.join("064")).unwrap();
        assert!(index.invalidate(Path::new(""), &changed("064")));
        assert!(!index.refresh(dir, true));
    }

    #[test]
    fn index_path_matches_only_the_configured_directory() {
        for (opts, path) in [
            ("current_path=/,search_index=.", "/"),
            ("current_path=/,search_index=sub", "/sub"),
            ("current_path=live,search_index=sub", "/live/sub"),
        ] {
            let mut f = crate::tests::fixture(&format!("ro,{opts}"));
            let fs = &mut f.fs;
            fs::create_dir(fs.root.join("sub")).unwrap();
            assert!(fs.search(Path::new(path), 0, "missing").is_ok());
            for wrong in ["/history", "/subdir", "/live", "/live/../sub", "/current"] {
                assert!(fs.search(Path::new(wrong), 0, "missing").is_err());
            }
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
        let mut index = Index::build(dir, true, None).unwrap();
        assert_eq!(
            index.query("match").unwrap_err().raw_os_error(),
            Some(libc::E2BIG)
        );
        assert_eq!(index.query("absent").unwrap(), b"[]");
    }
}
