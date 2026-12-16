//! Same Git and Cargo assertions for the worker, native FUSE protocol and kernel mount.
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

pub fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .args([
            "-c",
            "user.name=Peer",
            "-c",
            "user.email=peer@example.test",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} in {dir:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}

// No registry packages or network. A clean target directory per revision prevents
// Cargo's timestamp cache from masking a bad merge of a path dependency.
fn run_app(dir: &Path, locked: bool) -> std::process::Output {
    let target = tempfile::tempdir().unwrap();
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .current_dir(dir)
        .args(["run", "--quiet", "--offline"])
        .env("CARGO_TARGET_DIR", target.path())
        .env_remove("CARGO_MAKEFLAGS");
    if locked {
        cargo.arg("--locked");
    }
    cargo.output().unwrap()
}

fn build(dir: &Path, locked: bool) -> String {
    let out = run_app(dir, locked);
    assert!(
        out.status.success(),
        "dependency build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().into()
}

pub trait Client {
    type Handle;
    fn open(&mut self, path: &str, flags: i32) -> io::Result<Self::Handle>;
    fn write(&mut self, file: &Self::Handle, offset: u64, data: &[u8]);
    fn read(&mut self, file: &Self::Handle) -> Vec<u8>;
    fn close(&mut self, file: Self::Handle);
    fn rename(&mut self, from: &str, to: &str);
    fn unlink(&mut self, path: &str);

    fn contents(&mut self, path: &str) -> Vec<u8> {
        let file = self.open(path, libc::O_RDONLY).unwrap();
        let data = self.read(&file);
        self.close(file);
        data
    }

    fn replace(&mut self, name: &str, contents: &[u8]) {
        let dest = format!("/current/{name}");
        let tmp = format!("{dest}.saving");
        let file = self.open(&tmp, libc::O_CREAT | libc::O_RDWR).unwrap();
        self.write(&file, 0, contents);
        self.rename(&tmp, &dest);
        self.close(file);
    }
}

pub struct Project {
    _tmp: tempfile::TempDir,
    pub remote: PathBuf,
    pub checkout: PathBuf,
    pub mount: PathBuf,
    pub peer: PathBuf,
    // For a hosted run, remote.git is an independent mirror of just the
    // disposable branch. The peer and GitFS both talk directly to the host.
    pub upstream: Option<(String, String)>,
}

const ENGINE: &str = "engine/src/lib.rs";
const V1: &[u8] = b"pub fn api() -> u32 { 1 }\n";
const V2: &[u8] = b"pub fn api_v2() -> u32 { 2 }\npub fn legacy() -> u32 { 7 }\n";
const PEER: &[u8] = b"pub fn api() -> u32 { 9 }\n";
const LOCAL_BIN: &[u8] = b"\0\xfflocal\0";

impl Project {
    pub fn empty() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let remote = root.join("remote.git");
        let checkout = root.join("checkout");
        let mount = root.join("mounted");
        let peer = root.join("peer");
        fs::create_dir(&mount).unwrap();
        git(
            root,
            &["init", "--bare", "--initial-branch=main", "remote.git"],
        );
        git(root, &["clone", "remote.git", "peer"]);
        Self {
            _tmp: tmp,
            remote,
            checkout,
            mount,
            peer,
            upstream: None,
        }
    }

    pub fn new() -> Self {
        let p = Self::empty();
        let peer = &p.peer;
        fs::create_dir_all(peer.join("engine/src")).unwrap();
        fs::create_dir(peer.join("src")).unwrap();
        fs::write(
            peer.join("Cargo.toml"),
            r#"[package]
name = "app"
version = "1.0.0"
edition = "2021"
[dependencies]
engine = { path = "engine" }
"#,
        )
        .unwrap();
        fs::write(
            peer.join("engine/Cargo.toml"),
            r#"[package]
name = "engine"
version = "1.0.0"
edition = "2021"
"#,
        )
        .unwrap();
        fs::write(
            peer.join("src/main.rs"),
            "fn main() { println!(\"{}\", engine::api()); }\n",
        )
        .unwrap();
        fs::write(peer.join(ENGINE), V1).unwrap();
        fs::write(peer.join("packet.bin"), b"\0base").unwrap();
        fs::write(peer.join("obsolete"), "base").unwrap();
        fs::write(peer.join("old name"), "base").unwrap();
        fs::write(peer.join("notes"), "base\n2\n3\n4\n5\n6\n7\n8\nbase\n").unwrap();
        assert_eq!(build(peer, false), "1");
        p.publish("initial working app");
        p
    }

    fn url(&self) -> &str {
        match &self.upstream {
            Some((url, _)) => url,
            None => self.remote.to_str().unwrap(),
        }
    }

    fn branch(&self) -> &str {
        self.upstream.as_ref().map_or("main", |(_, branch)| branch)
    }

    pub fn args(&self) -> Vec<String> {
        let poll = if self.upstream.is_some() { "3" } else { "0.1" };
        vec![
            self.url().into(),
            self.mount.display().to_string(),
            "-o".into(),
            "foreground=true,debug=true,log=-,allow_root=false,sentry_dsn=".into(),
            "-o".into(),
            format!(
                "fetch_timeout={poll},idle_fetch_timeout={poll},merge_timeout=0.08,cache_size=2"
            ),
            "-o".into(),
            format!("branch={}", self.branch()),
            "-o".into(),
            format!(
                "repo_path={},committer_name=Local,committer_email=local@example.test",
                self.checkout.display()
            ),
        ]
    }

    pub fn refresh(&self) {
        if let Some((url, branch)) = &self.upstream {
            git(
                &self.remote,
                &[
                    "fetch",
                    "--no-tags",
                    url,
                    &format!("refs/heads/{branch}:refs/heads/main"),
                ],
            );
        }
    }

    fn wait_for_push(&self, previous: &str) -> String {
        if self.upstream.is_none() {
            return wait_for_commit(&self.remote, previous);
        }
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            self.refresh();
            let current = self.rev("main");
            if current != previous {
                return current;
            }
            assert!(
                Instant::now() < deadline,
                "no push to {} after {previous}",
                self.branch()
            );
            thread::sleep(Duration::from_secs(1));
        }
    }

    pub fn pull(&self, repo: &Path) {
        git(repo, &["pull", "--ff-only", "origin", self.branch()]);
    }

    pub fn publish(&self, message: &str) -> String {
        git(&self.peer, &["add", "-A"]);
        git(&self.peer, &["commit", "-m", message]);
        let dest = format!("HEAD:refs/heads/{}", self.branch());
        git(&self.peer, &["push", "origin", &dest]);
        let id = git(&self.peer, &["rev-parse", "HEAD"]);
        self.refresh();
        assert_eq!(self.rev("main"), id);
        id
    }

    fn rev(&self, name: &str) -> String {
        git(&self.remote, &["rev-parse", name])
    }

    fn snapshot(&self, id: &str) -> String {
        let ts = git(&self.remote, &["show", "-s", "--format=%ct", id]);
        let time = chrono::DateTime::from_timestamp(ts.parse().unwrap(), 0)
            .unwrap()
            .with_timezone(&chrono::Local);
        format!(
            "/history/{}-{}/{}",
            time.format("%F/%H-%M-%S"),
            &id[..10],
            ENGINE
        )
    }

    pub fn exercise(&self, client: &mut impl Client) {
        let base = self.rev("main");
        let original = self.snapshot(&base);
        let pinned = client.open(&original, libc::O_RDONLY).unwrap();
        assert_eq!(client.read(&pinned), V1);
        assert!(matches!(
            client
                .open(&original, libc::O_WRONLY)
                .err()
                .unwrap()
                .raw_os_error(),
            Some(libc::EROFS | libc::EACCES | libc::EPERM)
        ));
        assert_eq!(
            client
                .open("/current/.git/config", libc::O_RDONLY)
                .err()
                .unwrap()
                .raw_os_error(),
            Some(libc::ENOENT)
        );

        // The last of two writers stays open across a peer push. Neither the
        // old nor new API works with the other revision of main.rs.
        let a = client
            .open("/current/journal", libc::O_RDWR | libc::O_CREAT)
            .unwrap();
        let b = client.open("/current/journal", libc::O_RDWR).unwrap();
        client.write(&b, 5, b"right");
        client.write(&a, 0, b"left:");
        client.close(b);
        client.replace(ENGINE, V2);
        client.replace(
            "src/main.rs",
            b"fn main() { println!(\"{}\", engine::api_v2()); }\n",
        );
        client.replace("packet.bin", LOCAL_BIN);
        client.replace("notes", b"local\n2\n3\n4\n5\n6\n7\n8\nbase\n");
        client.replace("both-added", b"local addition");
        client.unlink("/current/obsolete");
        client.rename("/current/old name", "/current/renamed");
        for (path, data) in [
            (ENGINE, PEER),
            ("packet.bin", b"\0remote"),
            ("obsolete", b"peer edit"),
            ("old name", b"peer rename conflict"),
            ("both-added", b"peer addition"),
            ("notes", b"base\n2\n3\n4\n5\n6\n7\n8\npeer\n"),
            ("peer-only", b"preserved"),
        ] {
            fs::write(self.peer.join(path), data).unwrap();
        }
        let peer = self.publish("peer changed the same API and data");
        assert_eq!(build(&self.peer, true), "9");
        assert_eq!(git(&self.checkout, &["rev-parse", "HEAD"]), base);
        assert_eq!(client.read(&a), b"left:right");
        client.close(a);

        let merged = self.wait_for_push(&peer);
        let local = self.rev("main^1");
        assert_eq!(
            git(&self.remote, &["show", "-s", "--format=%P", &merged]),
            format!("{local} {peer}")
        );
        assert_eq!(self.rev("main^1^"), base);
        assert_eq!(self.rev("main^2^"), base);
        assert_eq!(git(&self.remote, &["rev-list", "--count", "main"]), "4");
        assert_eq!(
            git(&self.remote, &["show", "-s", "--format=%ae", &local]),
            "local@example.test"
        );
        assert_eq!(
            git(&self.remote, &["show", "main:notes"]),
            "local\n2\n3\n4\n5\n6\n7\n8\npeer"
        );
        assert_eq!(git(&self.remote, &["show", "main:journal"]), "left:right");
        assert_eq!(
            git(&self.remote, &["show", "main:both-added"]),
            "local addition"
        );
        assert_eq!(git(&self.remote, &["show", "main:renamed"]), "base");
        let names = git(&self.remote, &["ls-tree", "-r", "--name-only", "main"]);
        assert!(
            !names
                .lines()
                .any(|p| p.ends_with(".saving") || matches!(p, "old name" | "obsolete"))
        );
        assert_eq!(client.contents("/current/peer-only"), b"preserved");
        assert_eq!(client.contents("/current/packet.bin"), LOCAL_BIN);
        assert_eq!(client.read(&pinned), V1);
        client.close(pinned);
        for (rev, expected) in [(&base, V1), (&local, V2), (&peer, PEER), (&merged, V2)] {
            let from_git = git(&self.remote, &["show", &format!("{rev}:{ENGINE}")]);
            assert_eq!(format!("{from_git}\n").as_bytes(), expected);
            assert_eq!(client.contents(&self.snapshot(rev)), expected);
        }
        git(&self.remote, &["fsck", "--full", "--strict"]);
        let root = self.remote.parent().unwrap();
        git(
            root,
            &[
                "clone",
                "--no-local",
                "--single-branch",
                "--branch",
                self.branch(),
                self.url(),
                "verify",
            ],
        );
        let verify = root.join("verify");
        assert_eq!(git(&verify, &["rev-parse", "HEAD"]), merged);
        assert_eq!(fs::read(verify.join("packet.bin")).unwrap(), LOCAL_BIN);
        assert_eq!(build(&verify, true), "2");
        assert_eq!(git(&verify, &["status", "--porcelain"]), "");
        assert_eq!(git(&self.checkout, &["status", "--porcelain"]), "");
        eprintln!(
            "Verified Git history and locked dependency build (1, 9, 2):\n{}",
            git(&self.remote, &["log", "--graph", "--format=%h %s", "main"])
        );
        self.recover_dependency(client, &merged, &verify);
    }

    fn recover_dependency(&self, client: &mut impl Client, base: &str, verify: &Path) {
        // Two independently valid changes to different files. The peer starts
        // using a function that was unused when the local writer removed it.
        self.pull(&self.peer);
        let guard = client.open("/current/journal", libc::O_RDWR).unwrap();
        let updated = b"pub fn api_v2() -> u32 { 3 }\n";
        client.replace(ENGINE, updated);
        // Disconnect the mount before publishing the peer change. Background
        // polling continues even with the journal open for writing.
        let down = self.remote.with_file_name("offline.git");
        git(
            &self.checkout,
            &["remote", "set-url", "origin", down.to_str().unwrap()],
        );

        fs::write(
            self.peer.join("src/main.rs"),
            "fn main() { println!(\"{}\", engine::api_v2() + engine::legacy()); }\n",
        )
        .unwrap();
        assert_eq!(build(&self.peer, true), "9");
        let peer = self.publish("start using legacy API");

        client.close(guard);
        let local = wait_for_commit(&self.checkout, base);
        assert_eq!(git(&self.checkout, &["rev-parse", "HEAD^"]), base);
        assert_eq!(build(&self.checkout, true), "3");
        self.refresh();
        assert_eq!(self.rev("main"), peer);
        git(&self.checkout, &["remote", "set-url", "origin", self.url()]);
        let broken = self.wait_for_push(&peer);
        assert_eq!(
            git(&self.remote, &["show", "-s", "--format=%P", &broken]),
            format!("{local} {peer}")
        );
        self.pull(verify);
        assert_eq!(git(verify, &["rev-parse", "HEAD"]), broken);
        let output = run_app(verify, true);
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success()
                && diagnostic.contains("E0425")
                && diagnostic.contains("legacy"),
            "expected missing legacy function, got {diagnostic}"
        );
        eprintln!("Confirmed E0425 at {broken} after merging two working revisions");

        // Recover just the removed function, preserving both independent edits.
        let history = client.contents(&self.snapshot(&peer));
        let legacy = history
            .split_inclusive(|&b| b == b'\n')
            .find(|line| line.starts_with(b"pub fn legacy("))
            .unwrap();
        let mut fixed = client.contents("/current/engine/src/lib.rs");
        assert_eq!(fixed, updated);
        fixed.extend(legacy);
        client.replace(ENGINE, &fixed);
        let repaired = self.wait_for_push(&broken);
        assert_eq!(self.rev("main^"), broken);
        self.pull(verify);
        assert_eq!(git(verify, &["rev-parse", "HEAD"]), repaired);
        assert_eq!(build(verify, true), "10");
        assert_eq!(client.contents(&self.snapshot(&broken)), updated);
        assert_eq!(client.contents(&self.snapshot(&repaired)), fixed);
        assert_eq!(git(&self.remote, &["rev-list", "--count", "main"]), "8");
        assert_eq!(git(&self.checkout, &["status", "--porcelain"]), "");
        git(&self.remote, &["fsck", "--strict", "--full"]);
        eprintln!("Recovered from history. Locked build returned 10 at {repaired}");
    }
}

fn wait_for_commit(repo: &Path, previous: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let current = git(repo, &["rev-parse", "HEAD"]);
        if current != previous {
            return current;
        }
        assert!(Instant::now() < deadline, "{repo:?} stuck at {previous}");
        thread::sleep(Duration::from_millis(50));
    }
}
