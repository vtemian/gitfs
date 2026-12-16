//! Linux, std only. Build with rustc --edition 2021 -O benchmarks/fuse.rs.
mod transport;
mod visibility;
mod wordpress;
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};
fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim_end().into()
}
fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}
fn contents(i: usize, rev: usize) -> Vec<u8> {
    let mut data = format!("# Component {i}\n\nRevision {rev}\n").into_bytes();
    let mut x = (i + rev * 17239 + 17) as u64;
    while data.len() < 4096 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        writeln!(&mut data, "- check {} for feature {:x}", x % 1000, x >> 42).unwrap();
    }
    data.truncate(4096);
    data
}
fn block() -> Vec<u8> {
    let mut x = 37u32;
    (0..4194304)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}
fn doc(i: usize) -> String {
    format!("docs/{:03}/part-{i:05}.md", i / 64)
}
fn fixture(root: &Path, files: usize, commits: usize) {
    fs::create_dir(root).unwrap();
    git(root, &["init", "-q", "-b", "main"]);
    fs::write(root.join("asset.bin"), block()).unwrap();
    for i in 0..files {
        let dest = root.join(doc(i));
        if i % 64 == 0 {
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
        }
        fs::write(dest, contents(i, 0)).unwrap();
    }
    for rev in 0..commits {
        let stamp = format!("{} +0000", 1704103200 + rev * 21600);
        env::set_var("GIT_AUTHOR_DATE", &stamp);
        env::set_var("GIT_COMMITTER_DATE", &stamp);
        let i = rev * 31 % files;
        for j in i..i + 3 {
            fs::write(root.join(doc(j % files)), contents(j % files, rev)).unwrap();
        }
        fs::write(
            root.join("README.md"),
            format!("Release notes, revision {rev}\n"),
        )
        .unwrap();
        if rev == 0 {
            git(root, &["add", "."]);
        } else {
            git(
                root,
                &[
                    "add",
                    "README.md",
                    &doc(i),
                    &doc((i + 1) % files),
                    &doc((i + 2) % files),
                ],
            );
        }
        git(
            root,
            &[
                "commit",
                "-qm",
                &format!("Revise component {i} and update release notes"),
            ],
        );
    }
    env::remove_var("GIT_AUTHOR_DATE");
    env::remove_var("GIT_COMMITTER_DATE");
    git(root, &["gc", "--quiet"]);
}
fn timed(f: impl FnOnce()) -> f64 {
    let t = Instant::now();
    f();
    t.elapsed().as_secs_f64() * 1000.
}
fn pause() {
    thread::sleep(Duration::from_millis(2))
}
struct Mount(Child, PathBuf);
impl Drop for Mount {
    fn drop(&mut self) {
        if self.0.try_wait().unwrap().is_none() {
            let _ = Command::new("fusermount3").arg("-u").arg(&self.1).output();
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
fn mounted(p: &Path) -> bool {
    fs::read_to_string("/proc/self/mountinfo")
        .unwrap()
        .lines()
        .any(|line| line.split_whitespace().nth(4) == Some(path(p)) && line.contains(" - fuse"))
}
fn procfile(pid: u32, file: &str) -> String {
    fs::read_to_string(format!("/proc/{pid}/{file}")).unwrap()
}
fn cpu_ms(pid: u32) -> f64 {
    let s = procfile(pid, "stat");
    let fields: Vec<_> = s.rsplit_once(") ").unwrap().1.split_whitespace().collect();
    (fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()) as f64 * 10.
}
fn mem(pid: u32, key: &str) -> f64 {
    procfile(pid, "status")
        .lines()
        .find(|l| l.starts_with(key))
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<f64>()
        .unwrap()
        / 1024.
}
fn idle_ns(pid: u32) -> u64 {
    fs::read_dir(format!("/proc/{pid}/task"))
        .unwrap()
        .filter_map(|t| {
            let s = fs::read_to_string(t.ok()?.path().join("schedstat")).ok()?;
            s.split_whitespace().next()?.parse::<u64>().ok()
        })
        .sum()
}
fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    n.sort();
    n
}
// Limit each sequential request to one FUSE block. Speculative reads can
// race the legacy lseek/read pair on a shared handle.
fn open_asset(cur: &Path) -> File {
    open_read(&cur.join("asset.bin"))
}
fn open_read(p: &Path) -> File {
    use std::os::fd::AsRawFd;
    extern "C" {
        fn posix_fadvise(fd: i32, offset: i64, len: i64, advice: i32) -> i32;
    }
    let file = File::open(p).unwrap();
    // POSIX_FADV_RANDOM on Linux, for both access patterns.
    assert_eq!(unsafe { posix_fadvise(file.as_raw_fd(), 0, 0, 1) }, 0);
    file
}
fn readers(cur: &Path, data: &[u8], id: usize) {
    let f = open_asset(cur);
    for i in 0..256 {
        let off = ((i * 317 + id * 197) % 1024) * 4096;
        let mut buf = [0; 4096];
        f.read_exact_at(&mut buf, off as u64).unwrap();
        assert_eq!(buf[..], data[off..off + 4096]);
    }
}
fn write_set(cur: &Path, begin: usize, count: usize) {
    for i in begin..begin + count {
        fs::write(cur.join(format!("write-{i}.md")), contents(i, 500)).unwrap();
    }
}
fn mixed(cur: &Path, data: &[u8]) {
    let ready = std::sync::Barrier::new(4);
    thread::scope(|s| {
        for id in 0..4 {
            let b = &ready;
            s.spawn(move || {
                b.wait();
                if id < 2 {
                    readers(cur, data, id)
                } else {
                    write_set(cur, 100 + 16 * id, 16)
                }
            });
        }
    });
}
// Observe the loose local ref without starting a Git process per sample.
// The verification below is deliberately outside the latency measurement.
fn wait_push(remote: &Path, old: &str) -> String {
    let start = Instant::now();
    loop {
        if let Ok(id) = fs::read_to_string(remote.join("refs/heads/main")) {
            if id.trim() != old {
                return id.trim().to_owned();
            }
        }
        assert!(start.elapsed().as_secs() < 30, "no push after {old}");
        pause()
    }
}
fn verify(remote: &Path, expected: &Path, previous: &str, new: &str) {
    assert_eq!(git(remote, &["rev-parse", "HEAD"]), new);
    assert_eq!(git(remote, &["show", "-s", "--format=%P", new]), previous);
    git(expected, &["add", "."]);
    assert_eq!(
        git(remote, &["rev-parse", "HEAD^{tree}"]),
        git(expected, &["write-tree"])
    );
}
fn trial(root: &Path, bin: &str, files: usize, commits: usize, round: usize, engine: &str) {
    let seed = root.join("seed");
    let run = root.join("trial");
    fs::create_dir(&run).unwrap();
    let remote = run.join("remote.git");
    let m = run.join("view");
    let expected = run.join("expected");
    fs::create_dir(&m).unwrap();
    git(&run, &["clone", "-q", "--bare", path(&seed), "remote.git"]);
    let mut rows = Vec::new();
    let mut row = |name: &str, v: f64, unit: &str, count: usize| {
        rows.push(format!(
            "{files},{commits},{round},{engine},{name},{v:.6},{unit},{count}"
        ))
    };
    let mut head = git(&seed, &["rev-parse", "HEAD"]);
    let clone = timed(|| {
        git(&run, &["clone", "-q", path(&remote), "expected"]);
    });
    assert_eq!(git(&expected, &["rev-parse", "HEAD"]), head);
    row("git_clone", clone, "ms", 1);
    // Pre-touch all packed objects. Never evict other workloads' pages.
    for f in fs::read_dir(remote.join("objects/pack")).unwrap() {
        let _ = fs::read(f.unwrap().path()).unwrap();
    }
    let data = block();
    let note = fs::read(seed.join("README.md")).unwrap();
    let log = File::create(run.join("mount.log")).unwrap();
    let t = Instant::now();
    let options = concat!(
        "branch=main,foreground=true,allow_root=true,log=-,",
        "merge_timeout=0.3,fetch_timeout=2,idle_fetch_timeout=2,",
        "cache_size=800,committer_name=Reader,committer_email=test@example.org"
    );
    let cached = format!("{options},metadata_timeout=1");
    let options = if engine == "cached" { &cached } else { options };
    let child = Command::new(bin)
        .arg(&remote)
        .arg(&m)
        .args(["-o", options])
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    let mut mount = Mount(child, m.clone());
    let pid = mount.0.id();
    let cur = m.join("current");
    while fs::read(cur.join("README.md")).ok().as_ref() != Some(&note) {
        assert!(
            mount.0.try_wait().unwrap().is_none() && t.elapsed().as_secs() < 60,
            "mount failed, check {}",
            run.display()
        );
        pause();
    }
    row("mount", t.elapsed().as_secs_f64() * 1000., "ms", 1);
    assert!(mounted(&m));
    let idle_start = idle_ns(pid);
    let start = Instant::now();
    thread::sleep(Duration::from_millis(2200));
    let delta = idle_ns(pid)
        .checked_sub(idle_start)
        .expect("idle thread accounting changed");
    row(
        "idle_cpu",
        delta as f64 / 1e7 / start.elapsed().as_secs_f64(),
        "percent",
        0,
    );
    row("idle_rss", mem(pid, "VmRSS:"), "MiB", 0);
    let cpu = cpu_ms(pid);
    let seq = || {
        let mut f = open_asset(&cur);
        let mut buf = vec![0; data.len()];
        for chunk in buf.chunks_mut(65536) {
            f.read_exact(chunk).unwrap();
        }
        assert_eq!(f.read(&mut [0]).unwrap(), 0);
        assert!(buf == data);
    };
    row("first_read", timed(seq), "ms", 4);
    row(
        "warm_read",
        timed(|| {
            for _ in 0..8 {
                seq()
            }
        }),
        "ms",
        32,
    );
    row(
        "random_read",
        timed(|| {
            for id in 0..4 {
                readers(&cur, &data, id)
            }
        }),
        "ms",
        1024,
    );
    let history = m.join("history");
    let mut snapshots = Vec::new();
    for d in names(&history) {
        for n in names(&history.join(&d)) {
            snapshots.push(history.join(&d).join(n));
        }
    }
    assert_eq!(snapshots.len(), commits);
    let history_read = timed(|| {
        for i in 0..12 {
            let rev = i * (commits - 1) / 11;
            assert_eq!(
                fs::read_to_string(snapshots[rev].join("README.md")).unwrap(),
                format!("Release notes, revision {rev}\n")
            );
        }
    });
    row("history", history_read, "ms", 12);
    let dirs = files / 64;
    let listing = timed(|| {
        for i in 0..32 {
            let d = i % dirs;
            let found = names(&cur.join(format!("docs/{d:03}")));
            let want: Vec<_> = (d * 64..d * 64 + 64)
                .map(|n| format!("part-{n:05}.md"))
                .collect();
            assert_eq!(found, want);
        }
    });
    row("list", listing, "ms", 32);
    row(
        "stat",
        timed(|| {
            for i in 0..1024 {
                let a = fs::metadata(cur.join(doc(i * 37 % files))).unwrap();
                assert!(a.is_file() && a.len() == 4096);
            }
        }),
        "ms",
        1024,
    );
    for (label, count) in [("single", 1), ("batch", 64), ("mixed", 32)] {
        let apply = |p: &Path| match label {
            "single" => fs::write(p.join("README.md"), b"Published revision\n").unwrap(),
            "batch" => write_set(p, 0, 64),
            _ => mixed(p, &data),
        };
        let start = Instant::now();
        let io = timed(|| apply(&cur));
        let new = wait_push(&remote, &head);
        let total = start.elapsed().as_secs_f64() * 1000.;
        row(
            &format!("{label}_io"),
            io,
            "ms",
            if label == "mixed" { 544 } else { count },
        );
        row(&format!("{label}_push"), total, "ms", count);
        apply(&expected);
        verify(&remote, &expected, &head, &new);
        head = new;
    }
    row("cpu", cpu_ms(pid) - cpu, "ms", 0);
    row("peak_rss", mem(pid, "VmHWM:"), "MiB", 0);
    let elapsed = timed(|| {
        assert!(Command::new("fusermount3")
            .arg("-u")
            .arg(&m)
            .status()
            .unwrap()
            .success());
        assert!(mount.0.wait().unwrap().success());
    });
    assert!(!mounted(&m) && !cur.exists());
    row("unmount", elapsed, "ms", 1);
    assert_eq!(head, git(&remote, &["rev-parse", "HEAD"]));
    git(&remote, &["fsck", "--strict"]);
    for line in rows {
        println!("{line}")
    }
    fs::remove_dir_all(run).unwrap();
}
fn main() {
    let args: Vec<_> = env::args().collect();
    assert!(
        args.len() == 5,
        "fuse PYTHON_GITFS RUST_GITFS NEW_DIRECTORY ROUNDS"
    );
    let rounds: usize = args[4].parse().unwrap();
    for (k, v) in [
        ("TZ", "UTC"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_AUTHOR_NAME", "Benchmark"),
        ("GIT_AUTHOR_EMAIL", "test@example.org"),
        ("GIT_COMMITTER_NAME", "Benchmark"),
        ("GIT_COMMITTER_EMAIL", "test@example.org"),
        ("SENTRY_DSN", ""),
    ] {
        env::set_var(k, v);
    }
    assert_eq!(
        String::from_utf8(
            Command::new("getconf")
                .arg("CLK_TCK")
                .output()
                .unwrap()
                .stdout
        )
        .unwrap()
        .trim(),
        "100"
    );
    fs::create_dir(&args[3]).unwrap();
    let root = fs::canonicalize(&args[3]).unwrap();
    assert!(!path(&root).contains([' ', ',']));
    if env::var_os("GITFS_VISIBILITY").is_some() {
        return visibility::compare(&root, &args[1..3], rounds);
    }
    println!("files,commits,round,engine,metric,value,unit,work");
    if let Some(seed) = env::var_os("WORDPRESS_SEED") {
        return wordpress::compare(&root, Path::new(&seed), &args[1..3], rounds);
    }
    for (files, commits) in [(128, 12), (1536, 96), (12288, 384)] {
        fixture(&root.join("seed"), files, commits);
        if args[1] == "--transport" {
            transport::compare(&root, files, commits, rounds);
            fs::remove_dir_all(root.join("seed")).unwrap();
            continue;
        }
        for round in 0..=rounds {
            for j in 0..2 {
                let idx = (round + j) % 2;
                let (engine, bin) = if args[1] == "--metadata" {
                    (["default", "cached"][idx], &args[2])
                } else {
                    (["python", "rust"][idx], &args[idx + 1])
                };
                eprintln!("{files} files, round {round}, {engine}");
                trial(&root, bin, files, commits, round, engine);
            }
        }
        fs::remove_dir_all(root.join("seed")).unwrap();
    }
}
