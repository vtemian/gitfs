//! Distinguish fetching a commit from making it visible in current/.
use super::*;

pub fn compare(root: &Path, bins: &[String], rounds: usize) {
    fixture(&root.join("seed"), 128, 12);
    println!("round,engine,detected_ms,closed_ms,visible_ms,writes");
    for round in 0..=rounds {
        for j in 0..2 {
            let i = (round + j) % 2;
            trial(root, &bins[i], round, ["baseline", "candidate"][i]);
        }
    }
}

fn trial(root: &Path, bin: &str, round: usize, engine: &str) {
    let run = root.join("trial");
    fs::create_dir(&run).unwrap();
    let remote = run.join("remote.git");
    let peer = run.join("peer");
    let checkout = run.join("checkout");
    let view = run.join("mount");
    fs::create_dir(&view).unwrap();
    git(&run, &["clone", "-q", "--bare", "../seed", "remote.git"]);
    git(&run, &["clone", "-q", "remote.git", "peer"]);
    let base = git(&peer, &["rev-parse", "HEAD"]);
    let before = fs::read(peer.join("README.md")).unwrap();
    fs::write(peer.join("README.md"), b"peer update").unwrap();
    git(&peer, &["commit", "-qam", "peer change"]);
    let incoming = git(&peer, &["rev-parse", "HEAD"]);
    let options = format!(
        "branch=main,foreground=true,allow_root=false,log=-,sentry_dsn=,repo_path={},\
         merge_timeout=0.15,fetch_timeout=0.15,idle_fetch_timeout=0.15",
        path(&checkout)
    );
    let child = Command::new(bin)
        .arg(&remote)
        .arg(&view)
        .args(["-o", &options])
        .stderr(File::create(run.join("mount.log")).unwrap())
        .spawn()
        .unwrap();
    let mut mount = Mount(child, view.clone());
    let readme = view.join("current/README.md");
    let start = Instant::now();
    while !mounted(&view) || !readme.exists() {
        assert!(start.elapsed().as_secs() < 15 && mount.0.try_wait().unwrap().is_none());
        pause();
    }
    assert_eq!(fs::read(&readme).unwrap(), before);
    let mut writer = Some(File::create(view.join("current/draft")).unwrap());
    writer.as_mut().unwrap().write_all(b"x").unwrap();
    git(&peer, &["push", "-q", "origin", "main"]);
    let start = Instant::now();
    let tracking = checkout.join(".git/refs/remotes/origin/main");
    let mut detected = None;
    let mut closed = None;
    let mut writes = 1;
    let mut next = Duration::from_millis(20);
    let visible = loop {
        let elapsed = start.elapsed();
        assert!(elapsed.as_secs() < 15, "timed out waiting for {engine}");
        if elapsed >= Duration::from_secs(1) && writer.is_some() {
            drop(writer.take());
            closed = Some(start.elapsed());
        } else if elapsed >= next && writer.is_some() {
            let file = writer.as_mut().unwrap();
            file.write_all(b"x").unwrap();
            writes += 1;
            next += Duration::from_millis(20);
        }
        if detected.is_none() {
            if let Ok(id) = fs::read_to_string(&tracking) {
                if id.trim().len() == 40 && id.trim() != base {
                    detected = Some((start.elapsed(), id.trim().to_owned()));
                }
            }
        }
        let bytes = fs::read(&readme).unwrap();
        if bytes == b"peer update" {
            assert!(writer.is_none(), "checkout changed under open writer");
            break start.elapsed();
        }
        assert_eq!(bytes, before);
        pause();
    };
    let tip = wait_push(&remote, &incoming);
    let (detected, observed) = detected.expect("missed tracking ref update");
    assert!(observed == incoming || observed == tip);
    assert_eq!(git(&remote, &["rev-parse", "main^2"]), incoming);
    assert_eq!(git(&remote, &["show", "main:draft"]), "x".repeat(writes));
    assert_eq!(git(&remote, &["show", "main:README.md"]), "peer update");
    assert!(Command::new("fusermount3")
        .arg("-u")
        .arg(&view)
        .status()
        .unwrap()
        .success());
    assert!(mount.0.wait().unwrap().success());
    assert!(!mounted(&view));
    fs::remove_dir_all(run).unwrap();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "{round},{engine},{:.3},{:.3},{:.3},{writes}",
        ms(detected),
        ms(closed.unwrap()),
        ms(visible)
    );
}
