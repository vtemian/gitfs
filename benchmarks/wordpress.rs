//! A full-history control for the WordPress walkthrough, isolated from GitHub.
use super::*;

const HEAD: &str = "aa85e6640dfae24653c34d58bfa7a18a1ae28df7";
const JS: &str = "wp-includes/js/dist/block-editor.js";
const PARTS: &str = "wp-content/themes/twentytwentyfive/parts";
const PHP: &str = "wp-includes/version.php";

fn edit(root: &Path) {
    let parts = root.join(PARTS);
    fs::write(parts.join("search.html"), b"<!-- wp:search /-->\n").unwrap();
    let mut header = fs::OpenOptions::new()
        .append(true)
        .open(parts.join("header.html"))
        .unwrap();
    writeln!(header, "<!-- wp:template-part {{\"slug\":\"search\"}} /-->").unwrap();
}

pub fn compare(root: &Path, seed: &Path, bins: &[String], rounds: usize) {
    let seed = seed.canonicalize().unwrap();
    assert_eq!(git(&seed, &["rev-parse", "HEAD"]), HEAD);
    assert_eq!(git(&seed, &["rev-list", "--count", "HEAD"]), "55162");
    assert_eq!(
        git(&seed, &["ls-tree", "-r", "--name-only", "HEAD"])
            .lines()
            .count(),
        5359
    );
    let expected = root.join("WordPress");
    git(root, &["clone", "-q", path(&seed), "WordPress"]);
    assert_eq!(git(&expected, &["branch", "--show-current"]), "master");
    let source = fs::read(expected.join(JS)).unwrap();
    let index = fs::read(expected.join("index.php")).unwrap();
    let paths: Vec<_> = git(&expected, &["ls-files"])
        .lines()
        .step_by(5)
        .take(1024)
        .map(|p| {
            let len = fs::metadata(expected.join(p)).unwrap().len();
            (p.to_owned(), len)
        })
        .collect();
    assert_eq!(paths.len(), 1024);
    let dates = git(
        &seed,
        &[
            "log",
            "--date=format-local:%Y-%m-%d/%H-%M-%S",
            "--format=%cd %H",
            "-12",
            "--",
            PHP,
        ],
    );
    let snapshots: Vec<_> = dates
        .lines()
        .map(|line| {
            let (date, id) = line.split_once(' ').unwrap();
            let data = Command::new("git")
                .current_dir(&seed)
                .args(["show", &format!("{id}:{PHP}")])
                .output()
                .unwrap();
            assert!(data.status.success());
            (format!("history/{date}-{}/{PHP}", &id[..10]), data.stdout)
        })
        .collect();
    assert_eq!(snapshots.len(), 12);
    edit(&expected);
    for round in 0..=rounds {
        for j in 0..2 {
            let idx = (round + j) % 2;
            let name = ["python", "rust"][idx];
            eprintln!("WordPress round {round}: {name}");
            let remote = root.join("WordPress.git");
            git(
                root,
                &["clone", "-q", "--bare", path(&seed), "WordPress.git"],
            );
            for f in fs::read_dir(remote.join("objects/pack")).unwrap() {
                std::io::copy(
                    &mut File::open(f.unwrap().path()).unwrap(),
                    &mut std::io::sink(),
                )
                .unwrap();
            }
            let view = root.join("wp");
            fs::create_dir(&view).unwrap();
            let cur = view.join("current");
            let log = File::create(root.join(format!("{name}-{round}.log"))).unwrap();
            let mut rows = Vec::new();
            let mut row = |metric: &str, v: f64, work: usize| {
                let unit = if metric == "peak_rss" { "MiB" } else { "ms" };
                rows.push(format!(
                    "5359,55162,{round},{name},{metric},{v:.6},{unit},{work}"
                ));
            };
            let options = concat!(
                "branch=master,foreground=true,allow_root=true,log=-,",
                "merge_timeout=0.3,fetch_timeout=60,idle_fetch_timeout=60,cache_size=800,",
                "committer_name=GitFS,committer_email=gitfs@example.org"
            );
            let start = Instant::now();
            let child = Command::new(&bins[idx])
                .arg(&remote)
                .arg(&view)
                .args(["-o", options])
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap();
            let mut mount = Mount(child, view.clone());
            while fs::read(cur.join("index.php")).ok().as_ref() != Some(&index) {
                assert!(mount.0.try_wait().unwrap().is_none() && start.elapsed().as_secs() < 120);
                pause();
            }
            row("mount", start.elapsed().as_secs_f64() * 1000., 1);
            assert!(mounted(&view));
            let read = || {
                let mut file = open_read(&cur.join(JS));
                let mut buf = vec![0; 4 * 1024 * 1024];
                for chunk in buf.chunks_mut(65536) {
                    file.read_exact(chunk).unwrap();
                }
                assert!(buf == source[..buf.len()]);
            };
            read();
            row(
                "warm_read",
                timed(|| {
                    for _ in 0..8 {
                        read()
                    }
                }),
                32,
            );
            row(
                "history",
                timed(|| {
                    for (file, want) in &snapshots {
                        let got = fs::read(view.join(file)).unwrap();
                        assert!(got == *want, "wrong snapshot {file}");
                    }
                }),
                12,
            );
            row(
                "stat",
                timed(|| {
                    for (p, len) in &paths {
                        let stat = fs::metadata(cur.join(p)).unwrap();
                        assert!(stat.is_file() && stat.len() == *len);
                    }
                }),
                1024,
            );
            let start = Instant::now();
            edit(&cur);
            let new = loop {
                if let Ok(id) = fs::read_to_string(remote.join("refs/heads/master")) {
                    if id.trim() != HEAD {
                        break id.trim().to_owned();
                    }
                }
                assert!(start.elapsed().as_secs() < 90, "no push");
                pause()
            };
            row("theme_push", start.elapsed().as_secs_f64() * 1000., 1);
            verify(&remote, &expected, HEAD, &new);
            row("peak_rss", mem(mount.0.id(), "VmHWM:"), 0);
            let elapsed = timed(|| {
                assert!(Command::new("fusermount3")
                    .arg("-u")
                    .arg(&view)
                    .status()
                    .unwrap()
                    .success());
                assert!(mount.0.wait().unwrap().success());
            });
            assert!(!mounted(&view));
            assert_eq!(git(&remote, &["rev-parse", "HEAD"]), new);
            row("unmount", elapsed, 1);
            for r in rows {
                println!("{r}")
            }
            fs::remove_dir(&view).unwrap();
            fs::remove_dir_all(remote).unwrap();
        }
    }
}
