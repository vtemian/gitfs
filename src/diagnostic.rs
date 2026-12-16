//! Only fixed messages cross the control socket. Remote errors, Git stderr
//! and helper output can contain passwords, signed URLs or terminal escapes.
use git2::{Error, ErrorCode};
use std::fmt;

#[derive(Clone, Copy, Debug)]
pub struct Issue(pub &'static str, pub &'static str);

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed: {}", self.0, self.1)
    }
}
impl std::error::Error for Issue {}

const AUTH: &str = "authentication denied, check your SSH key or Git credential helper";
const MISSING: &str = "check that the remote repository and branch exist and are accessible";
const REJECTED: &str = "remote rejected the update, check push permissions and branch protection";

impl Issue {
    pub fn git(action: &'static str, error: &Error) -> Self {
        let hint = match error.code() {
            ErrorCode::Auth => AUTH,
            ErrorCode::NotFound | ErrorCode::UnbornBranch => MISSING,
            ErrorCode::Certificate => "verify the server certificate or SSH host key",
            ErrorCode::NotFastForward => "the remote advanced, fetch and integrate before pushing",
            ErrorCode::Locked => "check for another Git process holding a repository lock",
            _ => return Self::output(action, error.message().as_bytes()),
        };
        Self(action, hint)
    }

    pub fn output(action: &'static str, stderr: &[u8]) -> Self {
        let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
        let hint = if text.contains("upload new objects to public fork") {
            "this public fork blocks new LFS objects, use a remote that allows LFS uploads"
        } else if text.contains("authentication failed")
            || text.contains("permission denied (publickey")
            || text.contains("http 401")
        {
            AUTH
        } else if text.contains("remote rejected") || text.contains("protected branch") {
            REJECTED
        } else if text.contains("could not resolve")
            || text.contains("failed to connect")
            || text.contains("connection refused")
            || text.contains("timed out")
        {
            "cannot reach the remote, check network access and DNS"
        } else if text.contains("no space left") {
            "free disk space in the checkout and retry"
        } else if text.contains("not a git command") && action.starts_with("Git LFS") {
            "install git-lfs and verify git lfs version"
        } else if action.starts_with("Git LFS") {
            "check git-lfs, LFS endpoint access and storage quota"
        } else if action == "push" {
            "check connectivity, write access and branch protection"
        } else {
            MISSING
        };
        Self(action, hint)
    }

    pub fn sync(err: &anyhow::Error, fallback: Self) -> Self {
        err.downcast_ref::<Self>().copied().unwrap_or(fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_relay_remote_text() {
        let secret = "https://user:token@example.test/path?signed=secret";
        for (msg, hint) in [
            ("cannot upload new objects to public fork", "public fork"),
            ("authentication failed", "credential helper"),
            ("failed to connect", "network"),
            ("unexpected response", "quota"),
        ] {
            let stderr = format!("{msg} {secret}\nERR injected");
            let issue = Issue::output("Git LFS upload", stderr.as_bytes());
            assert!(issue.1.contains(hint));
            assert!(
                !issue.to_string().contains("token") && !issue.to_string().contains("injected")
            );
        }
    }
}
