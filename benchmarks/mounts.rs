//! rustc --edition 2024 -O benchmarks/mounts.rs -o mounts
//! mounts BINARY REFERENCE.git REMOTE TRIAL {baseline|full|shallow}
//! mounts --series BASELINE CANDIDATE REFERENCE.git {github|local}
//! Run in a disposable directory. REFERENCE is a full copy of the fork.
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

const BRANCH: &str = "gitfs-220";
const FILE: &str = "wp-settings.php";
fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}");
    out.stdout
}
fn query(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(git(dir, args)).unwrap().trim().to_owned()
}
struct Mount(PathBuf, Child);
impl Drop for Mount {
    fn drop(&mut self) {
        if self.1.try_wait().unwrap().is_none() {
            let _ = Command::new("fusermount3").arg("-u").arg(&self.0).status();
            let _ = self.1.kill();
            let _ = self.1.wait();
        }
    }
}
const URL: &str = "https://github.com/vtemian/WordPress.git";

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    if let [flag, baseline, candidate, reference, source] = args.as_slice()
        && flag == "--series"
    {
        let local = fs::canonicalize(reference).unwrap();
        let (remote, orders): (&str, &[&str]) = match source.as_str() {
            "local" => (
                local.to_str().unwrap(),
                &["BFS", "BFS", "SFB", "FSB", "BSF", "SBF", "FBS"],
            ),
            "github" => (URL, &["BS", "BS", "SB", "BS", "SB", "BS"]),
            _ => panic!("expected local or github"),
        };
        println!(
            "source,trial,mode,phase,mount_ms,history_root_ms,unmount_ms,checkout_bytes,snapshots,tip"
        );
        for (trial, order) in orders.iter().enumerate() {
            for mode in order.chars() {
                let (bin, name) = match mode {
                    'B' => (baseline, "baseline"),
                    'F' => (candidate, "full"),
                    'S' => (candidate, "shallow"),
                    _ => unreachable!(),
                };
                let result = Command::new(env::current_exe().unwrap())
                    .args([bin, reference, remote, &trial.to_string(), name])
                    .status()
                    .unwrap();
                assert!(result.success(), "{name} trial {trial} failed");
            }
        }
        return;
    }
    let [bin, reference, remote, trial, mode] = args.as_slice() else {
        panic!("expected BINARY REFERENCE REMOTE TRIAL MODE")
    };
    let reference = Path::new(reference);
    let tip = query(reference, &["rev-parse", BRANCH]);
    let bytes = git(reference, &["show", &format!("{tip}:{FILE}")]);
    let history = if mode == "shallow" {
        1
    } else {
        query(reference, &["rev-list", "--count", BRANCH])
            .parse::<usize>()
            .unwrap()
    };
    let dir = env::current_dir()
        .unwrap()
        .join(format!("trial-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mount = dir.join("wp");
    fs::create_dir(&mount).unwrap();
    let storage = dir.join("checkout");
    let extra = match mode.as_str() {
        "baseline" => format!("repo_path={}", storage.display()),
        "full" => format!("cache_dir={}", storage.display()),
        "shallow" => format!("cache_dir={},depth=1", storage.display()),
        _ => panic!(),
    };
    let opts = format!(
        "ro,branch={BRANCH},foreground=true,fetch_timeout=600,idle_fetch_timeout=600,log=-,sentry_dsn=,{extra}"
    );
    let mut previous = None;
    for phase in ["fresh", "reuse"] {
        let start = Instant::now();
        let mut m = Mount(
            mount.clone(),
            Command::new(bin)
                .arg(remote)
                .arg(&mount)
                .args(["-o", &opts])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
        let target = mount.join("current").join(FILE);
        while !target.is_file() {
            assert!(
                m.1.try_wait().unwrap().is_none() && start.elapsed().as_secs() < 420,
                "mount failed"
            );
            thread::sleep(Duration::from_millis(2));
        }
        let data = fs::read(&target).unwrap();
        let ready = start.elapsed();
        assert_eq!(data, bytes);
        let t = Instant::now();
        let days = fs::read_dir(mount.join("history"))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let first = t.elapsed();
        assert!(
            fs::read_to_string("/proc/self/mountinfo")
                .unwrap()
                .lines()
                .any(|l| l.contains(&format!(" {} ", mount.display()))
                    && l.contains(" - fuse.gitfs "))
        );
        let checkout = if mode == "baseline" {
            storage.clone()
        } else {
            let dirs = storage
                .read_dir()
                .unwrap()
                .map(|d| d.unwrap().path())
                .filter(|p| p.join(".git").is_dir())
                .collect::<Vec<_>>();
            assert_eq!(dirs.len(), 1);
            dirs[0].clone()
        };
        use std::os::unix::fs::MetadataExt;
        let inode = fs::metadata(checkout.join(".git/gitfs.lock"))
            .unwrap()
            .ino();
        if let Some(old) = previous {
            assert_eq!(inode, old);
        }
        previous = Some(inode);
        assert_eq!(query(&checkout, &["rev-parse", "HEAD"]), tip);
        assert_eq!(
            query(&checkout, &["rev-list", "--count", "HEAD"]),
            history.to_string()
        );
        assert_eq!(checkout.join(".git/shallow").exists(), mode == "shallow");
        let mut n = 0;
        let mut found = false;
        for day in days {
            for entry in fs::read_dir(day.path()).unwrap() {
                let entry = entry.unwrap();
                n += 1;
                if entry.file_name().to_str().unwrap().ends_with(&tip[..10]) {
                    assert_eq!(fs::read(entry.path().join(FILE)).unwrap(), bytes);
                    assert!(fs::read_dir(entry.path().join("wp-content")).is_ok());
                    found = true;
                }
            }
        }
        assert_eq!(n, history);
        assert!(found);
        let status = Command::new(bin)
            .arg("status")
            .arg(&mount)
            .output()
            .unwrap();
        assert!(
            status.status.success()
                && String::from_utf8_lossy(&status.stdout)
                    .contains(&format!("Origin: {tip} (0 ahead, 0 behind)"))
        );
        let du = Command::new("du")
            .args(["-sb"])
            .arg(&checkout)
            .output()
            .unwrap();
        assert!(du.status.success());
        let size = String::from_utf8(du.stdout)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap();
        let t = Instant::now();
        assert!(
            Command::new("fusermount3")
                .arg("-u")
                .arg(&mount)
                .status()
                .unwrap()
                .success()
        );
        assert!(m.1.wait().unwrap().success());
        let stop = t.elapsed();
        assert!(!target.exists());
        let source = if remote == URL { "github" } else { "local" };
        println!(
            "{source},{trial},{mode},{phase},{:.3},{:.3},{:.3},{size},{n},{tip}",
            ready.as_secs_f64() * 1000.,
            first.as_secs_f64() * 1000.,
            stop.as_secs_f64() * 1000.
        );
        std::io::stdout().flush().unwrap();
    }
    fs::remove_dir_all(dir).unwrap();
}
