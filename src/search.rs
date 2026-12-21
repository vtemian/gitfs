//! One bounded, in-memory index per opted-in mount.
//! Only the query transport depends on the platform.
use crate::{fs::errno, lfs::Pointer};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    ffi::{OsStr, OsString},
    io::{self, BufRead, Read, Write},
    os::unix::fs::{DirEntryExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::PREFIX;
#[cfg(target_os = "linux")]
use linux::Reader;
#[cfg(target_os = "linux")]
pub(crate) use linux::ioctl;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Reader;
#[cfg(target_os = "macos")]
pub(crate) use macos::respond;

const MAX_QUERY: usize = 237;
const MAX_RESULT: usize = 65536;
// At most 256 KiB of answer bytes plus four short query keys per index.
const MAX_ANSWERS: usize = 4;
const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const BUCKETS: usize = 4096;

pub(crate) fn validate_query(query: &str) -> Result<()> {
    ensure!(
        (1..=MAX_QUERY).contains(&query.len()),
        "search requires 1 to {MAX_QUERY} UTF-8 bytes"
    );
    ensure!(!query.contains('\0'), "search query contains NUL");
    Ok(())
}

fn failure(dir: &Path, err: io::Error) -> anyhow::Error {
    let hint = match err.raw_os_error() {
        Some(libc::ENODATA | libc::ENOTSUP | libc::ENOSYS | libc::ENOTTY) => {
            "check that search_index names this directory on a GitFS mount"
        }
        Some(libc::E2BIG) => "too many matches, narrow your search",
        Some(libc::EFBIG) => "directory exceeds the index limits (4096 entries or 8 MiB)",
        Some(libc::EACCES) => "search requires the mounted file owner and a readable directory",
        _ => "reading the search index",
    };
    anyhow::Error::new(err).context(format!("{}: {hint}", dir.display()))
}

fn output(out: &mut impl Write, bytes: &[u8]) -> Result<()> {
    // Validate responses before forwarding them to the caller.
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
    let mut reader = Reader::new(dir, query.is_none())
        .with_context(|| format!("opening search directory {}", dir.display()))?;
    let mut answer = |q: &str| {
        validate_query(q)?;
        let bytes = reader.read(q).map_err(|e| failure(dir, e))?;
        output(&mut out, bytes)
    };
    if let Some(q) = query {
        return answer(q);
    }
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
        answer(q)?;
    }
    Ok(())
}

// For each group of 64 files, one mask per hashed three-byte sequence.
// Hash collisions only add candidates. Always verify the exact substring.
#[derive(Default)]
pub struct Index {
    directory: (u64, u64),
    check_names: bool,
    // Stable slots keep an insertion or deletion from moving other files'
    // trigram bits. Skipped entries still count towards the directory limit.
    slots: HashMap<OsString, Slot>,
    aliases: HashMap<(u64, u64), HashSet<OsString>>,
    files: Vec<Option<Document>>,
    free: Vec<usize>,
    masks: Vec<Box<[u64]>>,
    dirty: BTreeSet<OsString>,
    overlay: Option<String>,
    remaining: usize,
    answers: VecDeque<(String, Vec<u8>)>,
}

struct Slot {
    id: usize,
    inode: (u64, u64),
}

struct Document {
    name: String,
    text: String,
    // Charge binary data and LFS pointers even though they have no hits.
    bytes: usize,
    // Escape only names that need it.
    escaped: Option<Box<str>>,
}

impl Document {
    fn new(name: String, text: String, bytes: usize) -> io::Result<Self> {
        let escaped = if name.bytes().any(|b| matches!(b, 0..=31 | b'"' | b'\\')) {
            Some(serde_json::to_string(&name)?.into_boxed_str())
        } else {
            None
        };
        Ok(Self {
            name,
            text,
            bytes,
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

fn read_document(
    path: &Path,
    name: &str,
    lfs: bool,
    remaining: &mut usize,
) -> io::Result<Document> {
    let file = crate::lfs::open_regular(path)?;
    let meta = file.metadata()?;
    if meta.permissions().mode() & 0o400 == 0 {
        return Err(errno(libc::EACCES));
    }
    if meta.len() > *remaining as u64 {
        return Err(errno(libc::EFBIG));
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    file.take(*remaining as u64 + 1).read_to_end(&mut data)?;
    let bytes = data.len();
    *remaining = remaining
        .checked_sub(bytes)
        .ok_or_else(|| errno(libc::EFBIG))?;
    let text = if data.contains(&0) || (lfs && Pointer::parse(&data).is_some()) {
        String::new()
    } else {
        String::from_utf8(data).unwrap_or_default()
    };
    Document::new(name.to_owned(), text, bytes)
}

impl Index {
    fn directory_id(dir: &Path) -> io::Result<(u64, u64)> {
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() {
            return Err(errno(libc::ENOTDIR));
        }
        if meta.permissions().mode() & 0o500 != 0o500 {
            return Err(errno(libc::EACCES));
        }
        Ok((meta.dev(), meta.ino()))
    }

    pub fn build(dir: &Path, lfs: bool, history_overlay: Option<&str>) -> io::Result<Self> {
        let mut index = Self {
            directory: Self::directory_id(dir)?,
            remaining: MAX_BYTES,
            overlay: history_overlay.map(str::to_owned),
            ..Self::default()
        };
        // Keep the initial slots in output order for large read-only queries.
        let mut names = dir
            .read_dir()?
            .take(MAX_ENTRIES + 1)
            .map(|entry| entry.map(|e| e.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        if names.len() > MAX_ENTRIES {
            return Err(errno(libc::EFBIG));
        }
        names.sort_unstable();
        for name in names {
            index.insert(dir, name, lfs)?;
        }
        Ok(index)
    }

    fn insert(&mut self, dir: &Path, name: OsString, lfs: bool) -> io::Result<()> {
        let path = dir.join(&name);
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if self.slots.len() >= MAX_ENTRIES {
            return Err(errno(libc::EFBIG));
        }
        let id = self.free.pop().unwrap_or_else(|| {
            let id = self.files.len();
            self.files.push(None);
            if id.is_multiple_of(64) {
                self.masks.push(vec![0; BUCKETS].into_boxed_slice());
            }
            id
        });
        if let Some(label) = name.to_str()
            && !label.eq_ignore_ascii_case(".git")
            && !label.eq_ignore_ascii_case(".keep")
            && self.overlay.as_deref() != Some(label)
            && meta.is_file()
            && meta.permissions().mode() & 0o400 != 0
        {
            let doc = read_document(&path, label, lfs, &mut self.remaining)?;
            let masks = &mut self.masks[id / 64];
            for gram in grams(&doc.text) {
                masks[gram] |= 1 << (id % 64);
            }
            self.files[id] = Some(doc);
        }
        let inode = (meta.dev(), meta.ino());
        self.aliases.entry(inode).or_default().insert(name.clone());
        self.slots.insert(name, Slot { id, inode });
        Ok(())
    }

    fn remove(&mut self, name: &OsStr) {
        let Some(Slot { id, inode }) = self.slots.remove(name) else {
            return;
        };
        if let Some(names) = self.aliases.get_mut(&inode) {
            names.remove(name);
            if names.is_empty() {
                self.aliases.remove(&inode);
            }
        }
        self.free.push(id);
        if let Some(doc) = self.files[id].take() {
            self.remaining += doc.bytes;
            let masks = &mut self.masks[id / 64];
            for gram in grams(&doc.text) {
                masks[gram] &= !(1 << (id % 64));
            }
        }
    }

    // Git's diff includes both sides of renames and all ancestors.
    pub fn invalidate(&mut self, dir: &Path, changes: &HashSet<PathBuf>) -> bool {
        if !changes.is_empty() {
            self.namespace_changed();
        }
        if !changes.contains(dir) {
            return true;
        }
        let mut found = false;
        for path in changes.iter().filter(|p| p.parent() == Some(dir)) {
            if let Some(name) = path.file_name() {
                self.mark(name);
                found = true;
            }
        }
        found
    }

    // The writer may be open under another name, outside the indexed
    // directory, or even unlinked. Match the actual file descriptor.
    pub fn modified(&mut self, meta: &std::fs::Metadata) {
        if meta.is_dir() {
            // A chmod or chown may revoke access to the indexed directory
            // or an ancestor. Recheck it before serving even cached results.
            self.check_names = true;
            return;
        }
        if let Some(names) = self.aliases.get(&(meta.dev(), meta.ino())) {
            self.answers.clear();
            for name in names {
                Self::queue(&mut self.dirty, name);
            }
        }
    }

    pub fn mark(&mut self, name: &OsStr) {
        self.answers.clear();
        Self::queue(&mut self.dirty, name);
    }

    fn queue(dirty: &mut BTreeSet<OsString>, name: &OsStr) {
        // One extra name signals a rebuild after excessive churn.
        if dirty.len() <= MAX_ENTRIES && !dirty.contains(name) {
            dirty.insert(name.to_owned());
        }
    }

    pub fn pending(&self) -> bool {
        self.check_names || !self.dirty.is_empty()
    }

    // APFS accepts paths differing in case or Unicode normalization. A
    // successful lookup of the old spelling doesn't mean it still exists.
    // Coalesce namespace edits and compare names and inode numbers only.
    pub fn namespace_changed(&mut self) {
        self.check_names |= cfg!(target_os = "macos");
    }

    fn reconcile_names(&mut self, dir: &Path) -> io::Result<()> {
        let mut present = HashMap::new();
        for entry in dir.read_dir()? {
            if present.len() == MAX_ENTRIES {
                return Err(errno(libc::EFBIG));
            }
            let entry = entry?;
            present.insert(entry.file_name(), entry.ino());
        }
        // Free obsolete spellings before queuing new names so that a full
        // queue cannot suppress a newly discovered file.
        self.dirty.retain(|name| present.contains_key(name));
        let removed: Vec<_> = self
            .slots
            .keys()
            .filter(|name| !present.contains_key(*name))
            .cloned()
            .collect();
        for name in removed {
            self.answers.clear();
            self.remove(&name);
        }
        for (name, inode) in present {
            if self
                .slots
                .get(&name)
                .is_none_or(|slot| slot.inode.1 != inode)
            {
                self.mark(&name);
            }
        }
        self.check_names = false;
        Ok(())
    }

    // Only a replaced directory or an incomplete change set warrants a
    // rebuild. Propagate access, I/O and size errors without a second scan.
    pub fn refresh(&mut self, dir: &Path, lfs: bool) -> io::Result<bool> {
        if Self::directory_id(dir)? != self.directory || self.dirty.len() > MAX_ENTRIES {
            return Ok(false);
        }
        if self.check_names {
            self.reconcile_names(dir)?;
        }
        // Reclaim every changed slot first so a rename never counts twice.
        let dirty = std::mem::take(&mut self.dirty);
        for name in &dirty {
            self.remove(name);
        }
        for name in dirty {
            self.insert(dir, name, lfs)?;
        }
        Ok(true)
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
        let mut hits = Vec::new();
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
                if let Some(doc) = doc
                    && doc.text.contains(query)
                {
                    hits.push(doc);
                }
            }
        }
        hits.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        json.push(b'[');
        for doc in hits {
            if json.len() > 1 {
                json.push(b',');
            }
            doc.append(&mut json);
            if json.len() >= MAX_RESULT {
                return Err(errno(libc::E2BIG));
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
    fn query_limit_counts_utf8_bytes_and_rejects_nul() {
        assert!(validate_query("").is_err());
        assert!(validate_query("a\0b").is_err());
        assert!(validate_query(&"a".repeat(237)).is_ok());
        assert!(validate_query(&"é".repeat(119)).is_err());
    }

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
        assert!(index.refresh(tmp.path(), false).unwrap());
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
            "b",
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
        assert!(index.refresh(dir, false).unwrap());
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
        assert!(index.refresh(dir, true).unwrap());
        assert!(!index.pending());
        for q in ["same", "different", "text", "missing"] {
            assert_eq!(
                index.query(q).unwrap(),
                Index::build(dir, true, None).unwrap().query(q).unwrap()
            );
        }
        let untouched = index.files[index.slots[OsStr::new("002")].id]
            .as_ref()
            .unwrap()
            .text
            .as_ptr();
        fs::write(dir.join("new"), "different text").unwrap();
        assert!(index.invalidate(Path::new(""), &changed("new")));
        fs::remove_file(dir.join("064")).unwrap();
        symlink("001", dir.join("064")).unwrap();
        assert!(index.invalidate(Path::new(""), &changed("064")));
        assert!(index.refresh(dir, true).unwrap());
        assert_eq!(index.query("different").unwrap(), br#"["001","129","new"]"#);
        assert_eq!(
            index.files[index.slots[OsStr::new("002")].id]
                .as_ref()
                .unwrap()
                .text
                .as_ptr(),
            untouched
        );
    }

    #[test]
    fn directory_aliases_do_not_crowd_out_new_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut index = Index::build(dir, false, None).unwrap();
        for n in 0..MAX_ENTRIES {
            index.mark(format!("old-{n}").as_ref());
        }
        fs::write(dir.join("a"), "new").unwrap();
        fs::write(dir.join("b"), "new").unwrap();
        index.check_names = true;
        assert!(index.refresh(dir, false).unwrap());
        assert_eq!(index.query("new").unwrap(), br#"["a","b"]"#);
    }

    #[test]
    fn updates_reuse_slots_and_account_for_excluded_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("z"), b"abc\0").unwrap();
        let mut index = Index::build(dir, true, None).unwrap();
        assert_eq!(index.remaining, MAX_BYTES - 4);
        for i in 0..140 {
            let old = if i % 2 == 0 { "z" } else { "a" };
            let new = if i % 2 == 0 { "a" } else { "z" };
            fs::rename(dir.join(old), dir.join(new)).unwrap();
            fs::write(dir.join(new), "abc").unwrap();
            index.mark(old.as_ref());
            index.mark(new.as_ref());
            assert!(index.refresh(dir, true).unwrap());
            assert_eq!(
                index.query("abc").unwrap(),
                serde_json::to_vec(&[new]).unwrap()
            );
            assert_eq!(index.files.len(), 1);
            assert_eq!(index.remaining, MAX_BYTES - 3);
        }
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
