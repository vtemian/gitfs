//! Deliberately adversarial timings. Each case gets its own fresh repository.
use super::*;

fn value(remote: &Path) -> String {
    git(remote, &["show", "main:memory/next.md"])
}
fn wait_note(remote: &Path, expected: &str) {
    until("publish note", || value(remote) == expected);
    verify(remote, expected);
}
fn updates(remote: &Path) -> usize {
    git(remote, &["rev-list", "--count", "main"])
        .parse::<usize>()
        .unwrap()
        - 1
}
fn finish(mut writer: Host, remote: &Path, expected: &str) {
    writer.stop();
    verify(remote, expected);
    git(remote, &["fsck", "--full"]);
}
fn remember(writer: &Host, note: &str) {
    check(writer.agent("remember").arg(note));
}
fn stream(writer: Host, remote: &Path) -> String {
    let mut agent = writer.launch(&["stream"], "open");
    sleep(Duration::from_millis(2250));
    let partial = value(remote);
    assert!(partial == SEED || partial == "Review the ");
    agent.stdin.take().unwrap().write_all(b"close\n").unwrap();
    assert!(agent.wait().unwrap().success());
    let complete = "Review the checkout flow";
    wait_note(remote, complete);
    let result = if partial == SEED {
        "previous_complete_note"
    } else {
        "incomplete_note"
    };
    writer.recall(complete);
    finish(writer, remote, complete);
    result.into()
}
fn burst(writer: Host, remote: &Path) -> String {
    let start = Instant::now();
    for i in 0..12 {
        sleep(Duration::from_millis(250 * i).saturating_sub(start.elapsed()));
        remember(&writer, &format!("Checked case {i}"));
    }
    let during = updates(remote);
    wait_note(remote, "Checked case 11");
    let revisions = git(remote, &["rev-list", "main"]);
    for id in revisions.lines().take(updates(remote)) {
        let note = git(remote, &["show", &format!("{id}:{NOTE}")]);
        assert!((0..12).any(|n| note == format!("Checked case {n}")));
    }
    finish(writer, remote, "Checked case 11");
    format!("{during}_published_before_quiet")
}
fn crash(mut writer: Host, remote: &Path) -> String {
    remember(&writer, HANDOFF);
    writer.kill_loop();
    if writer.fuse {
        check(Command::new("umount").arg(writer.dir.join("sandbox/memory")));
        writer.bound = false;
        check(
            Command::new("fusermount3")
                .arg("-u")
                .arg(writer.dir.join("mnt")),
        );
        writer.mounted = false;
    }
    let repo = writer.dir.join("repo");
    verify(remote, SEED);
    assert_eq!(
        git(&repo, &["rev-parse", "HEAD"]),
        git(remote, &["rev-parse", "main"])
    );
    assert_eq!(
        fs::read_to_string(repo.join(NOTE)).unwrap(),
        format!("{HANDOFF}\n")
    );
    let result = if writer.fuse {
        let out = Command::new("timeout")
            .args(["5", "gitfs"])
            .arg(remote)
            .arg(writer.dir.join("mnt"))
            .args([
                "-o",
                &format!("foreground=true,repo_path={}", repo.display()),
            ])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("unsynchronized work") && !out.status.success(),
            "{out:?}"
        );
        fs::write(writer.dir.join("restart.log"), out.stderr).unwrap();
        // Confirm that the retained copy is recoverable, without resetting it.
        git(&repo, &["add", "--", NOTE]);
        git(&repo, &["commit", "-qm", "Recover the retained note"]);
        git(&repo, &["push", "-q", "origin", "main"]);
        "manual_recovery"
    } else {
        writer.child = Command::new("sh")
            .args(["periodic.sh", "writer"])
            .arg(&repo)
            .process_group(0)
            .spawn()
            .unwrap();
        "automatic_recovery"
    };
    wait_note(remote, HANDOFF);
    if writer.fuse {
        // This service was intentionally killed and already unmounted.
        git(remote, &["fsck", "--full"]);
    } else {
        finish(writer, remote, HANDOFF);
    }
    result.into()
}
fn outage(writer: Host, remote: &Path, conflict: bool) -> String {
    let away = remote.with_extension("offline");
    let repo = writer.dir.join("repo");
    fs::rename(remote, &away).unwrap();
    remember(&writer, HANDOFF);
    // Both must commit locally even without a reachable upstream.
    until("offline commit", || {
        git(&repo, &["show", "HEAD:memory/next.md"]) == HANDOFF
    });
    verify(&away, SEED);
    let other = "Wait for the gateway logs";
    if conflict {
        let peer = writer.dir.join("peer");
        git(
            &writer.dir,
            &["clone", "-q", away.to_str().unwrap(), "peer"],
        );
        fs::write(peer.join(NOTE), format!("{other}\n")).unwrap();
        git(
            &peer,
            &["commit", "-qam", "Another agent changed the same line"],
        );
        git(&peer, &["push", "-q", "origin", "main"]);
        verify(&away, other);
    }
    // Leave the remote unavailable through at least one attempted push.
    sleep(Duration::from_millis(300));
    fs::rename(&away, remote).unwrap();
    if !conflict {
        wait_note(remote, HANDOFF);
        finish(writer, remote, HANDOFF);
        return "automatic_retry".into();
    }
    sleep(Duration::from_millis(3600));
    let observed = value(remote);
    if observed == HANDOFF {
        assert_eq!(git(remote, &["show", "main^2:memory/next.md"]), other);
        assert_eq!(git(remote, &["show", "main^1:memory/next.md"]), HANDOFF);
        finish(writer, remote, HANDOFF);
        "local_wins_merge".into()
    } else {
        assert_eq!(observed, other);
        writer.recall(HANDOFF);
        assert!(fs::read_to_string(writer.dir.join("host.log"))
            .unwrap()
            .contains("rejected"));
        finish(writer, remote, other);
        "push_rejected_local_retained".into()
    }
}
fn run_one(root: &Path, kind: &str, engine: &str, round: usize) {
    let remote = remote(root, &format!("{kind}-{round}-{engine}"));
    let writer = Host::start(&remote, "writer", engine == "gitfs", false);
    writer.recall(SEED);
    let result = match kind {
        "open" => stream(writer, &remote),
        "burst" => burst(writer, &remote),
        "crash" => crash(writer, &remote),
        "offline" => outage(writer, &remote, false),
        "conflict" => outage(writer, &remote, true),
        _ => unreachable!(),
    };
    println!(
        "{round},{engine},{kind},{result},{},{}",
        updates(&remote),
        git(&remote, &["rev-parse", "main"])
    );
    std::io::stdout().flush().unwrap();
}
pub fn run(root: &Path, rounds: usize) {
    println!("round,engine,case,observed,remote_commits,verified_tip");
    for i in 0..rounds {
        for kind in ["crash", "open", "burst", "offline", "conflict"] {
            for j in 0..2 {
                run_one(root, kind, ["gitfs", "git"][(i + j) % 2], i + 1);
            }
        }
    }
}
