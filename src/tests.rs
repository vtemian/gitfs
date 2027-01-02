use super::*;
use git2::{Oid, Repository, RepositoryInitOptions, Signature};
use repository::{fetch, push};
use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use worker::{Shared, Worker};

pub(crate) struct Fixture {
    _tmp: tempfile::TempDir,
    pub fs: Filesystem,
    remote: Repository,
    checkout: Checkout,
}

pub(crate) fn upstream(repo: &Repository, changes: &[(&str, Option<&[u8]>)]) -> Oid {
    let parent = repo.head().and_then(|h| h.peel_to_commit()).ok();
    let tree = parent.as_ref().map(|p| p.tree().unwrap());
    let mut builder = repo.treebuilder(tree.as_ref()).unwrap();
    for (name, data) in changes {
        if let Some(data) = data {
            builder
                .insert(*name, repo.blob(data).unwrap(), 0o100644)
                .unwrap();
        } else {
            builder.remove(*name).unwrap();
        }
    }
    let sig = Signature::now("Peer", "peer@example.test").unwrap();
    let tree = repo.find_tree(builder.write().unwrap()).unwrap();
    repo.commit(
        Some("HEAD"),
        &sig,
        &sig,
        "peer change",
        &tree,
        &parent.iter().collect::<Vec<_>>(),
    )
    .unwrap()
}

pub(crate) fn fixture(options: &str) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mount = dir.join("mnt");
    std::fs::create_dir(&mount).unwrap();
    let remote = Repository::init_opts(
        dir.join("remote.git"),
        RepositoryInitOptions::new().bare(true).initial_head("main"),
    )
    .unwrap();
    upstream(
        &remote,
        &[
            ("file", Some(b"original")),
            ("remove", Some(b"remove")),
            (".gitignore", Some(b"*.tmp\nignored/\n")),
        ],
    );
    let mut args = vec![
        "gitfs".to_owned(),
        remote.path().display().to_string(),
        mount.display().to_string(),
        "-o".into(),
        format!(
            "repo_path={},committer_name=Local,committer_email=local@example.test,sentry_dsn=",
            dir.join("clone").display()
        ),
    ];
    if !options.is_empty() {
        args.extend(["-o".to_owned(), options.into()]);
    }
    let mut cfg = Cli::try_parse_from(args).unwrap().config().unwrap();
    cfg.prepare().unwrap();
    let (checkout, repo) = Checkout::clone(&cfg).unwrap();
    let fs = Filesystem::new(repo, Arc::new(cfg)).unwrap();
    Fixture {
        _tmp: tmp,
        fs,
        remote,
        checkout,
    }
}

fn content(repo: &Repository, path: &str) -> Vec<u8> {
    let id = repo
        .head()
        .unwrap()
        .peel_to_tree()
        .unwrap()
        .get_path(Path::new(path))
        .unwrap()
        .id();
    repo.find_blob(id).unwrap().content().to_vec()
}

fn exists(repo: &Repository, path: &str) -> bool {
    repo.head()
        .unwrap()
        .peel_to_tree()
        .unwrap()
        .get_path(Path::new(path))
        .is_ok()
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

fn read(fs: &mut Filesystem, path: &Path) -> Vec<u8> {
    let id = fs.open(path, libc::O_RDONLY, None).unwrap();
    let mut data = [0; 512];
    let len = fs.read(id, &mut data, 0).unwrap();
    fs.release(id).unwrap();
    data[..len].to_vec()
}

fn snapshot(fs: &mut Filesystem, base: &str) -> PathBuf {
    let head = fs.repo.head().unwrap().target().unwrap().to_string();
    let day = Path::new(base).join(&fs.list(Path::new(base)).unwrap()[0]);
    let name = fs
        .list(&day)
        .unwrap()
        .into_iter()
        .find(|s| s.to_str().unwrap().ends_with(&head[..10]))
        .unwrap();
    day.join(name)
}

fn assert_errno<T>(res: std::io::Result<T>, code: i32) {
    assert_eq!(
        res.err().expect("expected an error").raw_os_error(),
        Some(code)
    );
}

fn message(fs: &Filesystem) -> String {
    fs.repo
        .head()
        .unwrap()
        .peel_to_commit()
        .unwrap()
        .message()
        .unwrap()
        .into()
}

#[test]
fn current_hidden_files_and_custom_views() {
    let mut f = fixture("current_path=live,history_path=old");
    let fs = &mut f.fs;
    assert_eq!(fs.list("/".as_ref()).unwrap(), ["live", "old"]);
    assert_eq!(
        fs.list("/live".as_ref()).unwrap(),
        [".gitignore", "file", "remove"]
    );
    assert_errno(fs.stat("/live2".as_ref()), libc::ENOENT);
    assert_errno(fs.stat("/live/.git/config".as_ref()), libc::ENOENT);
    assert_errno(fs.stat("/live/../file".as_ref()), libc::EACCES);
    let stat = fs.stat("/live/file".as_ref()).unwrap();
    assert_eq!(stat.st_uid, fs.config.uid);
    assert_eq!(stat.st_size, 8);
    assert_eq!(read(fs, Path::new("/live/file")), b"original");
    let file = snapshot_path(fs, "/old", "file");
    assert_eq!(read(fs, &file), b"original");
}

fn snapshot_path(fs: &mut Filesystem, base: &str, path: &str) -> PathBuf {
    snapshot(fs, base).join(path)
}

#[test]
fn root_overlay_reserves_only_the_top_level_history() {
    let mut f = fixture("current_path=/,history_path=.versions");
    let fs = &mut f.fs;
    assert!(fs.list("/".as_ref()).unwrap().contains(&".versions".into()));
    fs.mkdir("/nested".as_ref(), 0o755).unwrap();
    assert!(fs.list("/nested".as_ref()).unwrap().is_empty());
    write(fs, "/nested/.versions", b"data");
    fs.commit().unwrap();
    let old = snapshot(fs, "/.versions");
    assert_eq!(read(fs, &old.join("nested/.versions")), b"data");
    assert_errno(fs.unlink("/.versions".as_ref()), libc::EROFS);
}

#[test]
fn snapshots_use_exact_paths_and_stay_read_only() {
    let mut f = fixture("cache_size=1");
    let fs = &mut f.fs;
    let old = snapshot(fs, "/history");
    assert_eq!(old.file_name().unwrap().len(), 19);
    assert_eq!(old.parent().unwrap().file_name().unwrap().len(), 10);
    for dir in [
        Path::new("/"),
        Path::new("/history"),
        old.parent().unwrap(),
        &old,
    ] {
        assert_eq!(fs.stat(dir).unwrap().st_mode, libc::S_IFDIR | 0o555);
        assert_errno(fs.mkdir(&dir.join("new"), 0o755), libc::EROFS);
    }
    let file = old.join("file");
    for flag in [
        libc::O_RDWR,
        libc::O_WRONLY,
        libc::O_TRUNC,
        libc::O_APPEND,
        libc::O_CREAT,
    ] {
        assert_errno(fs.open(&file, flag, None), libc::EROFS);
    }
    assert_errno(fs.unlink(&file), libc::EROFS);
    assert_errno(fs.rename("/current/file".as_ref(), &file), libc::EROFS);
    assert_errno(fs.chmod(&file, 0o755), libc::EROFS);
    assert_errno(fs.truncate(&file, 0, None), libc::EROFS);
    assert_errno(fs.access(&file, libc::W_OK), libc::EROFS);
    assert_errno(
        fs.stat("/history/1970-01-01/00-00-00-0000000000".as_ref()),
        libc::ENOENT,
    );
    assert_errno(fs.stat(&old.join("missing/file")), libc::ENOENT);
    assert_eq!(fs.stat(&file).unwrap().st_mode, libc::S_IFREG | 0o444);
    write(fs, "/current/file", b"edited");
    fs.commit().unwrap();
    assert_eq!(read(fs, &file), b"original");
    let latest = snapshot(fs, "/history");
    assert_eq!(read(fs, &latest.join("file")), b"edited");
    let id = fs.open(&file, libc::O_RDONLY, None).unwrap();
    let mut buf = [0; 3];
    assert_eq!(fs.read(id, &mut buf, 2).unwrap(), 3);
    assert_eq!(&buf, b"igi");
    assert_eq!(fs.read(id, &mut buf, 100).unwrap(), 0);
    assert_errno(fs.write(id, b"bad", 0), libc::EROFS);
    fs.release(id).unwrap();
}

#[test]
fn nested_directories_and_empty_placeholders() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    let mut dir = PathBuf::from("/current/new directory");
    fs.mkdir(&dir, 0o755).unwrap();
    fs.commit().unwrap();
    assert_eq!(message(fs), "Create the /new directory directory");
    for i in 0..26 {
        dir.push(i.to_string());
        fs.mkdir(&dir, 0o755).unwrap();
    }
    fs.commit().unwrap();
    assert_eq!(message(fs), "Update 26 items. Added 26 items.");
    assert!(exists(&fs.repo, "new directory/0/1/.keep"));
    assert!(fs.list(&dir).unwrap().is_empty());
    assert_errno(
        fs.open(&dir.join(".keep"), libc::O_RDWR, None),
        libc::ENOENT,
    );
    assert_errno(fs.rmdir("/current/new directory".as_ref()), libc::ENOTEMPTY);
    for _ in 0..27 {
        fs.rmdir(&dir).unwrap();
        dir.pop();
    }
    fs.commit().unwrap();
    assert!(!exists(&fs.repo, "new directory"));
}

#[test]
fn rename_open_handle_and_remove_directory_safely() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    fs.mkdir("/current/old".as_ref(), 0o755).unwrap();
    let id = fs
        .open("/current/old/x".as_ref(), libc::O_RDWR, Some(0o644))
        .unwrap();
    fs.rename("/current/old".as_ref(), "/current/new".as_ref())
        .unwrap();
    fs.write(id, b"data", 0).unwrap();
    fs.release(id).unwrap();
    fs.commit().unwrap();
    assert!(!exists(&fs.repo, "old"));
    assert!(exists(&fs.repo, "new/.keep"));
    assert_eq!(content(&fs.repo, "new/x"), b"data");
    assert_errno(fs.rmdir("/current/new".as_ref()), libc::ENOTEMPTY);
    assert_eq!(read(fs, Path::new("/current/new/x")), b"data");
    fs.rename("/current/new/x".as_ref(), "/current/new/y".as_ref())
        .unwrap();
    fs.commit().unwrap();
    assert_eq!(message(fs), "Rename /new/x to /new/y");
    assert!(!exists(&fs.repo, "new/x"));
    fs.unlink("/current/new/y".as_ref()).unwrap();
    fs.rmdir("/current/new".as_ref()).unwrap();
    fs.commit().unwrap();
    assert!(!exists(&fs.repo, "new"));
}

#[test]
fn limits_and_positional_io() {
    let mut f = fixture("max_size=0.00001,max_offset=0.000008");
    let fs = &mut f.fs;
    let path = Path::new("/current/new");
    let id = fs.open(path, libc::O_RDWR, Some(0o644)).unwrap();
    assert!(fs.busy());
    assert_eq!(fs.write(id, b"ab", 8).unwrap(), 2);
    assert_errno(fs.write(id, b"abc", 8), libc::EFBIG);
    assert_errno(fs.write(id, b"a", 9), libc::EFBIG);
    assert_errno(fs.write(id, b"a", u64::MAX), libc::EFBIG);
    assert_errno(fs.truncate(path, 11, Some(id)), libc::EFBIG);
    fs.truncate(path, 9, Some(id)).unwrap();
    fs.flush(id, true, true).unwrap();
    fs.release(id).unwrap();
    assert!(!fs.busy());
    assert_errno(fs.release(id), libc::EBADF);
    fs.commit().unwrap();
    assert_eq!(message(fs), "Update 1 items. Added 2 items.");
    assert_eq!(content(&fs.repo, "new"), b"\0\0\0\0\0\0\0\0a");
    fs.truncate(path, 0, None).unwrap();
    fs.commit().unwrap();
    assert_eq!(content(&fs.repo, "new"), b"");
}

#[test]
fn unlimited_size_and_empty_creates() {
    let mut f = fixture("max_size=0");
    let fs = &mut f.fs;
    let p = Path::new("/current/empty");
    let id = fs.open(p, libc::O_WRONLY, Some(0o644)).unwrap();
    fs.release(id).unwrap();
    fs.commit().unwrap();
    assert_eq!(message(fs), "Created /empty");
    fs.truncate(p, 11 * 1024 * 1024, None).unwrap();
    assert_eq!(fs.stat(p).unwrap().st_size, 11 * 1024 * 1024);
}

#[test]
fn append_handles_use_the_current_end_and_enforce_limits() {
    let mut f = fixture("");
    Arc::make_mut(&mut f.fs.config).max_size = 12;
    let fs = &mut f.fs;
    let path = Path::new("/current/file");
    let flags = libc::O_WRONLY | libc::O_APPEND;
    let a = fs.open(path, flags, None).unwrap();
    let b = fs.open(path, flags, None).unwrap();
    fs.write(a, b"12", 0).unwrap();
    fs.write(b, b"34", 0).unwrap();
    assert_errno(fs.write(a, b"5", 0), libc::EFBIG);
    fs.release(a).unwrap();
    fs.release(b).unwrap();
    fs.commit().unwrap();
    assert_eq!(content(&fs.repo, "file"), b"original1234");
}

#[test]
fn batch_does_not_publish_unrelated_worktree_edits_or_deletions() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    std::fs::write(fs.root.join("file"), b"private change").unwrap();
    std::fs::remove_file(fs.root.join("remove")).unwrap();
    std::fs::write(fs.root.join("secret"), b"local only").unwrap();
    write(fs, "/current/public", b"accepted");
    fs.commit().unwrap();
    push(&fs.repo, &fs.config).unwrap();
    assert_eq!(content(&f.remote, "file"), b"original");
    assert_eq!(content(&f.remote, "remove"), b"remove");
    assert!(!exists(&f.remote, "secret"));
    assert_eq!(content(&f.remote, "public"), b"accepted");
    assert_eq!(
        std::fs::read(fs.root.join("file")).unwrap(),
        b"private change"
    );
    assert!(!fs.root.join("remove").exists());
}

#[test]
fn staged_external_changes_are_preserved_for_recovery() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    std::fs::write(fs.root.join("file"), b"staged").unwrap();
    let mut index = fs.repo.index().unwrap();
    index.add_path(Path::new("file")).unwrap();
    index.write().unwrap();
    write(fs, "/current/public", b"accepted");
    assert!(fs.commit().is_err());
    assert_eq!(content(&fs.repo, "file"), b"original");
    assert!(!fs.batch.is_empty());
    index.read(true).unwrap();
    let staged = index.get_path(Path::new("file"), 0).unwrap();
    assert_eq!(fs.repo.find_blob(staged.id).unwrap().content(), b"staged");
}

#[test]
fn write_then_unlink_updates_surviving_hard_link() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    fs.link("/current/file".as_ref(), "/current/copy".as_ref())
        .unwrap();
    fs.commit().unwrap();
    write(fs, "/current/copy", b"changed");
    fs.unlink("/current/copy".as_ref()).unwrap();
    fs.commit().unwrap();
    assert!(!exists(&fs.repo, "copy"));
    assert_eq!(content(&fs.repo, "file"), b"changed");
}

#[test]
fn explicit_clone_reserves_an_empty_checkout_and_unlocks_on_error() {
    let f = fixture("");
    let mut cfg = (*f.fs.config).clone();
    let path = f._tmp.path().join("reserved");
    std::fs::create_dir(&path).unwrap();
    cfg.repo = Some(path.clone());
    let reservation = std::fs::File::open(&path).unwrap();
    reservation.try_lock().unwrap();
    assert!(Checkout::clone(&cfg).is_err());
    assert!(path.read_dir().unwrap().next().is_none());
    reservation.unlock().unwrap();
    cfg.branch = "missing".into();
    assert!(Checkout::clone(&cfg).is_err());
    cfg.branch = "main".into();
    let (_checkout, repo) = Checkout::clone(&cfg).unwrap();
    assert_eq!(content(&repo, "file"), b"original");
}

#[test]
fn ignore_rules_and_symlink_boundaries() {
    let mut f = fixture("hard_ignore=*.secret|internal");
    let fs = &mut f.fs;
    for name in [
        ".git/config",
        ".GIT/index",
        ".gitmodules",
        ".GITMODULES",
        ".KeeP",
        "file.KEEP",
        "test.tmp",
        "data.secret",
        "internal",
        "file.keep",
    ] {
        assert!(
            fs.open(
                &Path::new("/current").join(name),
                libc::O_WRONLY,
                Some(0o644)
            )
            .is_err(),
            "{name}"
        );
    }
    assert_errno(
        fs.rename("/current/file".as_ref(), "/current/new.tmp".as_ref()),
        libc::EACCES,
    );
    fs.symlink("../outside".as_ref(), "/current/link".as_ref())
        .unwrap();
    assert_errno(
        fs.open("/current/link/test".as_ref(), libc::O_WRONLY, Some(0o644)),
        libc::ENOTDIR,
    );
    assert_errno(
        fs.open("/current/link".as_ref(), libc::O_RDWR, None),
        libc::ELOOP,
    );
    assert_errno(fs.chmod("/current/link".as_ref(), 0o755), libc::ELOOP);
    fs.mkdir("/current/sub".as_ref(), 0o755).unwrap();
    assert_errno(fs.stat("/current/sub/.KEEP".as_ref()), libc::ENOENT);
    fs.symlink("../file".as_ref(), "/current/sub/link".as_ref())
        .unwrap();
    fs.commit().unwrap();
    let old = snapshot(fs, "/history");
    assert_eq!(
        fs.readlink(&old.join("sub/link")).unwrap(),
        Path::new("../file")
    );
}

#[test]
fn snapshot_copy_preserves_restricted_modes_without_spurious_commits() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    let path = Path::new("/current/file");
    let before = fs.repo.head().unwrap().target();
    for mode in [0o444, 0o644, 0o440, 0o640, 0o400, 0o600] {
        fs.chmod(path, mode).unwrap();
        assert_eq!(fs.stat(path).unwrap().st_mode & 0o777, mode as libc::mode_t);
        fs.commit().unwrap();
        assert_eq!(fs.repo.head().unwrap().target(), before);
    }
    for mode in [0o200, 0o602, 0o664, 0o1755, 0o2755, 0o4755] {
        assert_errno(fs.chmod(path, mode), libc::EINVAL);
    }
    assert_eq!(fs.stat(path).unwrap().st_mode, libc::S_IFREG | 0o600);
    for mode in [0o555, 0o500, 0o700] {
        fs.chmod(path, mode).unwrap();
        fs.commit().unwrap();
        let old = snapshot(fs, "/history");
        assert_eq!(
            fs.stat(&old.join("file")).unwrap().st_mode,
            libc::S_IFREG | 0o555
        );
    }
}

#[test]
fn hard_links_modes_and_noop_batch() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    fs.link("/current/file".as_ref(), "/current/copy".as_ref())
        .unwrap();
    fs.commit().unwrap();
    write(fs, "/current/copy", b"updated");
    fs.commit().unwrap();
    assert_eq!(content(&fs.repo, "file"), b"updated");
    assert_eq!(content(&fs.repo, "copy"), b"updated");
    assert_eq!(message(fs), "Update /copy");
    assert_errno(fs.chmod("/current/file".as_ref(), 0o777), libc::EINVAL);
    fs.chmod("/current/file".as_ref(), 0o755).unwrap();
    fs.commit().unwrap();
    assert_eq!(message(fs), "Chmod to 0755 on /file");
    let old = snapshot(fs, "/history");
    assert_eq!(
        fs.stat(&old.join("file")).unwrap().st_mode,
        libc::S_IFREG | 0o555
    );
    let before = fs.repo.head().unwrap().target();
    write(fs, "/current/copy", b"updated");
    fs.commit().unwrap();
    assert_eq!(fs.repo.head().unwrap().target(), before);
}

#[test]
fn platform_filenames_and_binary_content() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    let bytes = if cfg!(target_os = "linux") {
        &b"bin\xff"[..]
    } else {
        "雪".as_bytes()
    };
    let name = OsStr::from_bytes(bytes);
    let p = Path::new("/current").join(name);
    let id = fs.open(&p, libc::O_RDWR, Some(0o644)).unwrap();
    fs.write(id, b"\0\xff", 0).unwrap();
    fs.release(id).unwrap();
    fs.commit().unwrap();
    let old = snapshot(fs, "/history");
    assert_eq!(read(fs, &old.join(name)), b"\0\xff");
}

#[test]
fn accented_directory_names_list_in_current_and_history() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    let parent = Path::new("/current/abc");
    // Precomposed U+00ED, as most keyboards and Git hosts produce it.
    let (accented, renamed) = ("gh\u{ed}", "another gh\u{ed} folder");
    for dir in [parent, &parent.join(accented), &parent.join("plain")] {
        fs.mkdir(dir, 0o755).unwrap();
    }
    write(
        fs,
        &format!("/current/abc/{accented}/file.txt"),
        b"accented",
    );
    write(fs, "/current/abc/plain/file.txt", b"plain");
    assert_eq!(fs.list(parent).unwrap(), [accented, "plain"]);
    assert_eq!(
        read(fs, &parent.join(accented).join("file.txt")),
        b"accented"
    );
    fs.commit().unwrap();
    assert_eq!(
        content(&fs.repo, &format!("abc/{accented}/file.txt")),
        b"accented"
    );
    let old = snapshot(fs, "/history").join("abc");

    fs.rename(&parent.join(accented), &parent.join(renamed))
        .unwrap();
    assert_eq!(fs.list(parent).unwrap(), [renamed, "plain"]);
    assert_errno(fs.list(&parent.join(accented)), libc::ENOENT);
    assert_eq!(fs.list(&parent.join(renamed)).unwrap(), ["file.txt"]);
    assert_eq!(
        read(fs, &parent.join(renamed).join("file.txt")),
        b"accented"
    );
    fs.commit().unwrap();
    assert!(!exists(&fs.repo, &format!("abc/{accented}")));
    let new = snapshot(fs, "/history").join("abc");
    assert_ne!(new, old);
    // Snapshots are exact Git trees, including mkdir's placeholders.
    for (dir, name) in [(&old, accented), (&new, renamed)] {
        assert_eq!(fs.list(dir).unwrap(), [".keep", name, "plain"]);
        assert_eq!(fs.list(&dir.join(name)).unwrap(), [".keep", "file.txt"]);
        assert_eq!(
            fs.stat(&dir.join(name)).unwrap().st_mode & libc::S_IFMT,
            libc::S_IFDIR
        );
        assert_eq!(read(fs, &dir.join(name).join("file.txt")), b"accented");
        assert_eq!(read(fs, &dir.join("plain/file.txt")), b"plain");
    }
    assert_errno(fs.list(&new.join(accented)), libc::ENOENT);
}

#[cfg(target_os = "linux")]
#[test]
fn checkout_evicts_names_without_replacing_in_flight_listings() {
    let mut f = fixture("ro,current_path=/");
    let fs = &mut f.fs;
    let dir = Path::new("/");
    let old = fs.opendir();
    let (names, _) = fs.directory_page(old, dir, 0, true).unwrap().unwrap();
    let target = upstream(&f.remote, &[("new", Some(b"new")), ("remove", None)]);
    assert_eq!(fetch(&fs.repo, &fs.config).unwrap(), target);
    let mut changed = crate::fs::CheckoutChanges::default();
    fs.checkout(target, Some(&mut changed)).unwrap();
    let fresh = fs.opendir();
    let (updated, _) = fs.directory_page(fresh, dir, 0, true).unwrap().unwrap();
    assert!(updated.iter().any(|n| n.as_c_str() == c"new"));
    assert!(!updated.iter().any(|n| n.as_c_str() == c"remove"));
    let (last, _) = fs
        .directory_page(old, dir, names.len() + 2, true)
        .unwrap()
        .unwrap();
    assert!(Arc::ptr_eq(&last, &names));
    let (again, _) = fs.directory_page(old, dir, 0, true).unwrap().unwrap();
    assert!(Arc::ptr_eq(&again, &updated));
    fs.release(old).unwrap();
    fs.release(fresh).unwrap();
}

#[test]
fn prepared_checkout_does_not_replace_a_new_local_commit() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    let before = fs.repo.head().unwrap().target().unwrap();
    upstream(&f.remote, &[("file", Some(b"peer"))]);
    let id = fetch(&fs.repo, &fs.config).unwrap();
    let mut changed = crate::fs::CheckoutChanges::default();
    let plan = fs.prepare_checkout(id, &mut changed, true).unwrap();
    assert!(changed.current.contains(Path::new("file")));
    assert!(changed.days.is_empty());
    assert_eq!(fs.repo.head().unwrap().target(), Some(before));
    assert_eq!(read(fs, Path::new("/current/file")), b"original");

    write(fs, "/current/local", b"mine");
    fs.commit().unwrap();
    let newer = fs.repo.head().unwrap().target();
    assert!(fs.install_checkout(plan, &mut changed, true).is_err());
    assert_eq!(fs.repo.head().unwrap().target(), newer);
    assert_eq!(read(fs, Path::new("/current/local")), b"mine");
    assert_eq!(read(fs, Path::new("/current/file")), b"original");
}

#[test]
fn remote_fast_forward_and_push() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    let cfg = fs.config.clone();
    let target = upstream(&f.remote, &[("file", Some(b"peer")), ("remove", None)]);
    let id = fetch(&fs.repo, &cfg).unwrap();
    assert_eq!(id, target);
    let mut changed = crate::fs::CheckoutChanges::default();
    assert!(!fs.checkout(id, Some(&mut changed)).unwrap());
    assert_eq!(
        changed.current,
        ["", "file", "remove"].map(PathBuf::from).into()
    );
    assert_eq!(changed.days.len(), 1);
    changed = Default::default();
    assert!(!fs.checkout(id, Some(&mut changed)).unwrap());
    assert!(changed.is_empty());
    assert_eq!(read(fs, Path::new("/current/file")), b"peer");
    assert!(!fs.root.join("remove").exists());
    write(fs, "/current/new", b"mine");
    fs.commit().unwrap();
    assert!(fs.integrate(id).unwrap());
    push(&fs.repo, &cfg).unwrap();
    assert_eq!(content(&f.remote, "new"), b"mine");
    assert_eq!(
        f.remote
            .head()
            .unwrap()
            .peel_to_commit()
            .unwrap()
            .author()
            .name(),
        Some("Local")
    );
}

#[test]
fn rejects_stale_push_and_preserves_both_parents() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    write(fs, "/current/file", b"\0local\xff");
    fs.unlink("/current/remove".as_ref()).unwrap();
    write(fs, "/current/only-local", b"local");
    fs.commit().unwrap();
    let local = fs.repo.head().unwrap().target().unwrap();
    let remote = upstream(
        &f.remote,
        &[
            ("file", Some(b"\0remote")),
            ("remove", Some(b"changed")),
            ("only-peer", Some(b"peer")),
        ],
    );
    assert!(push(&fs.repo, &fs.config).is_err());
    let id = fetch(&fs.repo, &fs.config).unwrap();
    assert!(fs.integrate(id).unwrap());
    push(&fs.repo, &fs.config).unwrap();
    let head = f.remote.head().unwrap().peel_to_commit().unwrap();
    assert_eq!(head.parent_ids().collect::<Vec<_>>(), [local, remote]);
    assert_eq!(content(&f.remote, "file"), b"\0local\xff");
    assert!(!exists(&f.remote, "remove"));
    assert_eq!(content(&f.remote, "only-local"), b"local");
    assert_eq!(content(&f.remote, "only-peer"), b"peer");
    assert_eq!(read(fs, Path::new("/current/only-peer")), b"peer");
}

#[test]
fn conflicting_line_keeps_independent_edits_in_the_same_note() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    let base = b"lead: none\n\n## A\nidle\n\n## B\nidle\n";
    let local = b"lead: a\n\n## A\ndone-a\n\n## B\nidle\n";
    let peer = b"lead: b\n\n## A\nidle\n\n## B\ndone-b\n";
    let merged = b"lead: a\n\n## A\ndone-a\n\n## B\ndone-b\n";
    upstream(
        &f.remote,
        &[
            ("memory.md", Some(base)),
            ("opaque", Some(base)),
            (".gitattributes", Some(b"opaque -merge\n")),
        ],
    );
    fs.integrate(fetch(&fs.repo, &fs.config).unwrap()).unwrap();
    write(fs, "/current/memory.md", local);
    write(fs, "/current/opaque", local);
    fs.commit().unwrap();
    let ours = fs.repo.head().unwrap().target().unwrap();
    let theirs = upstream(
        &f.remote,
        &[("memory.md", Some(peer)), ("opaque", Some(peer))],
    );
    let id = fetch(&fs.repo, &fs.config).unwrap();
    let mut changed = crate::fs::CheckoutChanges::default();
    assert!(fs.checkout(id, Some(&mut changed)).unwrap());
    assert_eq!(read(fs, Path::new("/current/memory.md")), merged);
    assert_eq!(read(fs, Path::new("/current/opaque")), local);
    assert!(changed.current.contains(Path::new("memory.md")));
    assert!(!changed.current.contains(Path::new("opaque")));
    push(&fs.repo, &fs.config).unwrap();
    let head = f.remote.head().unwrap().peel_to_commit().unwrap();
    assert_eq!(head.parent_ids().collect::<Vec<_>>(), [ours, theirs]);
    assert_eq!(fs.progress.last_conflict, Some(head.id()));
    assert_eq!(fs.progress.pending_conflicts, 2);
    assert_eq!(content(&f.remote, "memory.md"), merged);
}

#[test]
fn conflicting_remote_deletion_keeps_local_file() {
    let mut f = fixture("");
    write(&mut f.fs, "/current/file", b"kept");
    f.fs.commit().unwrap();
    upstream(&f.remote, &[("file", None)]);
    let id = fetch(&f.fs.repo, &f.fs.config).unwrap();
    assert!(f.fs.integrate(id).unwrap());
    assert_eq!(content(&f.fs.repo, "file"), b"kept");
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting for worker"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn worker_suspends_page_reuse_until_successful_invalidation() {
    for success in [true, false] {
        let mut f = fixture("ro,fetch_timeout=0.04");
        f.fs.keep_pages = true;
        let id =
            f.fs.open("/current/file".as_ref(), libc::O_RDONLY, None)
                .unwrap();
        let state = Arc::new(Mutex::new(f.fs));
        let weak = Arc::downgrade(&state);
        let (sent, notified) = std::sync::mpsc::channel();
        state.lock().unwrap().invalidate = Some(Arc::new(move |paths| {
            let shared = weak.upgrade().unwrap();
            let fs = shared.lock().unwrap();
            assert!(paths.current.contains(Path::new("file")));
            #[cfg(target_os = "macos")]
            if fs.checkout_lookups.is_some() {
                // FSKit first revokes the old name before the checkout.
                // The original descriptor must still read the old bytes.
                assert!(fs.keep_pages);
                let mut bytes = [0; 8];
                assert_eq!(fs.read(id, &mut bytes, 0).unwrap(), bytes.len());
                assert_eq!(&bytes, b"original");
                return Ok(true);
            }
            assert!(!fs.keep_pages);
            let error = fs.read(id, &mut [0], 0).unwrap_err();
            assert_eq!(error.raw_os_error(), Some(libc::ESTALE));
            sent.send(()).unwrap();
            Ok(success)
        }));
        upstream(&f.remote, &[("file", Some(b"replaced"))]);
        let worker = Worker::start(state.clone()).unwrap();
        notified.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.finish().unwrap();
        assert_eq!(state.lock().unwrap().keep_pages, success);
    }
}

#[test]
fn worker_blocks_checkout_while_writing_then_batches_and_pulls() {
    let f = fixture("merge_timeout=0.04,fetch_timeout=0.04,min_idle_times=100");
    let state: Shared = Arc::new(Mutex::new(f.fs));
    let mut locked = state.lock().unwrap();
    let fs = &mut *locked;
    let id = fs
        .open("/current/file".as_ref(), libc::O_RDWR, None)
        .unwrap();
    fs.write(id, b"local", 0).unwrap();
    write(fs, "/current/other", b"extra");
    drop(locked);
    let worker = Worker::start(state.clone()).unwrap();
    let incoming = upstream(&f.remote, &[("third", Some(b"remote"))]);
    wait_for(|| {
        let fs = state.lock().unwrap();
        fs.repo.refname_to_id("refs/remotes/origin/main").unwrap() == incoming
    });
    let second = upstream(&f.remote, &[("fourth", Some(b"newer"))]);
    wait_for(|| {
        let fs = state.lock().unwrap();
        fs.repo.refname_to_id("refs/remotes/origin/main").unwrap() == second
    });
    assert!(!state.lock().unwrap().root.join("third").exists());
    state.lock().unwrap().release(id).unwrap();
    wait_for(|| exists(&f.remote, "other"));
    assert_eq!(content(&f.remote, "file"), b"localnal");
    assert_eq!(content(&f.remote, "third"), b"remote");
    assert_eq!(content(&f.remote, "fourth"), b"newer");
    upstream(&f.remote, &[("third", Some(b"edited"))]);
    wait_for(|| content(&state.lock().unwrap().repo, "third") == b"edited");
    worker.finish().unwrap();
}

#[test]
fn stalled_fetch_does_not_block_local_commits() {
    // Accept a git:// connection but withhold the remote's advertisement.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let f = fixture("merge_timeout=0.03,fetch_timeout=0.05,min_idle_times=100");
    let url = format!("git://{}/project.git", listener.local_addr().unwrap());
    f.fs.repo.remote_set_url("origin", &url).unwrap();
    let state = Arc::new(Mutex::new(f.fs));
    let worker = Worker::start(state.clone()).unwrap();
    let mut connection = None;
    wait_for(|| {
        connection = listener.accept().ok();
        connection.is_some()
    });
    write(
        &mut state.lock().unwrap(),
        "/current/during-fetch",
        b"saved",
    );
    wait_for(|| exists(&state.lock().unwrap().repo, "during-fetch"));
    assert_eq!(state.lock().unwrap().progress.network, "fetching");
    assert!(!exists(&f.remote, "during-fetch"));
    state
        .lock()
        .unwrap()
        .repo
        .remote_set_url("origin", f.remote.path().to_str().unwrap())
        .unwrap();
    drop(listener);
    drop(connection);
    worker.finish().unwrap();
    assert_eq!(content(&f.remote, "during-fetch"), b"saved");
}

#[test]
fn shutdown_flushes_open_file() {
    let f = fixture("merge_timeout=60");
    let state = Arc::new(Mutex::new(f.fs));
    let worker = Worker::start(state.clone()).unwrap();
    {
        let mut fs = state.lock().unwrap();
        let id = fs
            .open("/current/last".as_ref(), libc::O_WRONLY, Some(0o644))
            .unwrap();
        fs.write(id, b"last", 0).unwrap();
    }
    worker.finish().unwrap();
    assert_eq!(content(&f.remote, "last"), b"last");
}

#[test]
fn shutdown_failure_preserves_local_work() {
    let mut f = fixture("");
    write(&mut f.fs, "/current/recover", b"recover me");
    std::fs::rename(f.remote.path(), f._tmp.path().join("offline")).unwrap();
    let worker = Worker::start(Arc::new(Mutex::new(f.fs))).unwrap();
    assert!(worker.finish().is_err());
    let repo = Repository::open(&f.checkout.path).unwrap();
    assert_eq!(content(&repo, "recover"), b"recover me");
}

#[test]
fn refuses_nonempty_checkout_and_missing_branch() {
    let f = fixture("");
    let mut cfg = (*f.fs.config).clone();
    assert!(Checkout::clone(&cfg).is_err());
    assert!(f.checkout.path.join("file").exists());
    cfg.repo = Some(f._tmp.path().join("missing"));
    cfg.branch = "does-not-exist".into();
    assert!(Checkout::clone(&cfg).is_err());
}

#[test]
fn staging_tracks_only_accepted_writes_when_ignore_changes() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    std::fs::write(fs.root.join("unrelated"), b"private").unwrap();
    write(fs, "/current/before", b"keep this");
    write(fs, "/current/.gitignore", b"before\n.keep\n*.new\n");
    fs.mkdir("/current/new dir".as_ref(), 0o755).unwrap();
    fs.commit().unwrap();
    assert_eq!(content(&fs.repo, "before"), b"keep this");
    assert!(exists(&fs.repo, "new dir/.keep"));
    assert!(!exists(&fs.repo, "unrelated"));
    assert_errno(
        fs.open("/current/after.new".as_ref(), libc::O_RDWR, Some(0o644)),
        libc::EACCES,
    );
}

#[test]
fn external_ignore_file_and_submodules() {
    let tmp = tempfile::tempdir().unwrap();
    let ignore = tmp.path().join("excludes");
    std::fs::write(&ignore, "# extensions\n*.private\n").unwrap();
    let mut f = fixture(&format!("ignore_file={}", ignore.display()));
    let fs = &mut f.fs;
    assert_errno(
        fs.open("/current/x.private".as_ref(), libc::O_RDWR, Some(0o644)),
        libc::EACCES,
    );
    upstream(
        &f.remote,
        &[(
            ".gitmodules",
            Some(b"[submodule \"third-party\"]\npath = third-party\nurl = ./child.git\n"),
        )],
    );
    let oid = fetch(&fs.repo, &fs.config).unwrap();
    fs.integrate(oid).unwrap();
    assert_errno(
        fs.mkdir("/current/third-party".as_ref(), 0o755),
        libc::EACCES,
    );
}

#[test]
fn retry_after_remote_returns() {
    let mut f = fixture("merge_timeout=0.02,fetch_timeout=0.1");
    write(&mut f.fs, "/current/offline", b"retry me");
    let state = Arc::new(Mutex::new(f.fs));
    let remote = f.remote.path();
    let backup = f._tmp.path().join("offline");
    std::fs::rename(remote, &backup).unwrap();
    let worker = Worker::start(state.clone()).unwrap();
    wait_for(|| exists(&state.lock().unwrap().repo, "offline"));
    std::fs::rename(&backup, remote).unwrap();
    wait_for(|| exists(&f.remote, "offline"));
    worker.finish().unwrap();
    assert_eq!(content(&f.remote, "offline"), b"retry me");
}

#[test]
fn mount_point_and_checkout_cannot_overlap() {
    let f = fixture("");
    let mut cfg = (*f.fs.config).clone();
    cfg.repo = Some(cfg.mount.clone());
    assert!(Checkout::clone(&cfg).is_err());
    std::fs::write(cfg.mount.join("occupied"), b"preserve").unwrap();
    assert!(cfg.prepare().is_err());
    assert_eq!(
        std::fs::read(cfg.mount.join("occupied")).unwrap(),
        b"preserve"
    );
}

#[test]
fn explicit_checkout_can_be_remounted_only_when_clean() {
    let mut f = fixture("");
    let cfg = f.fs.config.clone();
    write(&mut f.fs, "/current/first", b"saved");
    f.fs.commit().unwrap();
    push(&f.fs.repo, &cfg).unwrap();
    assert!(Checkout::clone(&cfg).is_err());
    drop(f.fs);
    f.checkout.clean().unwrap();
    upstream(&f.remote, &[("file", Some(b"next"))]);
    let (checkout, repo) = Checkout::clone(&cfg).unwrap();
    assert_eq!(content(&repo, "first"), b"saved");
    assert_eq!(std::fs::read(checkout.path.join("file")).unwrap(), b"next");
    std::fs::write(checkout.path.join("file"), b"unsaved").unwrap();
    drop(repo);
    drop(checkout);
    assert!(Checkout::clone(&cfg).is_err());
    assert_eq!(
        std::fs::read(cfg.repo.as_ref().unwrap().join("file")).unwrap(),
        b"unsaved"
    );
}

#[test]
fn ignored_directory_cannot_leave_an_unremovable_placeholder() {
    let mut f = fixture("");
    assert_errno(f.fs.mkdir("/current/ignored".as_ref(), 0o755), libc::EACCES);
    assert!(!f.fs.root.join("ignored").exists());
    assert!(f.fs.batch.is_empty());
}

#[test]
fn feature_branch_sync_does_not_move_main() {
    let f = fixture("");
    let initial = f.remote.head().unwrap().peel_to_commit().unwrap();
    f.remote.branch("feature/test", &initial, false).unwrap();
    let mut cfg = (*f.fs.config).clone();
    cfg.branch = "feature/test".into();
    cfg.repo = Some(f._tmp.path().join("feature"));
    let (_checkout, repo) = Checkout::clone(&cfg).unwrap();
    let mut fs = Filesystem::new(repo, Arc::new(cfg)).unwrap();
    write(&mut fs, "/current/branch-only", b"edited");
    fs.commit().unwrap();
    push(&fs.repo, &fs.config).unwrap();
    assert_eq!(
        f.remote.refname_to_id("refs/heads/main").unwrap(),
        initial.id()
    );
    assert_eq!(
        f.remote.refname_to_id("refs/heads/feature/test").unwrap(),
        fs.repo.head().unwrap().target().unwrap()
    );
    assert!(!exists(&f.remote, "branch-only"));
}

#[test]
fn branch_history_groups_days_and_rejects_spoofed_snapshot_names() {
    let mut f = fixture("");
    let repo = &f.remote;
    let parent = repo.head().unwrap().peel_to_commit().unwrap();
    let old_sig = Signature::new(
        "Time",
        "test@example.test",
        &git2::Time::new(1_500_000_000, 0),
    )
    .unwrap();
    let old = repo
        .commit(
            Some("HEAD"),
            &old_sig,
            &old_sig,
            "older timestamp",
            &parent.tree().unwrap(),
            &[&parent],
        )
        .unwrap();
    let fs = &mut f.fs;
    let id = fetch(&fs.repo, &fs.config).unwrap();
    fs.integrate(id).unwrap();
    let history = Path::new("/history");
    let days = fs.list(history).unwrap();
    assert_eq!(days.len(), 2);
    let date = history.join(&days[1]);
    let names = fs.list(&date).unwrap();
    assert_eq!(names.len(), 1);
    assert!(names[0].to_str().unwrap().ends_with(&old.to_string()[..10]));
    assert_eq!(fs.stat(&date).unwrap().st_mtime, 1_500_000_000);
    let file = date.join(&names[0]).join("file");
    assert_eq!(fs.stat(&file).unwrap().st_ctime, 1_500_000_000);
    assert_errno(
        fs.stat(&history.join(&days[0]).join(&names[0])),
        libc::ENOENT,
    );
}

#[test]
fn failed_commit_keeps_batch_for_retry() {
    let mut f = fixture("");
    let fs = &mut f.fs;
    write(fs, "/current/waiting", b"retry");
    let lock = fs.repo.path().join("index.lock");
    let file = std::fs::File::create_new(&lock).unwrap();
    assert!(fs.commit().is_err());
    assert!(!fs.batch.is_empty());
    drop(file);
    std::fs::remove_file(lock).unwrap();
    fs.commit().unwrap();
    assert_eq!(content(&fs.repo, "waiting"), b"retry");
    assert!(fs.batch.is_empty());
}
impl workflow::Project {
    pub(crate) fn filesystem(&self) -> (Checkout, Filesystem) {
        let args = ["gitfs".to_owned()].into_iter().chain(self.args());
        let mut cfg = Cli::try_parse_from(args).unwrap().config().unwrap();
        cfg.prepare().unwrap();
        let (checkout, repo) = Checkout::clone(&cfg).unwrap();
        (checkout, Filesystem::new(repo, Arc::new(cfg)).unwrap())
    }
}

impl workflow::Client for Shared {
    type Handle = u64;
    fn open(&mut self, path: &str, flags: i32) -> std::io::Result<u64> {
        self.lock().unwrap().open(
            path.as_ref(),
            flags,
            (flags & libc::O_CREAT != 0).then_some(0o644),
        )
    }
    fn write(&mut self, file: &u64, offset: u64, data: &[u8]) {
        let mut fs = self.lock().unwrap();
        assert_eq!(fs.write(*file, data, offset).unwrap(), data.len());
        fs.flush(*file, true, false).unwrap();
    }
    fn read(&mut self, file: &u64) -> Vec<u8> {
        let mut buf = vec![0; 4096];
        let n = self.lock().unwrap().read(*file, &mut buf, 0).unwrap();
        buf.truncate(n);
        buf
    }
    fn close(&mut self, file: u64) {
        self.lock().unwrap().release(file).unwrap();
    }
    fn rename(&mut self, from: &str, to: &str) {
        self.lock()
            .unwrap()
            .rename(from.as_ref(), to.as_ref())
            .unwrap();
    }
    fn unlink(&mut self, path: &str) {
        self.lock().unwrap().unlink(path.as_ref()).unwrap();
    }
}

#[test]
fn git_cli_merge_and_locked_dependency_build() {
    let project = workflow::Project::new();
    let (_checkout, fs) = project.filesystem();
    let mut state = Arc::new(Mutex::new(fs));
    let worker = Worker::start(state.clone()).unwrap();
    project.exercise(&mut state);
    worker.finish().unwrap();
}

fn divergent_path(local_directory: bool, path: &str) {
    use std::fs;
    use workflow::git;

    let mut f = fixture("");
    let root = f._tmp.path();
    git(root, &["clone", "remote.git", "peer"]);
    let peer = root.join("peer");
    let local = Path::new("/current").join(path);
    let other = peer.join(path);
    if local_directory {
        if path == "file" {
            f.fs.unlink(&local).unwrap();
        }
        f.fs.mkdir(&local, 0o755).unwrap();
        write(
            &mut f.fs,
            local.join("nested").to_str().unwrap(),
            b"local dir",
        );
        fs::write(&other, "new peer file").unwrap();
    } else {
        write(&mut f.fs, local.to_str().unwrap(), b"local file");
        if path == "file" {
            fs::remove_file(&other).unwrap();
        }
        fs::create_dir(&other).unwrap();
        fs::write(other.join("nested"), "peer dir").unwrap();
    }
    fs::write(peer.join("independent"), "peer asset").unwrap();
    git(&peer, &["add", "-A"]);
    git(&peer, &["commit", "-m", "incompatible path type"]);
    git(&peer, &["push", "origin", "HEAD:main"]);
    f.fs.commit().unwrap();
    let upstream = fetch(&f.fs.repo, &f.fs.config).unwrap();
    let mut changed = crate::fs::CheckoutChanges::default();
    assert!(f.fs.checkout(upstream, Some(&mut changed)).unwrap());
    // The local path won the conflict. Only the independent upstream file
    // and its parent changed in the merged checkout.
    assert_eq!(
        changed.current,
        ["", "independent"].map(PathBuf::from).into()
    );
    push(&f.fs.repo, &f.fs.config).unwrap();
    let remote = f.remote.path();
    assert_eq!(git(remote, &["show", "main:independent"]), "peer asset");
    if local_directory {
        assert_eq!(
            git(remote, &["show", &format!("main:{path}/nested")]),
            "local dir"
        );
        assert_eq!(read(&mut f.fs, &local.join("nested")), b"local dir");
    } else {
        assert_eq!(
            git(remote, &["show", &format!("main:{path}")]),
            "local file"
        );
        assert_eq!(read(&mut f.fs, &local), b"local file");
    }
    assert_eq!(git(&f.fs.root, &["status", "--porcelain"]), "");
    git(remote, &["fsck", "--strict"]);
}

#[test]
fn path_conflict_local_dir_remote_file() {
    divergent_path(true, "vendor");
}
#[test]
fn path_conflict_local_file_remote_dir() {
    divergent_path(false, "vendor");
}
#[test]
fn path_conflict_replaced_by_local_dir() {
    divergent_path(true, "file");
}
#[test]
fn path_conflict_replaced_by_remote_dir() {
    divergent_path(false, "file");
}

#[test]
fn nested_submodule_keeps_its_pin_across_edits_and_cannot_be_moved() {
    use workflow::git;

    let mut f = fixture("");
    let root = f._tmp.path();
    git(root, &["init", "dependency"]);
    let dependency = root.join("dependency");
    std::fs::write(dependency.join("version"), "1").unwrap();
    git(&dependency, &["add", "version"]);
    git(&dependency, &["commit", "-m", "v1"]);
    let v1 = git(&dependency, &["rev-parse", "HEAD"]);
    git(root, &["clone", "remote.git", "peer"]);
    let peer = root.join("peer");
    git(
        &peer,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            dependency.to_str().unwrap(),
            "vendor/plugin",
        ],
    );
    git(&peer, &["commit", "-m", "pin dependency"]);
    git(&peer, &["push", "origin", "HEAD:main"]);
    let upstream = fetch(&f.fs.repo, &f.fs.config).unwrap();
    f.fs.integrate(upstream).unwrap();
    let plugin = Path::new("/current/vendor/plugin");
    assert_errno(
        f.fs.open(&plugin.join("data"), libc::O_RDWR, Some(0o644)),
        libc::EACCES,
    );
    let snap = snapshot(&mut f.fs, "/history");
    assert!(f.fs.list(&snap.join("vendor/plugin")).unwrap().is_empty());

    write(&mut f.fs, "/current/vendor/sibling", b"independent");
    f.fs.commit().unwrap();
    assert_eq!(git(&f.fs.root, &["rev-parse", "HEAD:vendor/plugin"]), v1);
    std::fs::write(dependency.join("version"), "2").unwrap();
    git(&dependency, &["commit", "-am", "v2"]);
    let v2 = git(&dependency, &["rev-parse", "HEAD"]);
    git(
        &peer.join("vendor/plugin"),
        &["pull", "--ff-only", "origin", "main"],
    );
    git(&peer, &["commit", "-am", "update pin"]);
    git(&peer, &["push", "origin", "HEAD:main"]);
    let upstream = fetch(&f.fs.repo, &f.fs.config).unwrap();
    assert!(f.fs.integrate(upstream).unwrap());
    push(&f.fs.repo, &f.fs.config).unwrap();
    let remote = f.remote.path();
    assert_eq!(git(remote, &["rev-parse", "main:vendor/plugin"]), v2);
    assert_eq!(git(remote, &["rev-parse", "main^1:vendor/plugin"]), v1);
    assert_eq!(git(remote, &["show", "main:vendor/sibling"]), "independent");
    assert_eq!(git(&f.fs.root, &["status", "--porcelain"]), "");
    assert_errno(
        f.fs.rename("/current/vendor".as_ref(), "/current/moved".as_ref()),
        libc::EACCES,
    );
    assert!(f.fs.batch.is_empty());
}

#[test]
fn parallel_writers_and_rejected_push_recover_without_a_partial_commit() {
    use workflow::git;
    let mut f = fixture("merge_timeout=0.02,fetch_timeout=0.02,idle_fetch_timeout=0.02");
    let base = git(&f.fs.root, &["rev-parse", "HEAD"]);
    let guard =
        f.fs.open("/current/blocks".as_ref(), libc::O_RDWR, Some(0o644))
            .unwrap();
    let state = Arc::new(Mutex::new(f.fs));
    let worker = Worker::start(state.clone()).unwrap();
    let path = Path::new("/current/blocks");
    const WRITERS: usize = 8;
    let start = std::sync::Barrier::new(WRITERS);
    thread::scope(|scope| {
        for n in 0..WRITERS {
            let state = state.clone();
            let start = &start;
            scope.spawn(move || {
                let id = state
                    .lock()
                    .unwrap()
                    .open(path, libc::O_RDWR, None)
                    .unwrap();
                start.wait();
                for i in 0..32 {
                    let mut fs = state.lock().unwrap();
                    let offset = ((i * WRITERS + n) * 256) as u64;
                    assert_eq!(fs.write(id, &[n as u8; 256], offset).unwrap(), 256);
                }
                let mut fs = state.lock().unwrap();
                fs.flush(id, true, true).unwrap();
                fs.release(id).unwrap();
            });
        }
    });
    let remote = f.remote.path();
    let lock = remote.join("refs/heads/main.lock");
    let lockfile = std::fs::File::create_new(&lock).unwrap();
    assert_eq!(git(&f.checkout.path, &["rev-parse", "HEAD"]), base);
    state.lock().unwrap().release(guard).unwrap();
    // Joining with the ref locked makes the rejected push deterministic.
    let failure = worker.finish().unwrap_err();
    assert!(
        format!("{failure:#}").contains("push failed"),
        "{failure:#}"
    );
    let local = git(&f.checkout.path, &["rev-parse", "HEAD"]);
    assert_eq!(git(&f.checkout.path, &["rev-parse", "HEAD^"]), base);
    assert_eq!(git(remote, &["rev-parse", "main"]), base);
    drop(lockfile);
    std::fs::remove_file(lock).unwrap();
    let peer = upstream(&f.remote, &[("peer-only", Some(b"racing push"))]);
    let worker = Worker::start(state.clone()).unwrap();
    wait_for(|| exists(&f.remote, "blocks"));
    worker.finish().unwrap();
    assert_eq!(
        git(remote, &["show", "-s", "--format=%P", "main"]),
        format!("{local} {peer}")
    );
    assert_eq!(git(remote, &["show", "main:peer-only"]), "racing push");
    let expected = (0..32 * WRITERS)
        .flat_map(|i| [(i % WRITERS) as u8; 256])
        .collect::<Vec<_>>();
    assert_eq!(content(&f.remote, "blocks"), expected);
    assert_eq!(git(remote, &["rev-list", "--count", "main"]), "4");
    git(remote, &["fsck", "--strict", "--full"]);
}

#[test]
fn lfs_attributes_partial_writes_and_history() {
    let mut f = fixture("lfs_size_threshold=0");
    let fs = &mut f.fs;
    let path = Path::new("/current/data.bin");
    write(
        fs,
        "/current/.gitattributes",
        b"*.bin filter=lfs diff=lfs merge=lfs -text\n",
    );
    write(fs, "/current/data.bin", b"abc");
    fs.commit().unwrap();
    let pointer = content(&fs.repo, "data.bin");
    assert_eq!(pointer,b"version https://git-lfs.github.com/spec/v1\noid sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\nsize 3\n");
    assert_eq!(read(fs, path), b"abc");
    let snapshot = snapshot(fs, "/history").join("data.bin");
    assert_eq!(fs.stat(&snapshot).unwrap().st_size, 3);
    let handle = fs.open(path, libc::O_RDWR, None).unwrap();
    fs.write(handle, b"X", 1).unwrap();
    fs.release(handle).unwrap();
    fs.commit().unwrap();
    assert_eq!(read(fs, path), b"aXc");
    fs.truncate(path, 2, None).unwrap();
    fs.commit().unwrap();
    assert_eq!(read(fs, path), b"aX");
    assert_eq!(read(fs, &snapshot), b"abc");
    assert_eq!(fs.stat(path).unwrap().st_size, 2);
    assert!(fs.repo.statuses(None).unwrap().is_empty());
}

#[test]
fn lfs_size_threshold_and_disabled_mode() {
    for enabled in [true, false] {
        let mut f = fixture(&format!(
            "lfs_enabled={enabled},lfs_size_threshold=0.0009765625"
        ));
        let fs = &mut f.fs;
        write(fs, "/current/at-limit", &[1; 1024]);
        write(fs, "/current/below", &[2; 1023]);
        fs.commit().unwrap();
        let blob = content(&fs.repo, "at-limit");
        assert_eq!(lfs::Pointer::parse(&blob).is_some(), enabled);
        assert_eq!(content(&fs.repo, "below"), vec![2; 1023]);
        assert_eq!(
            fs.stat(Path::new("/current/at-limit")).unwrap().st_size,
            1024
        );
    }
}

#[test]
fn lfs_missing_and_corrupt_payloads_fail_closed() {
    let mut f = fixture("lfs_auto_fetch=false");
    let fs = &mut f.fs;
    write(fs, "/current/.gitattributes", b"*.bin filter=lfs\n");
    write(fs, "/current/a.bin", b"abc");
    fs.commit().unwrap();
    let obj = fs
        .repo
        .path()
        .join("lfs/objects/ba/78/ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(read(fs, Path::new("/current/a.bin")), b"abc");
    std::fs::write(&obj, "bad").unwrap();
    let path = Path::new("/current/a.bin");
    assert_eq!(
        fs.open(path, libc::O_RDONLY, None)
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EIO)
    );
    std::fs::remove_file(obj).unwrap();
    assert_eq!(
        fs.open(path, libc::O_RDWR, None)
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EIO)
    );
    assert_eq!(
        std::fs::read(fs.root.join("a.bin")).unwrap(),
        content(&fs.repo, "a.bin")
    );
}

#[test]
fn lfs_preserves_threshold_files_when_they_shrink_and_during_renames() {
    let mut f = fixture("lfs_size_threshold=0.0009765625");
    let fs = &mut f.fs;
    let src = Path::new("/current/asset");
    write(fs, src.to_str().unwrap(), &[5; 2048]);
    fs.commit().unwrap();
    fs.truncate(src, 50, None).unwrap();
    fs.commit().unwrap();
    let blob = content(&fs.repo, "asset");
    assert_eq!(lfs::Pointer::parse(&blob).unwrap().size, 50);
    let dst = Path::new("/current/renamed");
    fs.rename(src, dst).unwrap();
    fs.commit().unwrap();
    assert_eq!(content(&fs.repo, "renamed"), blob);
    assert_eq!(read(fs, dst), vec![5; 50]);
    fs.unlink(dst).unwrap();
    fs.commit().unwrap();
    assert!(!exists(&fs.repo, "renamed"));
}

#[test]
fn lfs_failed_clean_retains_payload_and_batch_for_retry() {
    let mut f = fixture("lfs_size_threshold=0.0009765625");
    let fs = &mut f.fs;
    let data = vec![7; 2048];
    write(fs, "/current/asset", &data);
    let store = fs.repo.path().join("lfs");
    std::fs::write(&store, "blocked").unwrap();
    assert!(fs.commit().is_err());
    assert_eq!(std::fs::read(fs.root.join("asset")).unwrap(), data);
    assert!(!exists(&fs.repo, "asset"));
    std::fs::remove_file(store).unwrap();
    fs.commit().unwrap();
    assert_eq!(
        lfs::Pointer::parse(&content(&fs.repo, "asset"))
            .unwrap()
            .size,
        2048
    );
}

#[test]
fn lfs_disabled_exposes_literal_pointers_and_never_filters() {
    let mut f = fixture("lfs_enabled=false");
    let fs = &mut f.fs;
    let text=b"version https://git-lfs.github.com/spec/v1\noid sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\nsize 3\n";
    write(fs, "/current/.gitattributes", b"*.bin filter=lfs\n");
    write(fs, "/current/literal.bin", text);
    write(fs, "/current/data.bin", b"abc");
    fs.commit().unwrap();
    assert_eq!(content(&fs.repo, "data.bin"), b"abc");
    let old = snapshot(fs, "/history").join("literal.bin");
    for path in [Path::new("/current/literal.bin"), &old] {
        assert_eq!(fs.stat(path).unwrap().st_size, text.len() as i64);
        assert_eq!(read(fs, path), text);
    }
}

#[test]
fn shallow_checkout_merges_new_commits_without_losing_the_boundary() {
    let f = fixture("");
    upstream(&f.remote, &[("file", Some(b"second"))]);
    let tip = upstream(&f.remote, &[("file", Some(b"third"))]);
    let mut cfg = (*f.fs.config).clone();
    cfg.depth = 2;
    cfg.repo = Some(f._tmp.path().join("shallow"));
    let (checkout, repo) = Checkout::clone(&cfg).unwrap();
    assert!(repo.is_shallow());
    let mut fs = Filesystem::new(repo, Arc::new(cfg.clone())).unwrap();
    let day = fs.list("/history".as_ref()).unwrap().pop().unwrap();
    let day = Path::new("/history").join(day);
    assert_eq!(fs.list(&day).unwrap().len(), 2);
    write(&mut fs, "/current/local", b"unpublished");
    fs.commit().unwrap();
    upstream(&f.remote, &[("file", Some(b"fourth"))]);
    let other = upstream(&f.remote, &[("file", Some(b"fifth"))]);
    assert_eq!(fetch(&fs.repo, &cfg).unwrap(), other);
    assert!(fs.integrate(other).unwrap());
    push(&fs.repo, &cfg).unwrap();
    assert_eq!(content(&f.remote, "local"), b"unpublished");
    assert_eq!(content(&f.remote, "file"), b"fifth");
    assert!(
        f.remote
            .graph_descendant_of(f.remote.head().unwrap().target().unwrap(), tip)
            .unwrap()
    );
    drop(fs);
    checkout.clean().unwrap();
    let (checkout, repo) = Checkout::clone(&cfg).unwrap();
    assert!(repo.is_shallow());
    drop((repo, checkout));
    cfg.depth = 1;
    assert!(Checkout::clone(&cfg).is_err());
}

#[test]
fn cache_is_private_exclusive_and_never_resets_local_work() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture("");
    let root = f._tmp.path().join("cache");
    let config = |options: &str| {
        let mut cfg = Cli::try_parse_from([
            "gitfs",
            f.fs.config.remote.as_str(),
            f.fs.config.mount.to_str().unwrap(),
            "-o",
            &format!("cache_dir={},{options}", root.display()),
        ])
        .unwrap()
        .config()
        .unwrap();
        cfg.prepare()?;
        anyhow::Ok(cfg)
    };
    let cfg = config("depth=1").unwrap();
    let path = cfg.repo.clone().unwrap();
    assert_ne!(config("depth=0").unwrap().repo, cfg.repo);
    assert_ne!(config("depth=1,branch=other").unwrap().repo, cfg.repo);
    assert!(config("repo_path=/tmp/no").is_err());
    assert!(config("cache=false").is_err());
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    let (checkout, repo) = Checkout::clone(&cfg).unwrap();
    assert!(Checkout::clone(&cfg).is_err());
    drop(repo);
    checkout.clean().unwrap();
    upstream(&f.remote, &[("file", Some(b"new"))]);
    let (checkout, repo) = Checkout::clone(&config("depth=1").unwrap()).unwrap();
    assert_eq!(content(&repo, "file"), b"new");
    std::fs::write(path.join("file"), b"unsaved").unwrap();
    drop((repo, checkout));
    assert!(Checkout::clone(&cfg).is_err());
    assert_eq!(std::fs::read(path.join("file")).unwrap(), b"unsaved");
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(config("depth=1").is_err());
}

#[test]
fn mounting_a_shallow_local_source_keeps_its_boundary() {
    let f = fixture("");
    upstream(&f.remote, &[("file", Some(b"next"))]);
    let mut cfg = (*f.fs.config).clone();
    cfg.depth = 1;
    cfg.repo = Some(f._tmp.path().join("partial"));
    let (checkout, repo) = Checkout::clone(&cfg).unwrap();
    assert!(repo.is_shallow());
    cfg.remote = checkout.path.to_str().unwrap().into();
    cfg.repo = Some(f._tmp.path().join("copy"));
    cfg.depth = 0;
    let (_checkout, repo) = Checkout::clone(&cfg).unwrap();
    assert!(repo.is_shallow());
    let mut fs = Filesystem::new(repo, Arc::new(cfg)).unwrap();
    let old = snapshot(&mut fs, "/history");
    assert_eq!(fs.list(old.parent().unwrap()).unwrap().len(), 1);
}

#[test]
fn writable_search_sees_open_writers_and_cached_misses_before_commit() {
    let mut f = fixture("search_index=.");
    let fs = &mut f.fs;
    let dir = Path::new("/current");
    let file = dir.join("file");
    let hit = br#"["file"]"#;
    assert_eq!(fs.search(dir, 0, "original").unwrap(), hit);
    let id = fs.open(&file, libc::O_RDWR | libc::O_TRUNC, None).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), b"[]");
    fs.write(id, b"original", 0).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), hit);
    fs.truncate(&file, 4, Some(id)).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), b"[]");
    fs.release(id).unwrap();
    let id = fs
        .open(&file, libc::O_WRONLY | libc::O_APPEND, None)
        .unwrap();
    fs.write(id, b"inal", 0).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), hit);
    fs.release(id).unwrap();
    fs.truncate(&file, 0, None).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), b"[]");
    fs.commit().unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), b"[]");
}

#[test]
fn writable_search_tracks_atomic_saves_links_and_directory_replacement() {
    let mut f = fixture("current_path=/,search_index=notes");
    let fs = &mut f.fs;
    let dir = Path::new("/notes");
    let note = dir.join("note");
    let file = Path::new("/file");
    fs.mkdir(dir, 0o755).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), b"[]");
    fs.link(file, &note).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), br#"["note"]"#);
    let writer = fs.open(file, libc::O_RDWR, None).unwrap();
    fs.unlink(file).unwrap();
    fs.write(writer, b"replaced", 0).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), b"[]");
    assert_eq!(fs.search(dir, 0, "replaced").unwrap(), br#"["note"]"#);
    fs.release(writer).unwrap();

    let draft = dir.join("draft");
    let id = fs.open(&draft, libc::O_RDWR, Some(0o644)).unwrap();
    assert_eq!(fs.search(dir, 0, "fresh").unwrap(), b"[]");
    fs.write(id, b"fresh", 0).unwrap();
    assert_eq!(fs.search(dir, 0, "fresh").unwrap(), br#"["draft"]"#);
    fs.rename(&draft, &note).unwrap();
    assert_eq!(fs.search(dir, 0, "fresh").unwrap(), br#"["note"]"#);
    assert_eq!(fs.search(dir, 0, "replaced").unwrap(), b"[]");
    fs.write(id, b"\0", 5).unwrap();
    assert_eq!(fs.search(dir, 0, "fresh").unwrap(), b"[]");
    fs.truncate(&note, 5, Some(id)).unwrap();
    fs.release(id).unwrap();
    assert_eq!(fs.search(dir, 0, "fresh").unwrap(), br#"["note"]"#);
    fs.rename(&note, file).unwrap();
    fs.symlink(Path::new("../file"), &note).unwrap();
    assert_eq!(fs.search(dir, 0, "fresh").unwrap(), b"[]");
    fs.rename(file, &note).unwrap();
    assert_eq!(fs.search(dir, 0, "fresh").unwrap(), br#"["note"]"#);
    fs.rename(dir, Path::new("/old")).unwrap();
    fs.symlink(Path::new("old"), dir).unwrap();
    assert!(fs.search(dir, 0, "fresh").is_err());
    fs.unlink(dir).unwrap();
    fs.mkdir(dir, 0o755).unwrap();
    assert_eq!(fs.search(dir, 0, "fresh").unwrap(), b"[]");
    fs.rmdir(dir).unwrap();
    assert!(fs.search(dir, 0, "fresh").is_err());
}

#[test]
fn writable_search_tracks_lfs_pointer_replacement_and_expansion() {
    let mut f = fixture("search_index=.,lfs_size_threshold=0");
    let fs = &mut f.fs;
    let dir = Path::new("/current");
    write(fs, "/current/.gitattributes", b"*.bin filter=lfs\n");
    write(fs, "/current/data.bin", b"payload");
    assert_eq!(fs.search(dir, 0, "payload").unwrap(), br#"["data.bin"]"#);
    fs.commit().unwrap();
    assert_eq!(fs.search(dir, 0, "payload").unwrap(), b"[]");
    assert_eq!(fs.search(dir, 0, "sha256").unwrap(), b"[]");
    let id = fs.open(&dir.join("data.bin"), libc::O_RDWR, None).unwrap();
    assert_eq!(fs.search(dir, 0, "payload").unwrap(), br#"["data.bin"]"#);
    fs.release(id).unwrap();
    fs.commit().unwrap();
    assert_eq!(fs.search(dir, 0, "payload").unwrap(), b"[]");
}

#[test]
fn writable_search_uses_directory_spelling_after_case_only_rename() {
    let mut f = fixture("search_index=.");
    let fs = &mut f.fs;
    let dir = Path::new("/current");
    assert_eq!(fs.search(dir, 0, "original").unwrap(), br#"["file"]"#);
    fs.rename(&dir.join("file"), &dir.join("FILE")).unwrap();
    assert_eq!(fs.search(dir, 0, "original").unwrap(), br#"["FILE"]"#);
    if fs.root.join("file").exists() {
        fs.unlink(&dir.join("file")).unwrap();
        assert_eq!(fs.search(dir, 0, "original").unwrap(), b"[]");
    }
}

#[test]
fn writable_search_rechecks_directory_access_and_recovers_after_overflow() {
    let mut f = fixture("search_index=notes");
    let fs = &mut f.fs;
    let dir = Path::new("/current/notes");
    fs.mkdir(dir, 0o755).unwrap();
    write(fs, "/current/notes/note", b"match");
    assert_eq!(fs.search(dir, 0, "match").unwrap(), br#"["note"]"#);
    fs.chmod(dir, 0o644).unwrap();
    assert_eq!(
        fs.search(dir, 0, "match").unwrap_err().raw_os_error(),
        Some(libc::EACCES)
    );
    fs.chmod(dir, 0o755).unwrap();
    assert_eq!(fs.search(dir, 0, "match").unwrap(), br#"["note"]"#);
    let note = dir.join("note");
    fs.truncate(&note, 8 * 1024 * 1024 + 1, None).unwrap();
    assert_eq!(
        fs.search(dir, 0, "match").unwrap_err().raw_os_error(),
        Some(libc::EFBIG)
    );
    fs.truncate(&note, 5, None).unwrap();
    assert_eq!(fs.search(dir, 0, "match").unwrap(), br#"["note"]"#);
}

#[test]
fn alternate_transfers_leave_origin_and_its_credentials_alone() {
    for options in ["", "depth=1"] {
        let mut f = fixture(options);
        let fs = &mut f.fs;
        let mut cfg = (*fs.config).clone();
        cfg.credentials.username = "primary".into();
        cfg.credentials.password = "private".into();
        cfg.credentials.ssh_key = Some("/primary/key".into());
        cfg.credentials.ssh_user = "primary-user".into();
        let other = url::Url::from_file_path(f.remote.path()).unwrap();
        let endpoint = repository::Endpoint::new(&cfg, Some(other.as_str()));
        assert!(endpoint.credentials.username.is_empty());
        assert!(endpoint.credentials.password.is_empty());
        assert!(endpoint.credentials.ssh_key.is_none());
        assert!(endpoint.credentials.ssh_user.is_empty());
        let offline = "ssh://git@127.0.0.1:1/unreachable";
        fs.repo.remote_set_url("origin", offline).unwrap();
        let tip = upstream(&f.remote, &[("peer", Some(b"remote"))]);
        let id = endpoint
            .fetch(&fs.repo, &cfg, "refs/gitfs/fallback")
            .unwrap();
        assert_eq!(id, tip);
        fs.integrate(id).unwrap();
        write(fs, "/current/local", b"saved");
        fs.commit().unwrap();
        endpoint.push(&fs.repo, &cfg).unwrap();
        assert_eq!(content(&f.remote, "local"), b"saved");
        assert_eq!(fs.repo.find_remote("origin").unwrap().url(), Some(offline));
        assert_eq!(fs.repo.remotes().unwrap().len(), 1);
    }
}

// Exercise both Git implementations without a network service or credentials.
// Only this disposable checkout rewrites the HTTPS URL to the local bare repo.
fn fallback_fixture(options: &str) -> Fixture {
    let f = fixture(&format!(
        "fallback_url=https://backup.invalid/project.git,{options}"
    ));
    let local = url::Url::from_file_path(f.remote.path()).unwrap();
    f.fs.repo
        .config()
        .unwrap()
        .set_str(
            &format!("url.{local}.insteadOf"),
            "https://backup.invalid/project.git",
        )
        .unwrap();
    f
}

const OFFLINE_SSH: &str = "ssh://git@127.0.0.1:1/unreachable";
const TRACKING: &str = "refs/remotes/origin/main";

#[test]
fn fallback_handles_a_fetch_outage_and_final_push() {
    for options in ["merge_timeout=60", "depth=1,merge_timeout=60"] {
        let f = fallback_fixture(options);
        f.fs.repo.remote_set_url("origin", OFFLINE_SSH).unwrap();
        upstream(&f.remote, &[("peer", Some(b"remote"))]);
        let state = Arc::new(Mutex::new(f.fs));
        let worker = Worker::start(state.clone()).unwrap();
        write(&mut state.lock().unwrap(), "/current/local", b"saved");
        worker.finish().unwrap();
        let fs = state.lock().unwrap();
        let head = f.remote.head().unwrap().target().unwrap();
        assert_eq!(fs.progress.last_push, Some((head, "fallback HTTPS")));
        assert_eq!(fs.repo.refname_to_id(TRACKING).unwrap(), head);
        assert_eq!(content(&f.remote, "local"), b"saved");
        assert_eq!(content(&f.remote, "peer"), b"remote");
        fs.repo
            .remote_set_url("origin", f.remote.path().to_str().unwrap())
            .unwrap();
        assert_eq!(
            failover::fetch(&fs.repo, &fs.config).unwrap(),
            failover::Fetched::Origin(head)
        );
    }
}

#[test]
fn fallback_rechecks_the_tip_after_an_interrupted_push() {
    for already_accepted in [false, true] {
        let mut f = fallback_fixture("merge_timeout=60");
        let fs = &mut f.fs;
        let base = failover::fetch(&fs.repo, &fs.config).unwrap();
        write(fs, "/current/local", b"saved");
        fs.commit().unwrap();
        let head = fs.repo.head().unwrap().target().unwrap();
        if already_accepted {
            // Publish without updating origin/main, as if the acknowledgement was lost.
            let url = f.remote.path().to_str().unwrap();
            repository::Endpoint::new(&fs.config, Some(url))
                .push(&fs.repo, &fs.config)
                .unwrap();
            assert_eq!(fs.repo.refname_to_id(TRACKING).unwrap(), base.tip());
            // A second push would fail, but fetching the accepted tip still works.
            fs.repo
                .config()
                .unwrap()
                .set_str(
                    &format!("url.{OFFLINE_SSH}.pushInsteadOf"),
                    "https://backup.invalid/project.git",
                )
                .unwrap();
        }
        fs.repo
            .remote_set_pushurl("origin", Some(OFFLINE_SSH))
            .unwrap();
        assert_eq!(
            failover::push(&fs.repo, &fs.config, base, head).unwrap(),
            "fallback HTTPS"
        );
        assert_eq!(f.remote.head().unwrap().target().unwrap(), head);
        assert_eq!(fs.repo.refname_to_id(TRACKING).unwrap(), head);
    }
}

#[test]
fn fallback_never_bypasses_a_rejection_or_overwrites_a_competing_push() {
    for offline in [false, true] {
        let mut f = fallback_fixture("merge_timeout=60");
        let fs = &mut f.fs;
        let base = failover::fetch(&fs.repo, &fs.config).unwrap();
        write(fs, "/current/local", b"saved");
        fs.commit().unwrap();
        let head = fs.repo.head().unwrap().target().unwrap();
        let peer = upstream(&f.remote, &[("peer", Some(b"change"))]);
        if offline {
            fs.repo
                .remote_set_pushurl("origin", Some(OFFLINE_SSH))
                .unwrap();
        }
        assert!(failover::push(&fs.repo, &fs.config, base, head).is_err());
        assert_eq!(f.remote.head().unwrap().target().unwrap(), peer);
        // Only a connection failure warrants a new fetch.
        assert_eq!(
            fs.repo.refname_to_id(TRACKING).unwrap(),
            if offline { peer } else { base.tip() }
        );
    }
}

#[test]
fn fallback_cannot_rewind_the_tracking_branch() {
    let f = fallback_fixture("merge_timeout=60");
    let fs = &f.fs;
    let old = fs.repo.refname_to_id(TRACKING).unwrap();
    let newer = upstream(&f.remote, &[("peer", Some(b"new"))]);
    assert_eq!(fetch(&fs.repo, &fs.config).unwrap(), newer);
    f.remote
        .reference("refs/heads/main", old, true, "stale mirror")
        .unwrap();
    fs.repo.remote_set_url("origin", OFFLINE_SSH).unwrap();
    let err = failover::fetch(&fs.repo, &fs.config).unwrap_err();
    assert!(err.to_string().contains("last known origin tip"));
    assert_eq!(fs.repo.refname_to_id(TRACKING).unwrap(), newer);
    assert!(fs.repo.find_reference("refs/gitfs/fallback").is_err());
}
