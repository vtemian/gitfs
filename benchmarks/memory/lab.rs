//! Isolated Linux lab for one writer and a separately synchronized reader.
mod index;
mod probes;
use std::{
    env,
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

const STYLE: &str = "Prefer bullet points and include the failing test";
const SEED: &str = "Triage the payment issue";
const HANDOFF: &str = "Reproduce the failed checkout with an expired card";
const NOTE: &str = "memory/next.md";

fn check(cmd: &mut Command) {
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
fn git(path: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(path)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {path:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .trim_end_matches('\n')
        .to_string()
}
fn until(label: &str, mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "timed out: {label}"
        );
        sleep(Duration::from_millis(5));
    }
}
fn seed(root: &Path) {
    let dir = root.join("seed");
    git(root, &["init", "-q", "-b", "main", "seed"]);
    fs::create_dir(dir.join("memory")).unwrap();
    fs::write(dir.join("memory/preferences.md"), format!("{STYLE}\n")).unwrap();
    fs::write(dir.join(NOTE), format!("{SEED}\n")).unwrap();
    git(&dir, &["add", "memory"]);
    git(&dir, &["commit", "-qm", "Initial memory"]);
}
fn remote(root: &Path, case: &str) -> PathBuf {
    let path = root.join(case);
    fs::create_dir(&path).unwrap();
    git(&path, &["clone", "-q", "--bare", "../seed", "remote.git"]);
    path.join("remote.git")
}
fn verify(remote: &Path, expected: &str) {
    assert_eq!(git(remote, &["show", "main:memory/next.md"]), expected);
    assert_eq!(git(remote, &["show", "main:memory/preferences.md"]), STYLE);
    assert_eq!(
        git(remote, &["ls-tree", "-r", "--name-only", "main"]),
        "memory/next.md\nmemory/preferences.md"
    );
}
struct Host {
    fuse: bool,
    dir: PathBuf,
    child: Child,
    bound: bool,
    mounted: bool,
    view: PathBuf,
}
impl Host {
    fn start(remote: &Path, name: &str, fuse: bool, read_only: bool) -> Self {
        Self::start_with(remote, name, fuse.then_some("gitfs"), read_only, "")
    }

    fn start_with(
        remote: &Path,
        name: &str,
        binary: Option<&str>,
        read_only: bool,
        extra: &str,
    ) -> Self {
        let fuse = binary.is_some();
        let dir = remote.parent().unwrap().join(name);
        let mount = dir.join("mnt");
        let sandbox = dir.join("sandbox");
        let checkout = dir.join("repo");
        fs::create_dir_all(&mount).unwrap();
        fs::create_dir_all(sandbox.join("memory")).unwrap();
        fs::hard_link("agent", sandbox.join("agent")).unwrap();
        let log = File::create(dir.join("host.log")).unwrap();
        let mut cmd;
        let view;
        if let Some(binary) = binary {
            view = mount.join("current/memory");
            let mode = if read_only { "ro" } else { "rw" };
            let interval = env::var("INTERVAL").unwrap();
            let opts =
                format!(
                "{mode},branch=main,allow_other,user=nobody,group=nogroup,foreground=true,log=-,\
                 sentry_dsn=,merge_timeout={interval},fetch_timeout={interval},\
                 idle_fetch_timeout={interval},repo_path={}{extra}",checkout.display());
            cmd = Command::new(binary);
            cmd.arg(remote).arg(&mount).args(["-o", &opts]);
        } else {
            git(
                &dir,
                &[
                    "clone",
                    "-q",
                    "-b",
                    "main",
                    remote.to_str().unwrap(),
                    "repo",
                ],
            );
            view = checkout.join("memory");
            if !read_only {
                check(Command::new("chown").args(["-R", "65534:65534"]).arg(&view));
            }
            cmd = Command::new("sh");
            cmd.args(["periodic.sh", if read_only { "reader" } else { "writer" }])
                .arg(&checkout);
        }
        let child = cmd
            .process_group(0)
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut host = Self {
            dir,
            fuse,
            child,
            bound: false,
            mounted: false,
            view,
        };
        if fuse {
            until("GitFS startup", || {
                assert!(
                    host.child.try_wait().unwrap().is_none(),
                    "see {name}/host.log"
                );
                host.view.join("next.md").is_file()
            });
            host.mounted = true;
            assert!(fs::read_to_string("/proc/self/mountinfo")
                .unwrap()
                .lines()
                .any(|line| line.contains(&format!(" {} ", mount.display()))
                    && line.contains(" - fuse.gitfs ")));
        }
        let target = sandbox.join("memory");
        check(
            Command::new("mount")
                .arg("--bind")
                .arg(&host.view)
                .arg(&target),
        );
        host.bound = true;
        if read_only {
            check(
                Command::new("mount")
                    .args(["-o", "remount,bind,ro"])
                    .arg(&target),
            );
        }
        host
    }
    fn agent(&self, task: &str) -> Command {
        let mut cmd = Command::new("/usr/sbin/chroot");
        cmd.env_clear()
            .arg("--userspec=65534:65534")
            .arg(self.dir.join("sandbox"))
            .args(["/agent", task]);
        cmd
    }
    fn recall(&self, expected: &str) {
        let out = self.agent("recall").output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("{STYLE} | {expected}\n")
        );
    }
    fn launch(&self, args: &[&str], ready: &str) -> Child {
        let mut proc = self
            .agent(args[0])
            .args(&args[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(proc.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line.trim(), ready);
        proc
    }
    fn flush(&self, role: &str) {
        if self.fuse {
            check(
                Command::new("gitfs")
                    .args(["sync", "--wait"])
                    .arg(self.dir.join("mnt")),
            );
        } else {
            check(
                Command::new("sh")
                    .args(["periodic.sh", role])
                    .arg(self.dir.join("repo"))
                    .arg("once"),
            );
        }
    }

    fn stop(&mut self) {
        if self.bound {
            check(Command::new("umount").arg(self.dir.join("sandbox/memory")));
            self.bound = false;
        }
        if self.mounted {
            check(
                Command::new("fusermount3")
                    .arg("-u")
                    .arg(self.dir.join("mnt")),
            );
            self.mounted = false;
        }
        if !self.fuse {
            self.kill_loop();
        }
        until("host exit", || {
            if let Some(rc) = self.child.try_wait().unwrap() {
                assert!(!self.fuse || rc.success());
                true
            } else {
                false
            }
        });
    }
    fn kill_loop(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            check(Command::new("kill").args(["-KILL", "--", &format!("-{}", self.child.id())]));
            self.child.wait().unwrap();
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        if self.bound {
            let _ = Command::new("umount")
                .arg("-l")
                .arg(self.dir.join("sandbox/memory"))
                .status();
        }
        if self.mounted {
            let _ = Command::new("fusermount3")
                .arg("-uz")
                .arg(self.dir.join("mnt"))
                .status();
        }
        if self.child.try_wait().ok() == Some(None) {
            let _ = Command::new("kill")
                .args(["-KILL", "--", &format!("-{}", self.child.id())])
                .status();
            let _ = self.child.wait();
        }
    }
}
fn elapsed(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}
fn handoff(root: &Path, engine: &str, round: usize, phase: u64, manual: bool) {
    let remote = remote(root, &format!("handoff-{round}-{engine}"));
    let base = git(&remote, &["rev-parse", "HEAD"]);
    let fuse = engine == "gitfs";
    // Stagger the reader so results are not all tied to a single poll phase.
    let gap = if manual {
        0
    } else {
        [0, 330, 830, 130, 630, 930, 430, 730, 30, 530, 230][round]
    };
    let t = Instant::now();
    let mut reader = Host::start(&remote, "reader", fuse, true);
    let read_setup = elapsed(t);
    sleep(Duration::from_millis(gap));
    let t = Instant::now();
    let mut writer = Host::start(&remote, "writer", fuse, false);
    let setup = read_setup + elapsed(t);
    writer.recall(SEED);
    reader.recall(SEED);
    sleep(Duration::from_millis(phase));
    let mut agent = writer.launch(&["park", HANDOFF], "closed");
    let start = Instant::now();
    agent.kill().unwrap();
    assert!(!agent.wait().unwrap().success());
    assert!(
        fs::read_to_string(remote.join("refs/heads/main")).map_or(true, |v| v.trim() == base),
        "writer synchronized before the crash check"
    );
    if manual {
        writer.flush("writer");
    }
    let mut pushed = None;
    let mut seen = None;
    let mut tip = String::new();
    until("handoff", || {
        if pushed.is_none() {
            if let Ok(id) = fs::read_to_string(remote.join("refs/heads/main")) {
                if id.trim() != base {
                    pushed = Some(elapsed(start));
                    tip = id.trim().into();
                    if manual {
                        reader.flush("reader");
                    }
                }
            }
        }
        if seen.is_none()
            && fs::read_to_string(reader.view.join("next.md")).is_ok_and(|s| s.trim() == HANDOFF)
        {
            seen = Some(elapsed(start));
        }
        seen.is_some() && pushed.is_some()
    });
    writer.recall(HANDOFF);
    reader.recall(HANDOFF);
    verify(&remote, HANDOFF);
    assert_eq!(git(&remote, &["rev-parse", "main^"]), base);
    if fuse {
        let history = writer.dir.join("mnt/history");
        let mut found = false;
        for day in history.read_dir().unwrap() {
            for rev in day.unwrap().path().read_dir().unwrap() {
                let rev = rev.unwrap();
                if rev.file_name().to_str().unwrap().ends_with(&base[..10]) {
                    assert_eq!(
                        fs::read_to_string(rev.path().join(NOTE)).unwrap(),
                        format!("{SEED}\n")
                    );
                    found = true;
                }
            }
        }
        assert!(found);
    } else {
        assert_eq!(
            git(&writer.dir.join("repo"), &["show", "HEAD^:memory/next.md"]),
            SEED
        );
    }
    reader.stop();
    writer.stop();
    assert_eq!(git(&remote, &["rev-parse", "main"]), tip);
    git(&remote, &["fsck", "--full"]);
    println!(
        "{round},{engine},{phase},{gap},{setup:.3},{:.3},{:.3},{tip}",
        pushed.unwrap(),
        seen.unwrap()
    );
    std::io::stdout().flush().unwrap();
}
fn main() {
    let root = env::current_dir().unwrap();
    seed(&root);
    let args: Vec<_> = env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "demo") {
        return demo(&root);
    }
    if args.first().is_some_and(|s| s == "probes") {
        return probes::run(&root, 3);
    }
    if args.first().is_some_and(|s| s == "idle") {
        return idle(&root);
    }
    if args.first().is_some_and(|s| {
        matches!(
            s.as_str(),
            "index"
                | "writable-index"
                | "resident"
                | "dispatch"
                | "paired-index"
                | "search"
                | "profile"
                | "compare"
                | "trace"
                | "checkout"
                | "reuse"
                | "fresh"
                | "listing"
        )
    }) {
        return search(&root, &args);
    }
    let manual = args.first().is_some_and(|s| s == "flush");
    if manual {
        env::set_var("INTERVAL", "60");
    }
    let phases = [450, 50, 550, 250, 750, 450, 950, 150, 650, 350, 850];
    println!("round,engine,phase_ms,reader_lead_ms,pair_setup_ms,push_ms,peer_ms,verified_tip");
    for (i, p) in phases.into_iter().enumerate() {
        for j in 0..2 {
            handoff(
                &root,
                ["gitfs", "git"][(i + j) % 2],
                i,
                if manual { 0 } else { p },
                manual,
            );
        }
        if args.first().is_some_and(|s| s == "smoke") {
            break;
        }
    }
}

// Linux stat fields 14–17 include CPU of reaped children, including Git CLI calls.
fn ticks(host: &Host) -> u64 {
    let line = fs::read_to_string(format!("/proc/{}/stat", host.child.id())).unwrap();
    line.rsplit_once(") ")
        .unwrap()
        .1
        .split_whitespace()
        .skip(11)
        .take(4)
        .map(|n| n.parse::<u64>().unwrap())
        .sum()
}
fn idle(root: &Path) {
    let freq = Command::new("getconf").arg("CLK_TCK").output().unwrap();
    let hz = String::from_utf8(freq.stdout)
        .unwrap()
        .trim()
        .parse::<f64>()
        .unwrap();
    println!("engine,elapsed_ms,writer_cpu_ms,reader_cpu_ms");
    for engine in ["gitfs", "git"] {
        let remote = remote(root, &format!("idle-{engine}"));
        let mut writer = Host::start(&remote, "writer", engine == "gitfs", false);
        let mut reader = Host::start(&remote, "reader", engine == "gitfs", true);
        sleep(Duration::from_millis(500));
        let (w, r) = (ticks(&writer), ticks(&reader));
        let start = Instant::now();
        sleep(Duration::from_secs(15));
        println!(
            "{engine},{:.3},{:.1},{:.1}",
            elapsed(start),
            (ticks(&writer) - w) as f64 * 1000. / hz,
            (ticks(&reader) - r) as f64 * 1000. / hz
        );
        reader.stop();
        writer.stop();
        verify(&remote, SEED);
        assert_eq!(git(&remote, &["rev-list", "--count", "main"]), "1");
    }
}

fn verified_scan(reader: &Host, expected: &[String]) -> f64 {
    let start = Instant::now();
    let out = reader
        .agent("search")
        .arg("escalate to payments")
        .output()
        .unwrap();
    let ms = elapsed(start);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        format!("1024000 {}\n", expected.join(","))
    );
    ms
}

// Each scan starts with an empty FUSE page cache. Setup and teardown are
// outside the timed interval. The host's backing file cache stays warm.
fn fresh(root: &Path, before: &str, after: &str, expected: &[String]) {
    let mut builds = [("before", before), ("after", after)];
    println!("round,engine,scan_ms,bytes,hits");
    for i in 0..=12 {
        for (engine, binary) in builds {
            let repo = remote(root, &format!("fresh-{i}-{engine}"));
            let mut reader = Host::start_with(&repo, "reader", Some(binary), true, "");
            let ms = verified_scan(&reader, expected);
            println!("{i},{engine},{ms:.3},1024000,10");
            reader.stop();
        }
        builds.reverse();
    }
}

// Keep the original interleaved scan as a control. The split timings exclude
// process startup, preference reads and the full filename verification.
fn profile(root: &Path, before: &str, after: &str, expected: &[String]) {
    let hosts = [
        ("git", None),
        ("before", Some(before)),
        ("after", Some(after)),
    ]
    .map(|(name, binary)| {
        let reader = Host::start_with(&remote(root, name), "reader", binary, true, "");
        verified_scan(&reader, expected);
        (name, reader)
    });
    let wanted = format!("1024000 {}\n", expected.join(","));
    println!("round,engine,list_ms,files_ms,open_ms,stat_ms,read_ms,close_ms,scan_ms,bytes,hits");
    for i in 0..=48 {
        for j in 0..3 {
            let (name, reader) = &hosts[(i + if (i / 3) % 2 == 0 { j } else { 3 - j }) % 3];
            let split = || {
                let out = reader
                    .agent("profile")
                    .arg("escalate to payments")
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{out:?}");
                let line = String::from_utf8(out.stdout).unwrap();
                let mut fields = line.splitn(7, ' ');
                let timers =
                    [(); 6].map(|_| fields.next().unwrap().parse::<u64>().unwrap() as f64 / 1e6);
                assert_eq!(fields.next().unwrap(), wanted);
                timers
            };
            let scan = || verified_scan(reader, expected);
            let (timers, elapsed) = if i % 2 == 0 {
                (split(), scan())
            } else {
                let t = scan();
                (split(), t)
            };
            print!("{i},{name}");
            for ms in timers {
                print!(",{ms:.6}");
            }
            println!(",{elapsed:.3},1024000,10");
        }
    }
    for (_, mut reader) in hosts {
        reader.stop();
    }
}

// Compare immediate repeats with scans on either side of the retention limit.
fn delay() -> Duration {
    Duration::from_millis(env::var("DELAY_MS").map_or(1200, |s| s.parse().unwrap()))
}

fn reuse(root: &Path, before: &str, after: &str, expected: &[String], list_only: bool) {
    let mut hosts = [("before", before), ("after", after)].map(|(name, binary)| {
        (
            name,
            Host::start_with(&remote(root, name), "reader", Some(binary), true, ""),
        )
    });
    let names = (0..1000)
        .map(|i| format!("case-{i:04}.md"))
        .collect::<Vec<_>>()
        .join(",")
        + "\n";
    let measure = |reader: &Host| {
        if !list_only {
            return verified_scan(reader, expected);
        }
        let start = Instant::now();
        let out = reader.agent("list").output().unwrap();
        let ms = elapsed(start);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, names.as_bytes());
        ms
    };
    let (columns, result) = if list_only {
        ("names", "1000")
    } else {
        ("bytes,hits", "1024000,10")
    };
    let wait = delay();
    let rounds = if wait >= Duration::from_secs(30) {
        4
    } else {
        12
    };
    println!("round,engine,delay_ms,delayed_ms,repeat_ms,{columns}");
    for i in 0..=rounds {
        if i != 0 {
            sleep(wait);
        }
        for (engine, reader) in &hosts {
            let delayed = measure(reader);
            let repeat = measure(reader);
            println!(
                "{i},{engine},{},{delayed:.3},{repeat:.3},{result}",
                if i == 0 { 0 } else { wait.as_millis() }
            );
        }
        hosts.reverse();
    }
    for (_, mut reader) in hosts {
        reader.stop();
    }
}

// A same-size edit changes the result set without changing the byte count.
fn publish_note(remote: &Path) {
    let dir = remote.parent().unwrap();
    git(dir, &["clone", "-q", "remote.git", "peer"]);
    let peer = dir.join("peer");
    let file = "memory/archive/case-0000.md";
    let body = "# case-0000\nDecision: escalate to payments\n";
    let text = format!("{body:1023}\n");
    fs::write(peer.join(file), &text).unwrap();
    git(&peer, &["commit", "-qam", "Escalate case 0000"]);
    git(&peer, &["push", "-q", "origin", "HEAD:main"]);
    assert_eq!(
        git(remote, &["show", &format!("main:{file}")]),
        text.trim_end_matches('\n')
    );
}

fn update_note(remote: &Path, binary: &str, reader: &Host) {
    publish_note(remote);
    check(
        Command::new(binary)
            .args(["sync", "--wait"])
            .arg(reader.dir.join("mnt")),
    );
}

// Count requests separately so FUSE debug logging never enters timing runs.
fn trace(root: &Path, before: &str, after: &str, expected: &[String], checkout: bool) {
    println!("engine,pass,lookup,getattr,open,read,flush,readdir,readdirplus");
    for (name, binary) in [("before", before), ("after", after)] {
        let remote = remote(root, name);
        let mut reader = Host::start_with(&remote, "reader", Some(binary), true, ",debug=true");
        let counts = || {
            let log = fs::read_to_string(reader.dir.join("host.log")).unwrap();
            [
                "LOOKUP",
                "GETATTR",
                "OPEN",
                "READ",
                "FLUSH",
                "READDIR",
                "READDIRPLUS",
            ]
            .map(|op| log.matches(&format!("opcode: {op} (")).count())
        };
        let mut last = counts();
        let delayed = format!("after_{}ms", delay().as_millis());
        let mut hits = expected.to_vec();
        let passes = ["first", "repeat"]
            .into_iter()
            .chain(checkout.then_some("checkout"))
            .chain([delayed.as_str()]);
        for pass in passes {
            if pass == "checkout" {
                update_note(&remote, binary, &reader);
                hits.insert(0, "case-0000".into());
                last = counts();
            }
            if pass == delayed {
                sleep(delay());
            }
            verified_scan(&reader, &hits);
            let now = counts();
            let [lookup, getattr, open, read, flush, list, plus] =
                [0, 1, 2, 3, 4, 5, 6].map(|i| now[i] - last[i]);
            if pass == "first" {
                assert_eq!(
                    read, 1001,
                    "expected a cold READ for each note and preference"
                );
            }
            assert!(lookup > 0, "missing debug log for .git check");
            assert!(list + plus > 0, "missing directory scan");
            println!("{name},{pass},{lookup},{getattr},{open},{read},{flush},{list},{plus}");
            last = now;
        }
        reader.stop();
    }
}

// Warm reads through a fresh, unprivileged process for every request.
fn search(root: &Path, args: &[String]) {
    env::set_var(
        "INTERVAL",
        if delay() >= Duration::from_secs(30) {
            "300"
        } else {
            "60"
        },
    );
    let seed = root.join("seed");
    let archive = seed.join("memory/archive");
    fs::create_dir(&archive).unwrap();
    let mut expected = Vec::new();
    let mut ledger = String::new();
    for i in 0..1000 {
        let id = format!("case-{i:04}");
        let decision = if i % 100 == 17 {
            expected.push(id.clone());
            "escalate to payments"
        } else {
            "close after retry"
        };
        let body = format!("# {id}\nDecision: {decision}\n");
        let text = format!("{body:1023}\n");
        assert_eq!(text.len(), 1024);
        let row = format!("{id}\t{decision}");
        ledger.push_str(&format!("{row:1023}\n"));
        fs::write(archive.join(format!("{id}.md")), text).unwrap();
    }
    fs::write(seed.join("memory/archive.tsv"), ledger).unwrap();
    git(&seed, &["add", "memory/archive", "memory/archive.tsv"]);
    git(&seed, &["commit", "-qm", "Archive 1000 case notes"]);
    let (variants, rounds) = match args {
        [cmd, binary] if cmd == "writable-index" => {
            return index::writable::run(root, binary, &expected)
        }
        [cmd, before, after, helper] if matches!(cmd.as_str(), "resident" | "dispatch") => {
            return index::profile(root, before, after, helper, &expected, cmd == "dispatch")
        }
        [cmd, binary, companion] if cmd == "paired-index" => {
            return index::paired(root, binary, companion, &expected)
        }
        [cmd, before, after] if cmd == "index" => {
            return index::run(root, before, after, &expected)
        }
        [cmd, before, after] if cmd == "profile" => return profile(root, before, after, &expected),
        [cmd, before, after] if cmd == "fresh" => return fresh(root, before, after, &expected),
        [cmd, before, after] if cmd == "reuse" || cmd == "listing" => {
            return reuse(root, before, after, &expected, cmd == "listing")
        }
        [cmd, before, after] if cmd == "trace" || cmd == "checkout" => {
            return trace(root, before, after, &expected, cmd == "checkout")
        }
        [cmd] if cmd == "search" => (vec![("gitfs", Some("gitfs"), ""), ("git", None, "")], 10),
        [cmd, before, after] if cmd == "compare" => {
            assert!(Path::new(before).is_absolute() && Path::new(after).is_absolute());
            let ttl = ",metadata_timeout=0.01";
            (
                vec![
                    ("git", None, ""),
                    ("package", Some("/usr/bin/gitfs"), ""),
                    ("before", Some(before.as_str()), ""),
                    ("after", Some(after.as_str()), ""),
                    ("before-10ms", Some(before.as_str()), ttl),
                    ("after-10ms", Some(after.as_str()), ttl),
                ],
                24,
            )
        }
        _ => panic!("expected search or compare /absolute/before /absolute/after"),
    };
    let mut readers = Vec::new();
    for (engine, binary, extra) in variants {
        let remote = remote(root, &format!("search-{engine}"));
        readers.push((
            engine,
            Host::start_with(&remote, "reader", binary, true, extra),
        ));
    }
    println!("round,engine,recall_ms,scan_ms,ledger_ms,bytes,hits");
    let n = readers.len();
    for i in 0..=rounds {
        for j in 0..n {
            // Rotate the starting point and reverse each full cycle.
            let step = if (i / n) % 2 == 0 { j } else { n - j };
            let (engine, reader) = &readers[(i + step) % n];
            let t = Instant::now();
            reader.recall(SEED);
            let recall = elapsed(t);
            let mut timings = [0.; 2];
            for index in [i % 2, 1 - i % 2] {
                let t = Instant::now();
                let out = reader
                    .agent(["search", "ledger"][index])
                    .arg("escalate to payments")
                    .output()
                    .unwrap();
                timings[index] = elapsed(t);
                assert!(out.status.success(), "{out:?}");
                assert_eq!(
                    String::from_utf8(out.stdout).unwrap(),
                    format!("1024000 {}\n", expected.join(","))
                );
            }
            println!(
                "{i},{engine},{recall:.3},{:.3},{:.3},1024000,10",
                timings[0], timings[1]
            );
        }
    }
    for (_, mut reader) in readers {
        reader.stop();
    }
}

fn demo(root: &Path) {
    for engine in ["gitfs", "git"] {
        let remote = remote(root, engine);
        let mut writer = Host::start(&remote, "first", engine == "gitfs", false);
        let mut reader = Host::start(&remote, "second", engine == "gitfs", true);
        println!("\n{engine} on a one-second interval");
        let show = |host: &Host| {
            let out = host.agent("recall").output().unwrap();
            assert!(out.status.success());
            print!("{}", String::from_utf8(out.stdout).unwrap());
        };
        print!("First session     ");
        show(&writer);
        let mut agent = writer.launch(&["park", HANDOFF], "closed");
        agent.kill().unwrap();
        assert!(!agent.wait().unwrap().success());
        println!("Stopped the first agent after it closed the note.");
        until("second session", || {
            fs::read_to_string(reader.view.join("next.md")).is_ok_and(|s| s.trim() == HANDOFF)
        });
        reader.recall(HANDOFF);
        print!("Second session    ");
        show(&reader);
        verify(&remote, HANDOFF);
        println!(
            "Remote history\n{}",
            git(&remote, &["log", "--oneline", "-2"])
        );
        reader.stop();
        writer.stop();
        git(&remote, &["fsck", "--full"]);
    }
}
