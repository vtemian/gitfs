//! Use Git for shallow transfers. libgit2 1.7 can drop .git/shallow on
//! an incremental fetch, leaving missing parents on the next mount.
//! libgit2 still populates the working tree, keeping LFS pointers intact.
use crate::{
    config::{Config, Credentials},
    diagnostic::Issue,
    repository::Endpoint,
    startup,
};
use anyhow::{Context, Result, ensure};
use git2::{Repository, build::CheckoutBuilder};
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
};

pub fn needs_git(cfg: &Config) -> bool {
    if cfg.depth > 0 {
        return true;
    }
    if !Path::new(&cfg.remote).is_absolute() && !cfg.remote.starts_with("file://") {
        return false;
    }
    let path = url::Url::parse(&cfg.remote)
        .ok()
        .and_then(|u| u.to_file_path().ok())
        .unwrap_or_else(|| cfg.remote.clone().into());
    path.join("shallow").is_file() || path.join(".git/shallow").is_file()
}

fn git(url: &str, cred: &Credentials) -> Result<Command> {
    let mut cmd = Command::new("git");
    cmd.env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "file:git:ssh:https:http")
        .args(["-c", "gc.auto=0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if !cred.ssh_user.is_empty() || cred.ssh_key.is_some() {
        let mut ssh = String::from("ssh -o BatchMode=yes");
        if !cred.ssh_user.is_empty() {
            cmd.env("GITFS_SSH_USER", &cred.ssh_user);
            ssh.push_str(r#" -l "$GITFS_SSH_USER""#);
        }
        if let Some(key) = &cred.ssh_key {
            cmd.env("GITFS_SSH_KEY", key);
            ssh.push_str(r#" -o IdentitiesOnly=yes -i "$GITFS_SSH_KEY""#);
        }
        cmd.env("GIT_SSH_COMMAND", ssh);
    }
    if !cred.password.is_empty() && (url.starts_with("https://") || url.starts_with("http://")) {
        // Git's helper protocol is line based. Never interpolate secrets into
        // shell source, a URL, a command argument or the checkout's config.
        ensure!(
            !cred.username.contains(['\n', '\r']) && !cred.password.contains(['\n', '\r']),
            "invalid HTTP credentials"
        );
        let helper = r#"credential.helper=!f() {
            if test "$1" = get; then
                printf 'username=%s\npassword=%s\n' "$GITFS_HTTP_USER" "$GITFS_HTTP_PASSWORD"
            fi
        }; f"#;
        cmd.env("GITFS_HTTP_USER", &cred.username)
            .env("GITFS_HTTP_PASSWORD", &cred.password)
            .args(["-c", "credential.helper=", "-c", helper]);
    }
    Ok(cmd)
}

pub fn clone(cfg: &Config, path: &Path) -> Result<Repository> {
    let mut cmd = git(&cfg.remote, &cfg.credentials)?;
    cmd.args([
        "clone",
        "--no-local",
        "--no-checkout",
        "--single-branch",
        "--no-tags",
        "--branch",
        &cfg.branch,
    ]);
    if cfg.depth > 0 {
        cmd.arg("--depth").arg(cfg.depth.to_string());
    }
    startup::phase(startup::FETCH);
    if startup::enabled() {
        // Git stays quiet without a terminal unless asked for progress.
        // The parser needs the untranslated phase names.
        cmd.arg("--progress").env("LC_ALL", "C");
    }
    let mut child = cmd
        .arg("--")
        .arg(&cfg.remote)
        .arg(path)
        .spawn()
        .context("starting git clone for shallow repository")?;
    // Stdout is discarded, so draining stderr to its end cannot deadlock.
    let stderr = watch(child.stderr.take().context("missing git stderr")?);
    if !child.wait()?.success() {
        return Err(Issue::output("shallow clone", &stderr))
            .with_context(|| format!("could not clone branch {}", cfg.branch));
    }
    let repo = Repository::open(path)?;
    let mut checkout = CheckoutBuilder::new();
    checkout
        .force()
        .progress(|_, done, total| startup::checkout(done, total));
    repo.checkout_head(Some(&mut checkout))?;
    Ok(repo)
}

// Git separates progress updates with carriage returns. Turn them into
// startup steps and keep every other line for diagnosing a failure.
fn watch(mut stderr: impl Read) -> Vec<u8> {
    let (mut kept, mut line, mut buf) = (Vec::new(), Vec::new(), [0; 4096]);
    let mut end = |line: &mut Vec<u8>| {
        match startup::git_line(line) {
            Some(step) => startup::step(step),
            None if line.is_empty() => {}
            None => {
                kept.extend_from_slice(line);
                kept.push(b'\n');
            }
        }
        line.clear();
    };
    loop {
        let n = match stderr.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        for &byte in &buf[..n] {
            match byte {
                b'\r' | b'\n' => end(&mut line),
                _ => line.push(byte),
            }
        }
    }
    end(&mut line);
    kept
}

pub fn fetch(repo: &Repository, cfg: &Config, endpoint: &Endpoint, spec: &str) -> Result<bool> {
    if !repo.is_shallow() {
        return Ok(false);
    }
    // Keep the original shallow boundary. Reapplying --depth here would
    // disconnect local work from new upstream commits.
    let output = git(
        endpoint.alternate.unwrap_or(&cfg.remote),
        &endpoint.credentials,
    )?
    .current_dir(repo.workdir().context("missing checkout")?)
    .args([
        "fetch",
        "--no-tags",
        "--no-recurse-submodules",
        endpoint.alternate.unwrap_or("origin"),
        spec,
    ])
    .output()
    .context("starting git fetch for shallow checkout")?;
    if !output.status.success() {
        return Err(Issue::output("fetch", &output.stderr).into());
    }
    Ok(true)
}
