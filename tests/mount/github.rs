//! Opt-in. Use an initialized, dedicated GitHub sandbox with push and delete access.
use super::{Project, git, merge_and_build, roundtrip, seeded_project};
use std::panic;

fn github_url() -> String {
    let repo = std::env::var("GITFS_GITHUB_REPO").expect("set GITFS_GITHUB_REPO=owner/repo");
    let (owner, name) = repo.split_once('/').expect("expected owner/repo");
    for part in [owner, name] {
        assert!(
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
            "invalid GitHub repository"
        );
    }
    format!("git@github.com:{repo}.git")
}

fn run(mut project: Project, url: String, exercise: fn(&Project)) {
    // An empty repository could make our first push the undeletable default branch.
    let head = git(&project.peer, &["ls-remote", "--symref", &url, "HEAD"]);
    assert!(
        head.starts_with("ref: refs/heads/"),
        "initialize the sandbox with a README first"
    );
    let id = project
        .mount
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    let branch = format!(
        "gitfs-e2e/{}-{}",
        std::process::id(),
        id.trim_start_matches(".tmp")
    );
    let reference = format!("refs/heads/{branch}");
    eprintln!("Testing {url} on {reference}");
    git(&project.peer, &["remote", "set-url", "origin", &url]);
    project.upstream = Some((url, branch));
    // The empty lease requires the branch to be absent, even on a name collision.
    git(
        &project.peer,
        &[
            "push",
            &format!("--force-with-lease={reference}:"),
            "origin",
            &format!("HEAD:{reference}"),
        ],
    );

    let result = panic::catch_unwind(|| exercise(&project));
    // Only delete a tip produced by one of this run's writers. The lease
    // protects against another update between ls-remote and the deletion.
    let remote = git(&project.peer, &["ls-remote", "origin", &reference]);
    let tip = remote
        .split_whitespace()
        .next()
        .expect("test branch disappeared");
    assert!(
        [&project.peer, &project.checkout]
            .iter()
            .any(|repo| repo.join(".git").is_dir() && git(repo, &["rev-parse", "HEAD"]) == tip),
        "unexpected tip {tip}, leaving {reference} untouched"
    );
    git(
        &project.peer,
        &[
            "push",
            &format!("--force-with-lease={reference}:{tip}"),
            "origin",
            &format!(":{reference}"),
        ],
    );
    eprintln!("Deleted {reference}");
    if let Err(err) = result {
        panic::resume_unwind(err);
    }
}

#[test]
#[ignore = "writes a disposable branch to a GitHub sandbox over SSH"]
fn mounted_roundtrip() {
    let url = github_url();
    run(seeded_project(), url, roundtrip);
}

#[test]
#[ignore = "writes a disposable branch to a GitHub sandbox over SSH"]
fn mounted_merge_and_locked_dependency_build() {
    let url = github_url();
    run(Project::new(), url, merge_and_build);
}

#[test]
fn cleans_up_after_failure_without_moving_default_branch() {
    let sandbox = seeded_project();
    let before = git(&sandbox.remote, &["show-ref"]);
    let url = sandbox.remote.to_str().unwrap().to_owned();
    let failure = panic::catch_unwind(|| {
        run(Project::new(), url, |p| {
            p.refresh();
            panic!("simulated failure after push");
        })
    })
    .unwrap_err();
    assert_eq!(
        failure.downcast_ref::<&str>(),
        Some(&"simulated failure after push")
    );
    assert_eq!(git(&sandbox.remote, &["show-ref"]), before);
}
