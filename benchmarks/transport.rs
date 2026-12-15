//! Run only under unshare -n with the loopback interface up.
use super::*;

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn compare(root: &Path, files: usize, commits: usize, rounds: usize) {
    // receive-pack is deliberately confined to a fresh network namespace.
    assert_ne!(
        fs::read_link("/proc/self/ns/net").unwrap(),
        fs::read_link("/proc/1/ns/net").unwrap()
    );
    let net = fs::read_to_string("/proc/self/net/dev").unwrap();
    let interfaces: Vec<_> = net
        .lines()
        .skip(2)
        .map(|l| l.split_once(':').unwrap().0.trim())
        .collect();
    assert_eq!(interfaces, ["lo"]);
    // Avoid reusing a TCP endpoint still in TIME_WAIT from another size.
    let port = 19418 + commits;
    let endpoint = format!("0100007F:{port:04X}");
    let mut server = Daemon(
        Command::new(Path::new(&git(root, &["--exec-path"])).join("git-daemon"))
            .current_dir(root)
            .args([
                "--listen=127.0.0.1",
                &format!("--port={port}"),
                "--export-all",
                "--enable=receive-pack",
                &format!("--base-path={}", path(root)),
                path(root),
            ])
            .spawn()
            .unwrap(),
    );
    let t = Instant::now();
    while !fs::read_to_string("/proc/self/net/tcp")
        .unwrap()
        .lines()
        .any(|l| {
            let f: Vec<_> = l.split_whitespace().collect();
            f.get(1) == Some(&endpoint.as_str()) && f.get(3) == Some(&"0A")
        })
    {
        assert!(server.0.try_wait().unwrap().is_none() && t.elapsed().as_secs() < 5);
        pause();
    }
    let seed = root.join("seed");
    let remote = root.join("remote.git");
    let peer = root.join("peer");
    for round in 0..=rounds {
        for j in 0..2 {
            git(root, &["clone", "-q", "--bare", "seed", "remote.git"]);
            let idx = (round + j) % 2;
            let name = ["file", "tcp"][idx];
            let url = if idx == 0 {
                format!("file://{}", path(&remote))
            } else {
                format!("git://127.0.0.1:{port}/remote.git")
            };
            let clone = timed(|| {
                git(root, &["clone", "-q", &url, "peer"]);
            });
            let old = git(&seed, &["rev-parse", "HEAD"]);
            assert_eq!(git(&peer, &["rev-parse", "HEAD"]), old);
            assert!(git(&peer, &["status", "--porcelain"]).is_empty());
            fs::write(peer.join("README.md"), "Published revision\n").unwrap();
            git(&peer, &["commit", "-qam", "Publish"]);
            let push = timed(|| {
                git(&peer, &["push", "-q", "origin", "main"]);
            });
            let new = git(&peer, &["rev-parse", "HEAD"]);
            verify(&remote, &peer, &old, &new);
            assert_eq!(
                git(&remote, &["show", "HEAD:README.md"]),
                "Published revision"
            );
            for (metric, value) in [("clone", clone), ("push", push)] {
                println!("{files},{commits},{round},{name},{metric},{value:.6},ms,1");
            }
            fs::remove_dir_all(&peer).unwrap();
            fs::remove_dir_all(&remote).unwrap();
        }
    }
}
