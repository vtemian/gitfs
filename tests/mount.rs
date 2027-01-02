//! Run make test-mount with Linux FUSE 3 or the enabled GitFS FSKit extension.
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_gitfs");

#[test]
fn cli() {
    for flag in ["-v", "--version", "--help"] {
        let out = Command::new(BIN).arg(flag).output().unwrap();
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("gitfs"));
    }
    let out = Command::new(BIN)
        .args([
            "https://example.invalid/repo",
            "/missing",
            "-o",
            "password=redact-me,max_size=-1",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("redact-me"));
}

#[test]
fn help_lists_mount_options_offline() {
    let help = |flag| {
        let out = Command::new(BIN).arg(flag).output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    let short = help("-h");
    assert!(short.contains("Run gitfs --help to list all mount options."));
    assert!(!short.contains("depth") && !short.contains("docs/arguments.md"));
    let long = help("--help");
    assert!(long.len() > short.len() && long.contains("Mount options (-o):"));
    // Flags stand alone and the other options name their value, unit and default.
    for line in [
        "\n  ro, rw\n          Mount read-only",
        "[default: rw]",
        "\n  branches=NAME[:NAME...]\n          Mount up to 16 existing branches side by side.",
        "\n  depth=N\n          Initial Git history depth in commits.",
        "\n  progress=auto|true|false\n          Show startup progress on stderr.",
        "\n  allow_other[=BOOL]\n",
        "\n  max_size=MIB\n          Maximum resulting write end or truncate length in MiB.",
        "\n  merge_timeout=SECONDS\n          Quiet period in seconds before processing writes [default: 5]",
        "\n  search_transport=xattr|ioctl\n",
        "[default: ioctl for rw, xattr for ro] [Linux only]",
        "[aliases: fetch_delay]",
        "\n  defaults, _netdev, dev, suid, nodev, nosuid\n",
    ] {
        assert!(long.contains(line), "{line:?} is missing from:\n{long}");
    }
    let out = Command::new(BIN)
        .args(["https://example.invalid/repo", "/missing", "-o", "depth"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("depth requires a value, depth=N"));
}

struct Mounted {
    child: Child,
    mount: PathBuf,
    unmounted: bool,
    timeout: Duration,
}

impl Mounted {
    fn until(&mut self, mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() {
            if let Some(rc) = self.child.try_wait().unwrap() {
                panic!("gitfs exited early ({rc})");
            }
            assert!(
                start.elapsed() < self.timeout,
                "timed out waiting for gitfs"
            );
            thread::sleep(Duration::from_millis(50));
        }
    }

    // FUSE can deliver RELEASE after close(2) returns. Wait for the worker
    // to observe the close before testing an explicit sync after a write.
    fn wait_for_close(&mut self, project: &Project) {
        self.until(|| control(project, &["status"], true).contains("Open writers: 0"));
    }

    fn unmount(&self) -> std::io::Result<()> {
        #[cfg(target_os = "linux")]
        let mut command = Command::new("fusermount3");
        #[cfg(target_os = "linux")]
        command.arg("-u").env("LC_ALL", "C");
        #[cfg(target_os = "macos")]
        let mut command = Command::new("umount");
        let output = command.arg(&self.mount).output()?;
        // Parallel tests sometimes see a transient EBUSY just after closing
        // the last reader. Still require a normal unmount.
        #[cfg(target_os = "linux")]
        let output = {
            let start = Instant::now();
            let mut output = output;
            while !output.status.success()
                && String::from_utf8_lossy(&output.stderr).contains("Device or resource busy")
                && start.elapsed() < Duration::from_millis(500)
            {
                thread::sleep(Duration::from_millis(20));
                output = command.output()?;
            }
            output
        };
        if !output.status.success() {
            return Err(std::io::Error::other(format!(
                "{command:?} failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    }

    fn finish(mut self) {
        self.unmount().expect("failed to unmount gitfs");
        self.unmounted = true;
        // The mount can disappear before the worker finishes its final push.
        let start = Instant::now();
        loop {
            if let Some(rc) = self.child.try_wait().unwrap() {
                assert!(rc.success(), "gitfs shutdown failed ({rc})");
                break;
            }
            assert!(
                start.elapsed() < self.timeout,
                "timed out waiting for gitfs to exit after unmount"
            );
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!self.mount.join("current").try_exists().unwrap());
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        if !self.unmounted {
            let _ = self.unmount();
        }
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn mounted_roundtrip() {
    roundtrip(&seeded_project());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires the enabled GitFS FSKit extension"]
fn fskit_rejects_extended_attributes_without_committing_appledouble() {
    let project = seeded_project();
    let mut m = Mounted::start(&project);
    let seed = m.mount.join("current/seed");
    m.until(|| seed.is_file());
    fs::write(&seed, "updated").unwrap();
    let output = Command::new("/usr/bin/xattr")
        .args(["-w", "org.gitfs.test", "value"])
        .arg(&seed)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!seed.with_file_name("._seed").try_exists().unwrap());
    m.finish();
    assert_eq!(
        git(&project.remote, &["ls-tree", "-r", "--name-only", "main"]),
        "seed"
    );
    assert_eq!(git(&project.remote, &["show", "main:seed"]), "updated");
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires the enabled GitFS FSKit extension"]
fn fskit_keeps_the_volume_event_log_out_of_root_checkouts() {
    let project = seeded_project();
    let mut m = Mounted::start_with_options(&project, &["-o", "current_path=/"]);
    let seed = m.mount.join("seed");
    m.until(|| seed.is_file());
    let log = m.mount.join(".fseventsd");
    assert!(fs::create_dir(&log).is_err());
    fs::write(&seed, "updated").unwrap();
    m.finish();
    assert_eq!(
        git(&project.remote, &["ls-tree", "-r", "--name-only", "main"]),
        "seed"
    );
    assert_eq!(git(&project.remote, &["show", "main:seed"]), "updated");

    project.pull(&project.peer);
    fs::create_dir(project.peer.join(".fseventsd")).unwrap();
    fs::write(project.peer.join(".fseventsd/tracked"), "original").unwrap();
    project.publish("tracked directory with the same name");
    let mut m = Mounted::start_with_options(&project, &["-o", "current_path=/"]);
    m.until(|| seed.is_file());
    assert_eq!(fs::read(log.join("tracked")).unwrap(), b"original");
    assert!(fs::write(log.join("fseventsd-uuid"), "event log").is_err());
    m.finish();
    assert_eq!(
        git(&project.remote, &["ls-tree", "-r", "--name-only", "main"]),
        ".fseventsd/tracked\nseed"
    );
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires the enabled GitFS FSKit extension"]
fn fskit_writes_through_the_session_by_default_and_with_rw() {
    for options in [&[][..], &["-o", "rw"][..]] {
        let project = seeded_project();
        let mut m = Mounted::start_with_options(&project, options);
        let seed = m.mount.join("current/seed");
        m.until(|| seed.is_file());
        fs::write(&seed, "updated").unwrap();
        control(&project, &["sync", "--wait"], true);
        assert_eq!(git(&project.remote, &["show", "main:seed"]), "updated");
        m.finish();
    }
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn mount_flags_enforce_read_only() {
    let project = seeded_project();
    // Arguments emitted by mount.fuse when called by mount -t fuse.gitfs.
    let mut m = Mounted::start_with_options(&project, &["-o", "ro,branch=main,dev,suid"]);
    let seed = m.mount.join("current/seed");
    m.until(|| seed.is_file());
    assert_eq!(fs::read(&seed).unwrap(), b"before");
    assert_eq!(
        fs::write(&seed, b"forbidden").unwrap_err().raw_os_error(),
        Some(libc::EROFS)
    );
    m.finish();
    assert_eq!(git(&project.remote, &["show", "main:seed"]), "before");
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn paged_directory_reads_and_replacement_after_sync() {
    let project = seeded_project();
    let dir = project.peer.join("notes");
    fs::create_dir(&dir).unwrap();
    let names = (0..512)
        .map(|i| format!("note-{i:04}-{}.md", "a".repeat(i % 200)))
        .collect::<Vec<_>>();
    for name in &names {
        fs::write(dir.join(name), name.repeat(64)).unwrap();
    }
    project.publish("multi-page directory");
    let mut m = Mounted::start_with_options(
        &project,
        &["-o", "ro,fetch_timeout=60,idle_fetch_timeout=60"],
    );
    let notes = m.mount.join("current/notes");
    m.until(|| notes.is_dir());
    // Keep an enumeration open across checkout. Long, variable names span
    // both FUSE pages and the application's getdents buffer.
    #[cfg(target_os = "linux")]
    let (first, rest) = {
        let mut entries = notes.read_dir().unwrap();
        (entries.next().unwrap().unwrap().file_name(), entries)
    };
    let list = || {
        let mut items = notes
            .read_dir()
            .unwrap()
            .map(|item| item.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        items.sort();
        items
    };
    assert_eq!(list(), names);
    for name in &names {
        let mut file = fs::File::open(notes.join(name)).unwrap();
        let text = name.repeat(64);
        assert_eq!(file.metadata().unwrap().len(), text.len() as u64);
        assert_eq!(std::io::read_to_string(&mut file).unwrap(), text);
    }
    fs::write(dir.join(&names[0]), b"short").unwrap();
    fs::write(dir.join(&names[511]), b"last").unwrap();
    fs::remove_file(dir.join(&names[1])).unwrap();
    fs::write(dir.join("new.md"), b"new").unwrap();
    project.publish("replace, remove and add notes");
    control(&project, &["sync", "--wait"], true);
    #[cfg(target_os = "linux")]
    {
        let original: Vec<_> = std::iter::once(first)
            .chain(rest.map(|item| item.unwrap().file_name()))
            .map(|name| name.into_string().unwrap())
            .collect();
        assert_eq!(original, names);
        assert_eq!(fs::metadata(notes.join(&names[511])).unwrap().len(), 4);
    }
    let mut expected = names.clone();
    expected[1] = "new.md".into();
    expected.sort();
    assert_eq!(list(), expected);
    assert_eq!(fs::read(notes.join(&names[0])).unwrap(), b"short");
    assert_eq!(fs::read(notes.join("new.md")).unwrap(), b"new");
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn cached_metadata_tracks_remote_changes_after_expiry() {
    let project = seeded_project();
    let timeout = if cfg!(target_os = "linux") {
        "metadata_timeout=1"
    } else {
        "metadata_timeout=0"
    };
    let mut m = Mounted::start_with_options(&project, &["-o", timeout]);
    let path = m.mount.join("current/seed");
    m.until(|| path.is_file());
    assert_eq!(fs::metadata(&path).unwrap().len(), 6);
    fs::write(project.peer.join("seed"), b"new").unwrap();
    project.publish("shorten seed");
    m.until(|| fs::metadata(&path).is_ok_and(|s| s.len() == 3));
    assert_eq!(fs::read(&path).unwrap(), b"new");
    fs::remove_file(project.peer.join("seed")).unwrap();
    project.publish("delete seed");
    m.until(|| fs::metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
    m.finish();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount a FUSE filesystem"]
fn checkout_expires_raw_names_and_both_sides_of_directory_rename() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let project = seeded_project();
    let raw = OsStr::from_bytes(b"case-\xff");
    let old = project.peer.join("old");
    fs::create_dir(&old).unwrap();
    fs::write(old.join(raw), "note").unwrap();
    project.publish("seed raw name");
    let mut m = Mounted::start_with_options(
        &project,
        &["-o", "ro,fetch_timeout=60,idle_fetch_timeout=60"],
    );
    let view = m.mount.join("current");
    m.until(|| view.join("old").is_dir());
    let new = project.peer.join("new");
    fs::rename(&old, &new).unwrap();
    project.publish("move directory");
    assert_eq!(fs::read(view.join("old").join(raw)).unwrap(), b"note");
    assert!(!view.join("new").try_exists().unwrap());
    control(&project, &["sync", "--wait"], true);
    assert!(!view.join("old").try_exists().unwrap());
    assert_eq!(fs::read(view.join("new").join(raw)).unwrap(), b"note");

    fs::remove_file(new.join(raw)).unwrap();
    fs::create_dir(new.join(raw)).unwrap();
    fs::write(new.join(raw).join("child"), "nested").unwrap();
    project.publish("change raw file into directory");
    assert!(view.join("new").join(raw).is_file());
    control(&project, &["sync", "--wait"], true);
    assert_eq!(
        fs::read(view.join("new").join(raw).join("child")).unwrap(),
        b"nested"
    );
    m.finish();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount a FUSE filesystem"]
fn writable_metadata_tracks_local_mutations_without_waiting_for_expiry() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let project = seeded_project();
    let mut m = Mounted::start_with_options(&project, &["-o", "merge_timeout=10"]);
    let live = m.mount.join("current");
    let src = live.join("seed");
    let dst = live.join("target");
    m.until(|| src.is_file());
    let reader = fs::File::open(&src).unwrap();
    assert_eq!(reader.metadata().unwrap().len(), 6);
    fs::write(&src, "new contents").unwrap();
    assert_eq!(reader.metadata().unwrap().len(), 12);
    let writer = fs::OpenOptions::new().write(true).open(&src).unwrap();
    writer.set_len(3).unwrap();
    assert_eq!(fs::metadata(&src).unwrap().len(), 3);
    drop(writer);
    drop(reader);
    fs::set_permissions(&src, fs::Permissions::from_mode(0o755)).unwrap();
    assert_ne!(fs::metadata(&src).unwrap().mode() & 0o111, 0);
    fs::write(&dst, "previous").unwrap();
    assert_eq!(fs::metadata(&dst).unwrap().len(), 8);
    fs::rename(&src, &dst).unwrap();
    assert!(!src.try_exists().unwrap());
    assert_eq!(fs::metadata(&dst).unwrap().len(), 3);
    assert_eq!(fs::read(&dst).unwrap(), b"new");
    fs::remove_file(&dst).unwrap();
    assert!(!dst.try_exists().unwrap());
    fs::create_dir(&dst).unwrap();
    assert!(dst.is_dir());
    fs::write(dst.join("child"), "saved").unwrap();
    m.wait_for_close(&project);
    control(&project, &["sync", "--wait"], true);
    assert_eq!(
        git(&project.remote, &["show", "main:target/child"]),
        "saved"
    );
    m.finish();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount a FUSE filesystem"]
fn cached_hard_links_observe_writes_through_either_name() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let project = seeded_project();
    let mut m = Mounted::start(&project);
    let src = m.mount.join("current/seed");
    let dst = m.mount.join("current/second");
    m.until(|| src.is_file());
    fs::hard_link(&src, &dst).unwrap();
    assert_eq!(fs::metadata(&src).unwrap().nlink(), 2);
    assert_eq!(fs::metadata(&dst).unwrap().len(), 6);
    fs::write(&src, "changed").unwrap();
    assert_eq!(fs::metadata(&dst).unwrap().len(), 7);
    fs::set_permissions(&dst, fs::Permissions::from_mode(0o755)).unwrap();
    assert_ne!(fs::metadata(&src).unwrap().mode() & 0o111, 0);
    fs::remove_file(&dst).unwrap();
    assert_eq!(fs::metadata(&src).unwrap().nlink(), 1);
    m.finish();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount a FUSE filesystem"]
fn local_commit_refreshes_cached_history_day_before_sync_returns() {
    use std::os::unix::fs::MetadataExt;
    let project = seeded_project();
    let mut m =
        Mounted::start_with_options(&project, &["-o", "history_path=versions,merge_timeout=10"]);
    let history = m.mount.join("versions");
    m.until(|| history.is_dir());
    let day = fs::read_dir(&history)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let held = fs::File::open(&day).unwrap();
    let initial = held.metadata().unwrap().mtime();
    // Git timestamps have one-second precision. Cross a tick before the edit.
    m.until(|| chrono::Local::now().timestamp() > initial);
    fs::write(m.mount.join("current/seed"), "local").unwrap();
    m.wait_for_close(&project);
    assert_eq!(held.metadata().unwrap().mtime(), initial);
    control(&project, &["sync", "--wait"], true);
    let timestamp = git(&project.remote, &["log", "-1", "--format=%ct", "main"])
        .parse::<i64>()
        .unwrap();
    assert!(timestamp > initial);
    let date = chrono::DateTime::from_timestamp(timestamp, 0)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d")
        .to_string();
    let latest = history.join(date);
    if latest == day {
        assert_eq!(held.metadata().unwrap().mtime(), timestamp);
    }
    assert_eq!(fs::metadata(latest).unwrap().mtime(), timestamp);
    drop(held);
    m.finish();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount a FUSE filesystem"]
fn checkout_expires_history_day_even_for_an_unchanged_tree() {
    use std::os::unix::fs::MetadataExt;
    let project = seeded_project();
    let publish = |seconds| {
        let repo = git2::Repository::open(&project.peer).unwrap();
        let parent = repo.head().unwrap().peel_to_commit().unwrap();
        let sig = git2::Signature::new("Peer", "peer@example.test", &git2::Time::new(seconds, 0))
            .unwrap();
        repo.commit(
            Some("HEAD"),
            &sig,
            &sig,
            "Empty commit",
            &parent.tree().unwrap(),
            &[&parent],
        )
        .unwrap();
        git(&project.peer, &["push", "origin", "HEAD:main"]);
    };
    let t = 2_000_000_000;
    publish(t);
    let mut m = Mounted::start_with_options(
        &project,
        &[
            "-o",
            "ro,history_path=versions,fetch_timeout=60,idle_fetch_timeout=60",
        ],
    );
    let history = m.mount.join("versions");
    m.until(|| history.is_dir());
    let day = fs::read_dir(history)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| fs::metadata(p).unwrap().mtime() == t)
        .unwrap();
    let held = fs::File::open(&day).unwrap();
    publish(t + 60);
    assert_eq!(held.metadata().unwrap().mtime(), t);
    control(&project, &["sync", "--wait"], true);
    assert_eq!(held.metadata().unwrap().mtime(), t + 60);
    assert_eq!(fs::metadata(&day).unwrap().mtime(), t + 60);
    assert_eq!(fs::read_dir(day).unwrap().count(), 2);
    drop(held);
    m.finish();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount a FUSE filesystem"]
fn checkout_cannot_refill_pages_from_a_replaced_file() {
    check_replaced_pages("pages");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires FUSE and git-lfs"]
fn checkout_cannot_refill_pages_from_a_replaced_lfs_object() {
    check_replaced_pages("pages.bin");
}

#[cfg(target_os = "linux")]
fn check_replaced_pages(name: &str) {
    use std::os::unix::fs::FileExt;
    let project = seeded_project();
    if name.ends_with(".bin") {
        git(&project.peer, &["lfs", "install", "--local"]);
        fs::write(
            project.peer.join(".gitattributes"),
            "*.bin filter=lfs -text\n",
        )
        .unwrap();
    }
    // Span multiple kernel reads, including a partial final page.
    let old: Vec<_> = (0..2 * 1024 * 1024 + 13).map(|i| (i % 251) as u8).collect();
    let new = vec![b'b'; old.len()];
    let peer = project.peer.join(name);
    fs::write(&peer, &old).unwrap();
    let initial = project.publish("multi-page file");
    let mut m = Mounted::start_with_options(
        &project,
        &["-o", "ro,fetch_timeout=60,idle_fetch_timeout=60"],
    );
    let path = m.mount.join("current").join(name);
    m.until(|| path.is_file());
    let stable = fs::File::open(m.mount.join("current/seed")).unwrap();
    let held = fs::File::open(&path).unwrap();
    held.sync_all().unwrap();
    let snapshot = fs::read_dir(m.mount.join("history"))
        .unwrap()
        .flat_map(|day| fs::read_dir(day.unwrap().path()).unwrap())
        .map(|entry| entry.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with(&initial[..10])
        })
        .unwrap()
        .join(name);
    let mut part = [0; 8192];
    held.read_exact_at(&mut part, 65531).unwrap();
    assert_eq!(part, old[65531..65531 + part.len()]);
    assert!(fs::read(&snapshot).unwrap() == old);
    fs::write(peer, &new).unwrap();
    project.publish("same size replacement");
    for _ in 0..2 {
        assert!(fs::read(&path).unwrap() == old);
    }
    control(&project, &["sync", "--wait"], true);
    // Try to repopulate the shared cache through the pre-checkout handle.
    // On kernels without reuse this descriptor may still read the old file.
    let mut buf = vec![0; old.len()];
    if let Err(e) = held.read_at(&mut buf, 0) {
        assert_eq!(e.raw_os_error(), Some(libc::ESTALE));
    }
    for _ in 0..2 {
        assert!(fs::read(&path).unwrap() == new);
    }
    assert!(fs::read(&snapshot).unwrap() == old);
    assert_eq!(std::io::read_to_string(stable).unwrap(), "before");
    drop(held);
    m.finish();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires the enabled GitFS FSKit extension"]
fn fskit_refreshes_replaced_files_after_the_last_reader_closes() {
    let project = seeded_project();
    let mut m = Mounted::start_with_options(
        &project,
        &["-o", "ro,fetch_timeout=60,idle_fetch_timeout=60"],
    );
    let seed = m.mount.join("current/seed");
    m.until(|| seed.is_file());
    for text in ["x", "longer than before"] {
        let reader = fs::File::open(&seed).unwrap();
        fs::write(project.peer.join("seed"), text).unwrap();
        project.publish("replace open file");
        control(&project, &["sync", "--wait"], true);
        drop(reader);
        assert_eq!(fs::read(&seed).unwrap(), text.as_bytes());
        assert_eq!(fs::metadata(&seed).unwrap().len(), text.len() as u64);
    }
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn checkout_invalidates_cached_attributes_before_sync_returns() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    for (mode, view) in [("ro", "live"), ("rw", "/")] {
        let project = seeded_project();
        let dir = project.peer.join("nested");
        fs::create_dir(&dir).unwrap();
        for item in ["same", "rename", "remove", "shorten", "kind", "mode"] {
            fs::write(dir.join(item), "before").unwrap();
        }
        project.publish("initial directory");
        let opts = format!("{mode},current_path={view},fetch_timeout=60,idle_fetch_timeout=60");
        let mut m = Mounted::start_with_options(&project, &["-o", &opts]);
        let live = m.mount.join(view.trim_start_matches('/')).join("nested");
        m.until(|| live.is_dir());
        fs::write(dir.join("same"), "AFTER!").unwrap();
        fs::write(dir.join("shorten"), "ok").unwrap();
        fs::rename(dir.join("rename"), dir.join("moved")).unwrap();
        fs::remove_file(dir.join("remove")).unwrap();
        fs::set_permissions(dir.join("mode"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_file(dir.join("kind")).unwrap();
        fs::create_dir(dir.join("kind")).unwrap();
        fs::write(dir.join("kind/child"), "new").unwrap();
        project.publish("update nested entries");
        for item in ["same", "rename", "remove", "shorten", "kind", "mode"] {
            assert_eq!(fs::read(live.join(item)).unwrap(), b"before");
        }
        assert!(!live.join("moved").exists());
        // Keep a directory descriptor across sync. fstat can hit the inode
        // cache without any new name lookup to refresh the parent.
        let parent = fs::File::open(&live).unwrap();
        let _cached = parent.metadata().unwrap();
        control(&project, &["sync", "--wait"], true);
        // FSKit reclaims a changed directory on its last close. Check a
        // fresh lookup immediately afterwards, without polling for expiry.
        #[cfg(target_os = "macos")]
        let parent = {
            drop(parent);
            fs::File::open(&live).unwrap()
        };
        let actual = parent.metadata().unwrap();
        let backing = fs::metadata(project.checkout.join("nested")).unwrap();
        assert_eq!(actual.nlink(), backing.nlink());
        assert_eq!(actual.modified().unwrap(), backing.modified().unwrap());
        assert_eq!(fs::read(live.join("same")).unwrap(), b"AFTER!");
        assert_eq!(fs::metadata(live.join("shorten")).unwrap().len(), 2);
        assert_eq!(fs::read(live.join("shorten")).unwrap(), b"ok");
        assert_eq!(fs::read(live.join("moved")).unwrap(), b"before");
        for item in ["rename", "remove"] {
            assert!(!live.join(item).try_exists().unwrap());
        }
        assert_ne!(fs::metadata(live.join("mode")).unwrap().mode() & 0o111, 0);
        assert_eq!(fs::read(live.join("kind/child")).unwrap(), b"new");
        fs::remove_dir_all(dir.join("kind")).unwrap();
        symlink("same", dir.join("kind")).unwrap();
        project.publish("replace directory with symlink");
        assert!(live.join("kind").is_dir());
        control(&project, &["sync", "--wait"], true);
        assert_eq!(
            fs::read_link(live.join("kind")).unwrap(),
            std::path::Path::new("same")
        );
        assert_eq!(fs::read(live.join("kind")).unwrap(), b"AFTER!");
        drop(parent);
        m.finish();
    }
}

// presslabs/gitfs#185 reported EFAULT while listing a directory whose child
// had an accented name. Cover the kernel's directory encoding in both views.
#[test]
#[ignore = "requires permission to mount GitFS"]
fn accented_directory_names_list_in_current_and_history() {
    let project = seeded_project();
    // Precomposed U+00ED, as most keyboards and Git hosts produce it.
    let (accented, renamed) = ("gh\u{ed}", "another gh\u{ed} folder");
    let seeded = project.peer.join("abc");
    fs::create_dir_all(seeded.join(accented)).unwrap();
    fs::create_dir(seeded.join("plain")).unwrap();
    fs::write(seeded.join(accented).join("file.txt"), "accented").unwrap();
    fs::write(seeded.join("plain/file.txt"), "plain").unwrap();
    let initial = project.publish("accented directory");
    let mut m = Mounted::start_with_options(
        &project,
        &[
            "-o",
            "merge_timeout=60,fetch_timeout=60,idle_fetch_timeout=60",
        ],
    );
    let parent = m.mount.join("current/abc");
    m.until(|| parent.is_dir());
    // Compare exact names. A lossy or renormalized entry would not match.
    let list = |dir: &std::path::Path| {
        let mut names = dir
            .read_dir()
            .unwrap()
            .map(|item| item.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        names.sort();
        names
    };
    let check = |dir: &std::path::Path, name: &str| {
        assert_eq!(list(dir), [name, "plain"]);
        assert!(dir.join(name).is_dir());
        assert_eq!(list(&dir.join(name)), ["file.txt"]);
        assert_eq!(
            fs::read(dir.join(name).join("file.txt")).unwrap(),
            b"accented"
        );
        assert_eq!(fs::read(dir.join("plain/file.txt")).unwrap(), b"plain");
    };
    let snapshot = |id: &str| {
        fs::read_dir(m.mount.join("history"))
            .unwrap()
            .flat_map(|day| fs::read_dir(day.unwrap().path()).unwrap())
            .map(|entry| entry.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .ends_with(&id[..10])
            })
            .map(|p| p.join("abc"))
    };
    check(&parent, accented);
    let old = snapshot(&initial).unwrap();
    check(&old, accented);

    fs::rename(parent.join(accented), parent.join(renamed)).unwrap();
    check(&parent, renamed);
    assert!(!parent.join(accented).try_exists().unwrap());
    control(&project, &["sync", "--wait"], true);
    let head = git(&project.remote, &["rev-parse", "main"]);
    assert_ne!(head, initial);
    assert_eq!(
        git(
            &project.remote,
            &[
                "-c",
                "core.quotePath=false",
                "ls-tree",
                "-r",
                "--name-only",
                "main",
                "abc"
            ],
        ),
        format!("abc/{renamed}/file.txt\nabc/plain/file.txt")
    );
    check(&parent, renamed);
    let new = snapshot(&head).unwrap();
    check(&new, renamed);
    assert!(!new.join(accented).try_exists().unwrap());
    check(&old, accented);
    m.finish();
}

fn seeded_project() -> Project {
    let project = Project::empty();
    fs::write(project.peer.join("seed"), "before").unwrap();
    project.publish("initial");
    project
}

fn roundtrip(project: &Project) {
    let peer = &project.peer;
    let mut m = Mounted::start(project);
    let current = m.mount.join("current");
    let history = m.mount.join("history");
    m.until(|| current.join("seed").is_file());
    let day = history.read_dir().unwrap().next().unwrap().unwrap().path();
    let snapshot = day.read_dir().unwrap().next().unwrap().unwrap().path();
    assert_eq!(fs::read(snapshot.join("seed")).unwrap(), b"before");
    assert!(fs::write(snapshot.join("seed"), "illegal").is_err());
    assert!(!current.join(".git").exists());
    fs::create_dir(current.join("new dir")).unwrap();
    use std::io::Write;
    let edited = current.join("new dir/edited");
    let mut file = fs::File::create(&edited).unwrap();
    file.write_all(b"mount").unwrap();
    let mut append = fs::OpenOptions::new().append(true).open(&edited).unwrap();
    append.write_all(b"ed").unwrap();
    drop(append);
    drop(file);
    assert_eq!(fs::read(&edited).unwrap(), b"mounted");
    m.until(|| {
        project.refresh();
        git(&project.remote, &["ls-tree", "-r", "--name-only", "main"])
            .lines()
            .any(|path| path == "new dir/edited")
    });
    project.pull(peer);
    assert_eq!(fs::read(peer.join("new dir/edited")).unwrap(), b"mounted");
    fs::write(peer.join("seed"), "after").unwrap();
    project.publish("peer edit");
    m.until(|| fs::read(current.join("seed")).as_deref().ok() == Some(b"after"));
    assert_eq!(fs::read(snapshot.join("seed")).unwrap(), b"before");
    fs::write(current.join("final"), "shutdown").unwrap();
    m.finish();
    project.refresh();
    assert_eq!(git(&project.remote, &["show", "main:final"]), "shutdown");
}

#[path = "../src/workflow.rs"]
mod workflow;
use workflow::{Project, git};

#[cfg(feature = "github-e2e")]
#[path = "mount/github.rs"]
mod github;

impl Mounted {
    fn start(project: &Project) -> Self {
        Self::start_with_options(project, &[])
    }

    fn start_with_options(project: &Project, options: &[&str]) -> Self {
        let mut cmd = Command::new(BIN);
        cmd.args(project.args()).args(options);
        let timeout = if project.upstream.is_some() {
            if let Ok(key) = std::env::var("GITFS_GITHUB_KEY") {
                cmd.arg("-o").arg(format!("ssh_key={key}"));
            }
            Duration::from_secs(90)
        } else {
            Duration::from_secs(12)
        };
        Self {
            child: cmd.spawn().unwrap(),
            mount: project.mount.clone(),
            unmounted: false,
            timeout,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.mount.join(name.strip_prefix('/').unwrap())
    }
}

impl workflow::Client for Mounted {
    type Handle = fs::File;
    fn open(&mut self, path: &str, flags: i32) -> std::io::Result<fs::File> {
        fs::OpenOptions::new()
            .read(flags & libc::O_ACCMODE != libc::O_WRONLY)
            .write(flags & libc::O_ACCMODE != libc::O_RDONLY)
            .create_new(flags & libc::O_CREAT != 0)
            .open(self.path(path))
    }
    fn write(&mut self, file: &fs::File, offset: u64, data: &[u8]) {
        use std::os::unix::fs::FileExt;
        file.write_all_at(data, offset).unwrap();
        file.sync_all().unwrap();
    }
    fn read(&mut self, file: &fs::File) -> Vec<u8> {
        use std::os::unix::fs::FileExt;
        let mut buf = vec![0; 4096];
        let n = file.read_at(&mut buf, 0).unwrap();
        buf.truncate(n);
        buf
    }
    fn close(&mut self, file: fs::File) {
        drop(file);
    }
    fn rename(&mut self, from: &str, to: &str) {
        fs::rename(self.path(from), self.path(to)).unwrap();
    }
    fn unlink(&mut self, path: &str) {
        fs::remove_file(self.path(path)).unwrap();
    }
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn mounted_merge_and_locked_dependency_build() {
    merge_and_build(&Project::new());
}

fn merge_and_build(project: &Project) {
    let mut m = Mounted::start(project);
    m.until(|| project.mount.join("current/Cargo.toml").is_file());
    project.exercise(&mut m);
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS and the git-lfs tool"]
fn mounted_lfs_roundtrip() {
    use std::os::unix::fs::FileExt;
    let project = Project::empty();
    let peer = &project.peer;
    git(peer, &["lfs", "install", "--local"]);
    fs::write(
        peer.join(".gitattributes"),
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    let original = vec![0xab; 2 * 1024 * 1024];
    fs::write(peer.join("asset.bin"), &original).unwrap();
    let initial = project.publish("add LFS asset");
    let mut m = Mounted::start(&project);
    let path = m.mount.join("current/asset.bin");
    m.until(|| path.is_file());
    assert_eq!(fs::metadata(&path).unwrap().len(), original.len() as u64);
    let day = m
        .mount
        .join("history")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let snapshot = day
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("asset.bin");
    assert_eq!(
        fs::metadata(&snapshot).unwrap().len(),
        original.len() as u64
    );
    assert_eq!(fs::read(&snapshot).unwrap(), original);
    assert_eq!(fs::read(&path).unwrap(), original);
    let mut edited = original.clone();
    edited[123..126].copy_from_slice(b"new");
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .write_all_at(b"new", 123)
        .unwrap();
    m.until(|| git(&project.remote, &["rev-parse", "main"]) != initial);
    let pointer = git(&project.remote, &["show", "main:asset.bin"]);
    assert!(pointer.starts_with("version https://git-lfs.github.com/spec/v1\noid sha256:"));
    assert!(pointer.ends_with("size 2097152"));
    project.pull(peer);
    assert_eq!(fs::read(peer.join("asset.bin")).unwrap(), edited);
    fs::write(peer.join("asset.bin"), b"from peer").unwrap();
    project.publish("replace LFS payload");
    m.until(|| fs::read(&path).as_deref().ok() == Some(b"from peer"));
    assert_eq!(fs::read(&snapshot).unwrap(), original);
    m.finish();
    // A persistent checkout must also serve cached bytes with fetching disabled.
    let mut m = Mounted::start_with_options(&project, &["-o", "lfs_auto_fetch=false"]);
    m.until(|| path.is_file());
    assert_eq!(fs::read(&path).unwrap(), b"from peer");
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS and the git-lfs tool"]
fn mounted_lfs_retries_a_disconnected_batch_endpoint() {
    let project = Project::empty();
    let peer = &project.peer;
    git(peer, &["lfs", "install", "--local"]);
    fs::write(
        peer.join(".gitattributes"),
        "*.bin filter=lfs diff=lfs merge=lfs -text\n",
    )
    .unwrap();
    fs::write(peer.join("asset.bin"), b"from peer").unwrap();
    project.publish("add LFS asset");
    let mut m = Mounted::start_with_options(
        &project,
        &[
            "-o",
            "fallback_url=https://backup.invalid/project.git,merge_timeout=60,fetch_timeout=60,idle_fetch_timeout=60",
        ],
    );
    let path = m.mount.join("current/asset.bin");
    m.until(|| path.is_file());
    // Keep origin's Git transport up. Only its LFS batch API is unreachable.
    let checkout = &project.checkout;
    let local = url::Url::from_file_path(&project.remote).unwrap();
    git(
        checkout,
        &[
            "config",
            &format!("url.{local}.insteadOf"),
            "https://backup.invalid/project.git",
        ],
    );
    git(
        checkout,
        &[
            "config",
            "remote.origin.lfsurl",
            "https://127.0.0.1:1/unreachable",
        ],
    );
    git(checkout, &["config", "lfs.transfer.maxretries", "1"]);
    assert_eq!(fs::read(&path).unwrap(), b"from peer");
    fs::write(&path, b"from mount").unwrap();
    m.wait_for_close(&project);
    control(&project, &["sync", "--wait"], true);
    let status = control(&project, &["status"], true);
    assert!(status.contains("confirmed via fallback HTTPS"), "{status}");
    assert!(!status.contains("127.0.0.1"));
    project.pull(peer);
    assert_eq!(fs::read(peer.join("asset.bin")).unwrap(), b"from mount");
    assert_eq!(git(checkout, &["remote"]), "origin");
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS and the git-lfs tool"]
fn mounted_lfs_retries_before_publishing_git_ref() {
    use sha2::{Digest, Sha256};
    let project = seeded_project();
    let before = git(&project.remote, &["rev-parse", "main"]);
    let mut m = Mounted::start_with_options(&project, &["-o", "lfs_size_threshold=0.25"]);
    let root = m.mount.join("current");
    m.until(|| root.join("seed").is_file());
    // Fail only the LFS endpoint. Git fetch and push remain available.
    git(
        &project.checkout,
        &["config", "lfs.url", "http://127.0.0.1:1/unreachable"],
    );
    git(
        &project.checkout,
        &["config", "lfs.transfer.maxretries", "1"],
    );
    let data = vec![42u8; 256 * 1024];
    fs::write(root.join("threshold.dat"), &data).unwrap();
    m.until(|| git(&project.checkout, &["rev-parse", "HEAD"]) != before);
    let failed = control(&project, &["sync", "--wait"], false);
    assert!(
        failed.contains("Git LFS upload failed") && failed.contains("retry in"),
        "{failed}"
    );
    let status = control(&project, &["status"], true);
    assert!(
        status.contains("Last error: Git LFS upload failed") && !status.contains("127.0.0.1"),
        "{status}"
    );
    assert_eq!(git(&project.remote, &["rev-parse", "main"]), before);
    let id = format!("{:x}", Sha256::digest(&data));
    assert_eq!(
        git(&project.checkout, &["show", "HEAD:threshold.dat"]),
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{id}\nsize 262144")
    );
    assert_eq!(fs::read(root.join("threshold.dat")).unwrap(), data);
    git(&project.checkout, &["config", "--unset", "lfs.url"]);
    m.until(|| git(&project.remote, &["rev-parse", "main"]) != before);
    assert_eq!(
        fs::read(
            project
                .remote
                .join("lfs/objects")
                .join(&id[..2])
                .join(&id[2..4])
                .join(&id)
        )
        .unwrap(),
        data
    );
    m.finish();
}

fn control(project: &Project, args: &[&str], success: bool) -> String {
    let output = Command::new(BIN)
        .args(args)
        .arg(&project.mount)
        .output()
        .unwrap();
    assert_eq!(output.status.success(), success, "{output:?}");
    String::from_utf8(if success {
        output.stdout
    } else {
        output.stderr
    })
    .unwrap()
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn status_observes_fetch_during_writes_and_sync_waits_for_push() {
    use std::io::Write;
    let project = seeded_project();
    let mut m =
        Mounted::start_with_options(&project, &["-o", "merge_timeout=60,idle_fetch_timeout=60"]);
    let current = m.mount.join("current");
    let seed = current.join("seed");
    m.until(|| seed.is_file());
    let mut file = fs::File::create(current.join("local")).unwrap();
    file.write_all(b"first").unwrap();
    fs::write(project.peer.join("seed"), b"peer").unwrap();
    project.publish("peer change");
    let incoming = git(&project.remote, &["rev-parse", "main"]);
    m.until(|| {
        file.write_all(b".").unwrap();
        control(&project, &["status"], true).contains(&incoming)
    });
    let status = Command::new(BIN)
        .current_dir(&current)
        .arg("status")
        .output()
        .unwrap();
    assert!(status.status.success());
    let status = String::from_utf8(status.stdout).unwrap();
    for field in ["Pending paths: 1", "Open writers: 1", "1 behind"] {
        assert!(status.contains(field), "{status}");
    }
    assert!(control(&project, &["sync", "--wait"], false).contains("close writable files"));
    assert_eq!(fs::read(&seed).unwrap(), b"before");
    assert_eq!(git(&project.remote, &["rev-parse", "main"]), incoming);
    drop(file);
    m.wait_for_close(&project);
    assert_eq!(
        control(&project, &["sync", "--wait"], true).trim(),
        "synchronized"
    );
    assert_eq!(fs::read(&seed).unwrap(), b"peer");
    let tip = git(&project.remote, &["rev-parse", "main"]);
    assert_eq!(git(&project.remote, &["show", "main:seed"]), "peer");
    assert_eq!(
        git(&project.remote, &["show", "main:local"]),
        fs::read_to_string(current.join("local")).unwrap()
    );
    let status = control(&project, &["status"], true);
    for field in [
        "Pending paths: 0",
        "0 ahead, 0 behind",
        &format!("Last push: {tip}"),
    ] {
        assert!(status.contains(field), "{status}");
    }
    m.finish();
    assert!(control(&project, &["status"], false).contains("no GitFS control socket"));
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn sync_reports_a_background_conflict_once_and_status_keeps_the_merge_id() {
    let project = seeded_project();
    let mut m = Mounted::start_with_options(&project, &["-o", "merge_timeout=0.1"]);
    let file = m.mount.join("current/seed");
    m.until(|| file.is_file());
    let mut writer = fs::File::create(&file).unwrap();
    std::io::Write::write_all(&mut writer, b"local").unwrap();
    fs::write(project.peer.join("seed"), b"peer").unwrap();
    project.publish("change the same line");
    drop(writer);
    m.until(|| git(&project.remote, &["show", "main:seed"]) == "local");
    let head = git(&project.remote, &["rev-parse", "main"]);
    let marker = format!("Last conflicting merge: {head}");
    assert!(control(&project, &["status"], true).contains(&marker));
    let message = control(&project, &["sync", "--wait"], true);
    assert_eq!(
        message.trim(),
        format!("synchronized\nConflicts resolved: 1\n{marker}")
    );
    assert_eq!(
        control(&project, &["sync", "--wait"], true).trim(),
        "synchronized"
    );
    assert!(control(&project, &["status"], true).contains(&marker));
    assert_eq!(git(&project.remote, &["show", "main^2:seed"]), "peer");
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn explicit_sync_reports_failure_and_can_retry_offline_commit() {
    let project = seeded_project();
    let mut m = Mounted::start_with_options(
        &project,
        &[
            "-o",
            "merge_timeout=60,fetch_timeout=60,idle_fetch_timeout=60",
        ],
    );
    let seed = m.mount.join("current/seed");
    m.until(|| seed.is_file());
    let backup = project.remote.with_extension("offline");
    fs::rename(&project.remote, &backup).unwrap();
    fs::write(&seed, b"saved offline").unwrap();
    m.wait_for_close(&project);
    let error = control(&project, &["sync", "--wait"], false);
    assert!(
        error.contains("fetch failed") && error.contains("retry in"),
        "{error}"
    );
    assert!(control(&project, &["status"], true).contains("Last error: fetch failed"));
    assert_eq!(
        git(&project.checkout, &["show", "HEAD:seed"]),
        "saved offline"
    );
    assert_eq!(git(&backup, &["show", "main:seed"]), "before");
    let status = control(&project, &["status"], true);
    assert!(
        status.contains("1 ahead") && !status.contains("Retry: none"),
        "{status}"
    );
    fs::rename(backup, &project.remote).unwrap();
    assert_eq!(control(&project, &["sync"], true).trim(), "sync requested");
    m.until(|| git(&project.remote, &["show", "main:seed"]) == "saved offline");
    fs::write(project.peer.join("extra"), b"external").unwrap();
    project.pull(&project.peer);
    project.publish("extra");
    control(&project, &["sync", "--wait"], true);
    assert!(control(&project, &["status"], true).contains("Last error: none"));
    assert_eq!(
        fs::read(m.mount.join("current/extra")).unwrap(),
        b"external"
    );
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn shallow_mount_pushes_and_remounts_after_upstream_advances() {
    let project = seeded_project();
    fs::write(project.peer.join("seed"), "two").unwrap();
    let boundary = project.publish("second");
    let opts = ["-o", "depth=1,merge_timeout=60"];
    let mut m = Mounted::start_with_options(&project, &opts);
    let current = m.mount.join("current");
    let history = m.mount.join("history");
    m.until(|| current.join("seed").is_file());
    let snapshots: Vec<_> = history
        .read_dir()
        .unwrap()
        .flat_map(|day| day.unwrap().path().read_dir().unwrap())
        .collect();
    assert_eq!(snapshots.len(), 1);
    let snapshot = snapshots.into_iter().next().unwrap().unwrap().path();
    assert!(
        snapshot
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with(&boundary[..10])
    );
    fs::write(current.join("local"), "saved").unwrap();
    fs::write(project.peer.join("seed"), "three").unwrap();
    project.publish("third");
    m.wait_for_close(&project);
    control(&project, &["sync", "--wait"], true);
    assert_eq!(git(&project.remote, &["show", "main:local"]), "saved");
    assert_eq!(fs::read(current.join("seed")).unwrap(), b"three");
    assert_eq!(fs::read(snapshot.join("seed")).unwrap(), b"two");
    m.finish();
    project.pull(&project.peer);
    fs::write(project.peer.join("seed"), "four").unwrap();
    project.publish("fourth");
    let mut m = Mounted::start_with_options(&project, &opts);
    m.until(|| current.join("seed").is_file());
    assert_eq!(fs::read(current.join("seed")).unwrap(), b"four");
    assert_eq!(fs::read(snapshot.join("seed")).unwrap(), b"two");
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn automatic_cache_reuses_the_same_checkout_across_mounts() {
    let project = seeded_project();
    let cache = project.mount.parent().unwrap().join("xdg");
    let start = || {
        let child = Command::new(BIN)
            .env("XDG_CACHE_HOME", &cache)
            .arg(&project.remote)
            .arg(&project.mount)
            .args([
                "-o",
                "foreground=true,allow_root=false,cache=true,depth=1,sentry_dsn=",
            ])
            .spawn()
            .unwrap();
        Mounted {
            child,
            mount: project.mount.clone(),
            unmounted: false,
            timeout: Duration::from_secs(12),
        }
    };
    let mut m = start();
    let seed = m.mount.join("current/seed");
    m.until(|| seed.is_file());
    let path = cache
        .join("gitfs")
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let status = control(&project, &["status"], true);
    assert!(
        status.contains("Checkout: persistent") && status.contains(&path.display().to_string())
    );
    m.finish();
    fs::write(path.join(".git/cache-test"), b"marker").unwrap();
    fs::write(project.peer.join("seed"), "new").unwrap();
    project.publish("next");
    let mut m = start();
    m.until(|| seed.is_file());
    assert_eq!(fs::read(seed).unwrap(), b"new");
    assert_eq!(fs::read(path.join(".git/cache-test")).unwrap(), b"marker");
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn writable_search_sees_local_changes_before_and_after_sync() {
    check_writable_search("search_index=.,merge_timeout=60");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount GitFS"]
fn writable_search_supports_explicit_xattrs() {
    check_writable_search("search_index=.,search_transport=xattr,merge_timeout=60");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount GitFS"]
fn ioctl_fallback_keeps_the_hint_on_unindexed_mounts() {
    let project = seeded_project();
    let mut m = Mounted::start(&project);
    let dir = m.mount.join("current");
    m.until(|| dir.is_dir());
    let out = Command::new(BIN)
        .arg("search")
        .arg(&dir)
        .arg("seed")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("search_index"),
        "{out:?}"
    );
    m.finish();
}

fn check_writable_search(options: &str) {
    use std::io::Write;
    let project = seeded_project();
    let mut m = Mounted::start_with_options(&project, &["-o", options]);
    let dir = m.mount.join("current");
    let seed = dir.join("seed");
    m.until(|| seed.is_file());
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        // A write can be the very first operation to trigger GETXATTR.
        fs::write(&seed, "before").unwrap();
        let file = fs::File::open(&dir).unwrap();
        let mut buf = [0u8; 64];
        let n = unsafe {
            libc::fgetxattr(
                file.as_raw_fd(),
                c"user.gitfs.search.before".as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if options.contains("search_transport=xattr") {
            assert!(n >= 0, "{}", std::io::Error::last_os_error());
            assert_eq!(&buf[..n as usize], br#"["seed"]"#);
        } else {
            assert_eq!(n, -1);
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::EOPNOTSUPP)
            );
        }
    }
    let search = |q: &str| {
        let out = Command::new(BIN)
            .arg("search")
            .arg(&dir)
            .arg(q)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Vec<String>>(&out.stdout).unwrap()
    };
    assert_eq!(search("before"), ["seed"]);
    assert!(search("decision").is_empty());
    // Linux may probe security.capability for both truncate and write.
    // Both transports must still reach the index after those probes.
    fs::write(&seed, "replacement").unwrap();
    assert!(search("before").is_empty());
    assert_eq!(search("replacement"), ["seed"]);
    let draft = dir.join("draft");
    let mut writer = fs::File::create(&draft).unwrap();
    writer.write_all(b"new decision").unwrap();
    assert_eq!(search("decision"), ["draft"]);
    drop(writer);
    fs::rename(draft, &seed).unwrap();
    assert!(search("replacement").is_empty());
    assert!(search("before").is_empty());
    assert_eq!(search("decision"), ["seed"]);
    m.wait_for_close(&project);
    control(&project, &["sync", "--wait"], true);
    assert_eq!(search("decision"), ["seed"]);
    fs::remove_file(seed).unwrap();
    assert!(search("decision").is_empty());
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn search_tracks_peer_changes_through_a_read_only_mount() {
    let project = seeded_project();
    let dir = project.peer.join("notes");
    fs::create_dir(&dir).unwrap();
    for name in ["one", "two", "three"] {
        fs::write(dir.join(name), "red apple").unwrap();
    }
    project.publish("seed index");
    let mut m = Mounted::start_with_options(
        &project,
        &[
            "-o",
            "ro,search_index=notes,fetch_timeout=60,idle_fetch_timeout=60",
        ],
    );
    let notes = m.mount.join("current/notes");
    m.until(|| notes.is_dir());
    let search = |path: &std::path::Path, q: &str, success: bool| {
        let out = Command::new(BIN)
            .arg("search")
            .arg(path)
            .arg(q)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    search(&m.mount.join("current"), "red", false);
    assert_eq!(search(&notes, "red", true), "[\"one\",\"three\",\"two\"]\n");
    fs::rename(dir.join("two"), dir.join("moved")).unwrap();
    fs::remove_file(dir.join("one")).unwrap();
    fs::write(dir.join("three"), "red grape").unwrap();
    fs::write(dir.join("four"), "apple").unwrap();
    project.publish("edit, rename, delete and add");
    control(&project, &["sync", "--wait"], true);
    assert_eq!(search(&notes, "apple", true), "[\"four\",\"moved\"]\n");
    assert_eq!(search(&notes, "grape", true), "[\"three\"]\n");
    assert_eq!(search(&notes, "Apple", true), "[]\n");
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn resident_search_handles_large_answers_and_checkout() {
    check_resident_search("ro,search_index=notes,fetch_timeout=60,idle_fetch_timeout=60");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount GitFS"]
fn ioctl_search_handles_large_answers_and_checkout() {
    check_resident_search(
        "search_transport=ioctl,search_index=notes,fetch_timeout=60,idle_fetch_timeout=60",
    );
}

fn check_resident_search(options: &str) {
    use std::{
        io::{BufRead, BufReader, Write},
        process::Stdio,
    };
    let project = seeded_project();
    let dir = project.peer.join("notes");
    fs::create_dir(&dir).unwrap();
    let names: Vec<_> = (0..400).map(|id| format!("case-{id:04}.md")).collect();
    for name in &names {
        fs::write(dir.join(name), "common").unwrap();
    }
    project.publish("seed large answers");
    let mut m = Mounted::start_with_options(
        &project,
        &[
            "-o",
            #[cfg(target_os = "linux")]
            "singlethread",
            #[cfg(target_os = "linux")]
            "-o",
            options,
        ],
    );
    let notes = m.mount.join("current/notes");
    m.until(|| notes.is_dir());
    let mut client = Command::new(BIN)
        .args(["search", "--stdin"])
        .arg(&notes)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = client.stdin.take().unwrap();
    let mut answers = BufReader::new(client.stdout.take().unwrap());
    let mut check = |query: &str, expected: &[String]| {
        writeln!(input, "{query}").unwrap();
        let mut line = String::new();
        assert_ne!(answers.read_line(&mut line).unwrap(), 0);
        assert_eq!(
            serde_json::from_str::<Vec<String>>(&line).unwrap(),
            expected
        );
    };
    check("common", &names);
    check("common", &names);
    for _ in 0..10 {
        check("unique", &[]);
    }
    check("common", &names);
    check(&"a".repeat(237), &[]);
    check("unique", &[]);
    fs::write(dir.join(&names[0]), "unique").unwrap();
    project.publish("same-size edit");
    control(&project, &["sync", "--wait"], true);
    check("unique\r", &names[..1]);
    check("common", &names[1..]);
    fs::rename(dir.join(&names[0]), dir.join("moved")).unwrap();
    project.publish("rename");
    control(&project, &["sync", "--wait"], true);
    check("unique", &["moved".to_owned()]);
    drop(input);
    assert!(client.wait().unwrap().success());
    m.finish();
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires permission to mount a FUSE filesystem"]
fn concurrent_searches_see_complete_checkouts() {
    use std::{ffi::CString, os::fd::AsRawFd, sync::mpsc};
    let project = seeded_project();
    let dir = project.peer.join("notes");
    fs::create_dir(&dir).unwrap();
    let names = ["left", "right\"\n"];
    let publish = |active: usize| {
        for (i, name) in names.iter().enumerate() {
            fs::write(dir.join(name), if i == active { "yes" } else { "off" }).unwrap();
        }
        project.publish("switch matching file")
    };
    publish(0);
    let mut m = Mounted::start_with_options(
        &project,
        &[
            "-o",
            "ro,search_index=notes,fetch_timeout=60,idle_fetch_timeout=60",
        ],
    );
    let notes = m.mount.join("current/notes");
    m.until(|| notes.is_dir());
    let attr = CString::new("user.gitfs.search.yes").unwrap();
    let answers = names.map(|n| serde_json::to_vec(&[n]).unwrap());
    // Each reader holds one directory open across all of the checkouts.
    // While sync is in flight either complete generation is valid.
    let read = |file: &fs::File| {
        let mut buf = [0u8; 128];
        let n = unsafe {
            libc::fgetxattr(
                file.as_raw_fd(),
                attr.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        assert!(n >= 0, "{}", std::io::Error::last_os_error());
        answers
            .iter()
            .position(|v| v == &buf[..n as usize])
            .expect("mixed checkout")
    };
    thread::scope(|scope| {
        let mut agents = Vec::new();
        for _ in 0..4 {
            let file = fs::File::open(&notes).unwrap();
            let (send, commands) = mpsc::channel::<usize>();
            let (ack, done) = mpsc::channel();
            let read = &read;
            scope.spawn(move || {
                loop {
                    match commands.try_recv() {
                        Ok(expected) => {
                            assert_eq!(read(&file), expected);
                            ack.send(()).unwrap();
                        }
                        Err(mpsc::TryRecvError::Disconnected) => break,
                        Err(mpsc::TryRecvError::Empty) => {
                            read(&file);
                            thread::sleep(Duration::from_micros(250));
                        }
                    }
                }
            });
            agents.push((send, done));
        }
        for i in 0..=8 {
            if i > 0 {
                let id = publish(i % 2);
                control(&project, &["sync", "--wait"], true);
                assert_eq!(git(&project.checkout, &["rev-parse", "HEAD"]), id);
            }
            for (send, _) in &agents {
                send.send(i % 2).unwrap();
            }
            for (_, done) in &agents {
                done.recv_timeout(Duration::from_secs(5)).unwrap();
            }
        }
    });
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn mounted_fallback_reports_delivery_and_returns_to_origin() {
    let project = seeded_project();
    let mut m = Mounted::start_with_options(
        &project,
        &[
            "-o",
            "fallback_url=https://backup.invalid/project.git,merge_timeout=60,fetch_timeout=60,idle_fetch_timeout=60",
        ],
    );
    let current = m.mount.join("current");
    m.until(|| current.join("seed").is_file());
    let checkout = &project.checkout;
    let local = url::Url::from_file_path(&project.remote).unwrap();
    git(
        checkout,
        &[
            "config",
            &format!("url.{local}.insteadOf"),
            "https://backup.invalid/project.git",
        ],
    );
    git(
        checkout,
        &[
            "remote",
            "set-url",
            "origin",
            "ssh://git@127.0.0.1:1/unreachable",
        ],
    );
    for (file, via) in [("first", "fallback HTTPS"), ("second", "origin")] {
        fs::write(current.join(file), file).unwrap();
        m.wait_for_close(&project);
        control(&project, &["sync", "--wait"], true);
        let status = control(&project, &["status"], true);
        let head = git(&project.remote, &["rev-parse", "main"]);
        assert!(
            status.contains(&format!("Last push: {head} (confirmed via {via})")),
            "{status}"
        );
        assert!(!status.contains("backup.invalid") && !status.contains("unreachable"));
        assert_eq!(
            git(&project.remote, &["show", &format!("main:{file}")]),
            file
        );
        if file == "first" {
            git(
                checkout,
                &[
                    "remote",
                    "set-url",
                    "origin",
                    project.remote.to_str().unwrap(),
                ],
            );
        }
    }
    m.finish();
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn mounted_branches_are_independent_sibling_directories() {
    let project = seeded_project();
    let peer = &project.peer;
    git(peer, &["checkout", "-b", "feature/login"]);
    fs::write(peer.join("seed"), "login").unwrap();
    git(peer, &["commit", "-am", "login"]);
    git(peer, &["push", "origin", "feature/login"]);
    git(peer, &["checkout", "main"]);
    let mut args = project.args();
    let branch = args.iter().position(|arg| arg == "branch=main").unwrap();
    args[branch] = "branches=main:feature/login".into();
    let mut m = Mounted {
        child: Command::new(BIN).args(args).spawn().unwrap(),
        mount: project.mount.clone(),
        unmounted: false,
        timeout: Duration::from_secs(12),
    };
    let main = m.mount.join("main/current");
    let login = m.mount.join("feature%2Flogin/current");
    m.until(|| login.join("seed").is_file());
    let mut names: Vec<_> = fs::read_dir(&m.mount)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["feature%2Flogin", "main"]);
    assert!(!m.mount.join("feature").exists());
    assert!(fs::create_dir(m.mount.join("other")).is_err());
    assert_eq!(fs::read(main.join("seed")).unwrap(), b"before");
    assert_eq!(fs::read(login.join("seed")).unwrap(), b"login");
    let published = git(&project.remote, &["rev-parse", "main"]);
    fs::write(login.join("seed"), "edited").unwrap();
    fs::write(login.join("only-login"), "new").unwrap();
    assert_eq!(fs::read(main.join("seed")).unwrap(), b"before");
    assert!(!main.join("only-login").exists());
    let moved = fs::rename(login.join("only-login"), main.join("only-login")).unwrap_err();
    assert_eq!(moved.raw_os_error(), Some(libc::EXDEV));
    m.until(|| {
        git(
            &project.remote,
            &["ls-tree", "--name-only", "feature/login"],
        )
        .lines()
        .any(|path| path == "only-login")
    });
    assert_eq!(
        git(&project.remote, &["show", "feature/login:seed"]),
        "edited"
    );
    assert_eq!(git(&project.remote, &["rev-parse", "main"]), published);
    fs::write(peer.join("seed"), "after").unwrap();
    project.publish("peer edit");
    m.until(|| fs::read(main.join("seed")).as_deref().ok() == Some(b"after"));
    assert_eq!(fs::read(login.join("seed")).unwrap(), b"edited");
    let history = m.mount.join("feature%2Flogin/history");
    assert!(history.read_dir().unwrap().next().is_some());
    m.until(|| {
        control(&project, &["status"], true)
            .lines()
            .filter(|line| *line == "Open writers: 0")
            .count()
            == 2
    });
    assert_eq!(control(&project, &["sync"], true).trim(), "sync requested");
    control(&project, &["sync", "--wait"], true);
    let status = control(&project, &["status"], true);
    assert!(
        status.contains("Branch: main\n") && status.contains("Branch: feature/login\n"),
        "{status}"
    );
    fs::write(main.join("final"), "shutdown").unwrap();
    fs::write(login.join("final"), "login shutdown").unwrap();
    m.finish();
    assert_eq!(git(&project.remote, &["show", "main:final"]), "shutdown");
    assert_eq!(
        git(&project.remote, &["show", "feature/login:final"]),
        "login shutdown"
    );
}

// An invalid ignore pattern stops startup after the clone, before any mount.
fn failed_startup(options: &str) -> String {
    let project = seeded_project();
    let mut args = project.args();
    args[0] = format!("file://{}", project.remote.display());
    let out = Command::new(BIN)
        .args(args)
        .args(["-o", "hard_ignore=["])
        .args(["-o", options])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!stderr.contains("remote.git"), "{stderr}");
    assert!(!stderr.contains("Mounted at"), "{stderr}");
    let error = stderr.lines().last().unwrap();
    assert!(
        error.starts_with("gitfs: filesystem initialization failed"),
        "{stderr}"
    );
    stderr
}

#[test]
fn progress_reports_clone_phases_and_keeps_the_startup_error_visible() {
    // Cover the libgit2 transfer and the shallow clone made by Git.
    for options in ["progress=true", "progress=true,depth=1"] {
        let stderr = failed_startup(options);
        let lines: Vec<_> = stderr.lines().collect();
        let position = |line: &str| {
            lines
                .iter()
                .position(|l| *l == line)
                .unwrap_or_else(|| panic!("missing {line:?} with {options}: {stderr}"))
        };
        let fetched = position("gitfs: Fetching objects 100% (3/3)");
        let checked_out = position("gitfs: Checking out files 100% (1/1)");
        let indexing = position("gitfs: Indexing history");
        assert!(fetched < checked_out && checked_out < indexing, "{stderr}");
        assert_eq!(indexing, lines.len() - 2, "{stderr}");
    }
}

#[test]
fn scripted_mounts_print_no_progress() {
    // Without a terminal on stderr, only an explicit option enables progress.
    for options in ["progress=auto", "progress=false", "depth=1"] {
        let stderr = failed_startup(options);
        assert_eq!(stderr.lines().count(), 1, "{options}: {stderr}");
    }
}

#[test]
#[ignore = "requires permission to mount GitFS"]
fn progress_reports_readiness_only_for_a_usable_mount() {
    use std::io::{BufRead, BufReader};
    for options in ["progress=true", "progress=true,depth=1"] {
        let project = seeded_project();
        let mut child = Command::new(BIN)
            .args(project.args())
            .args(["-o", options])
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Read on another thread so a missing report fails instead of hanging.
        let stderr = BufReader::new(child.stderr.take().unwrap());
        let (tx, output) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for line in stderr.lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        let m = Mounted {
            child,
            mount: project.mount.clone(),
            unmounted: false,
            timeout: Duration::from_secs(12),
        };
        let seed = m.mount.join("current/seed");
        let ready = format!(
            "gitfs: Mounted at {}",
            m.mount.canonicalize().unwrap().display()
        );
        let mut seen = Vec::new();
        while seen.last() != Some(&ready) {
            let line = output
                .recv_timeout(m.timeout)
                .unwrap_or_else(|_| panic!("no readiness report with {options}: {seen:?}"));
            if line == ready {
                // No polling. The branch must be readable as soon as it is announced.
                assert_eq!(fs::read(&seed).unwrap(), b"before");
            } else {
                assert!(!line.contains("Mounted at"), "{line}");
            }
            seen.push(line);
        }
        let position = |line: &str| {
            seen.iter()
                .position(|l| l == line)
                .unwrap_or_else(|| panic!("missing {line:?} with {options}: {seen:?}"))
        };
        assert!(
            position("gitfs: Checking out files 100% (1/1)")
                < position("gitfs: Starting the filesystem")
        );
        assert_eq!(position(&ready), seen.len() - 1, "{seen:?}");
        m.finish();
    }
}
