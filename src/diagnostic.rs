//! Only fixed messages cross the control socket. Remote errors, Git stderr
//! and helper output can contain passwords, signed URLs or terminal escapes.
use git2::{Error, ErrorClass, ErrorCode};
use std::fmt;

#[derive(Clone, Copy, Debug)]
pub enum Issue {
    Connection(&'static str),
    Failure(&'static str, &'static str),
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (action, hint) = match self {
            Self::Connection(action) => (*action, NETWORK),
            Self::Failure(action, hint) => (*action, *hint),
        };
        write!(f, "{action} failed: {hint}")
    }
}
impl std::error::Error for Issue {}

const NETWORK: &str = "cannot reach the remote, check network access and DNS";
const AUTH: &str = "authentication denied, check your SSH key or Git credential helper";
const MISSING: &str = "check that the remote repository and branch exist and are accessible";
const REJECTED: &str = "remote rejected the update, check push permissions and branch protection";

impl Issue {
    pub fn push_result(result: Result<(), Error>, rejected: bool) -> Result<(), Self> {
        if rejected {
            return Err(Self::Failure("push", REJECTED));
        }
        result.map_err(|error| Self::git("push", &error))
    }

    pub fn git(action: &'static str, error: &Error) -> Self {
        let hint = match error.code() {
            ErrorCode::Auth => AUTH,
            ErrorCode::NotFound | ErrorCode::UnbornBranch => MISSING,
            ErrorCode::Certificate => "verify the server certificate or SSH host key",
            ErrorCode::NotFastForward => "the remote advanced, fetch and integrate before pushing",
            ErrorCode::Locked => "check for another Git process holding a repository lock",
            ErrorCode::GenericError | ErrorCode::Eof if transport_failure(error) => {
                return Self::Connection(action);
            }
            _ => return Self::diagnose(action, error.message().as_bytes(), false),
        };
        Self::Failure(action, hint)
    }

    pub fn output(action: &'static str, stderr: &[u8]) -> Self {
        Self::diagnose(action, stderr, true)
    }

    fn diagnose(action: &'static str, stderr: &[u8], command: bool) -> Self {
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
        } else if command
            && (command_connection_failure(&text)
                || (action.starts_with("Git LFS ") && text.lines().any(lfs_connection_failure)))
        {
            return Self::Connection(action);
        } else if text.contains("could not resolve")
            || text.contains("failed to connect")
            || text.contains("connection refused")
            || text.contains("timed out")
        {
            NETWORK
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
        Self::Failure(action, hint)
    }

    pub fn sync(err: &anyhow::Error, fallback: Self) -> Self {
        err.downcast_ref::<Self>().copied().unwrap_or(fallback)
    }
}

// Do not treat arbitrary server messages or a rejection callback as an outage.
// libgit2 uses generic error codes even for DNS and socket failures.
fn transport_failure(error: &Error) -> bool {
    let msg = error.message().to_ascii_lowercase();
    match error.class() {
        ErrorClass::Os | ErrorClass::Net => {
            msg.starts_with("failed to connect to ")
                || msg.starts_with("failed to resolve address for ")
                || msg.starts_with("error receiving data from socket")
                || msg == "early eof"
        }
        ErrorClass::Ssh => {
            msg.starts_with("ssh could not read data:")
                || msg.starts_with("ssh could not write data:")
        }
        ErrorClass::Http => msg == "unexpected eof",
        ErrorClass::Ssl => msg == "ssl error: received early eof",
        _ => false,
    }
}

// Git runs as a subprocess for shallow fetches. Only recognize local
// connection diagnostics, never "remote: ..." output or a generic exit code.
fn command_connection_failure(text: &str) -> bool {
    text.lines().any(|line| {
        line.starts_with("ssh: could not resolve hostname ")
            || line.starts_with("ssh: connect to host ")
            || (line.starts_with("fatal: unable to access ")
                && [
                    ": failed to connect to ",
                    ": could not resolve host:",
                    ": connection timed out",
                ]
                .iter()
                .any(|s| line.contains(s)))
    })
}

// LFS wraps the SSH or Go HTTP client's local diagnostic in a batch error.
// Smudge also prepends the missing object's description. Don't search an
// arbitrary server response for words like "timeout" or "dial tcp".
fn lfs_connection_failure(line: &str) -> bool {
    let message = if line.starts_with("error downloading object: <unknown file> ") {
        line.split_once("): batch ").map(|(_, m)| m)
    } else {
        line.strip_prefix("batch ")
    };
    let Some(message) = message else { return false };
    if let Some(ssh) = message.strip_prefix("request: ssh: ") {
        return ssh.starts_with("connect to host ")
            || ssh.starts_with("could not resolve hostname ");
    }
    let Some((_, cause)) = message
        .strip_prefix("response: post \"")
        .and_then(|m| m.split_once("\": dial tcp"))
    else {
        return false;
    };
    if let Some(lookup) = cause.strip_prefix(": lookup ") {
        return lookup.ends_with(": no such host") || lookup.ends_with(": i/o timeout");
    }
    let Some(cause) = cause.strip_prefix(' ') else {
        return false;
    };
    cause.ends_with(": connect: connection refused")
        || cause.ends_with(": connect: network is unreachable")
        || cause.ends_with(": connect: connection timed out")
        || cause.ends_with(": i/o timeout")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejected_ref_takes_precedence_over_the_transfer_result() {
        let disconnect = || Error::new(ErrorCode::Eof, ErrorClass::Net, "early EOF");
        for result in [
            Ok(()),
            Err(Error::from_str("callback failed")),
            Err(disconnect()),
        ] {
            assert!(matches!(
                Issue::push_result(result, true),
                Err(Issue::Failure("push", REJECTED))
            ));
        }
        assert!(matches!(
            Issue::push_result(Err(disconnect()), false),
            Err(Issue::Connection("push"))
        ));
    }

    #[test]
    fn only_transport_failures_are_eligible_for_failover() {
        use ErrorClass::*;
        use ErrorCode::*;
        for (code, class, text, expected) in [
            (
                GenericError,
                Os,
                "failed to connect to example: Connection refused",
                true,
            ),
            (
                GenericError,
                Net,
                "failed to resolve address for example: unavailable",
                true,
            ),
            (
                GenericError,
                Ssh,
                "SSH could not read data: Socket error",
                true,
            ),
            (Eof, Net, "early EOF", true),
            (
                GenericError,
                Callback,
                "failed to connect to example",
                false,
            ),
            (Auth, Ssh, "authentication failed", false),
            (Certificate, Ssl, "invalid certificate", false),
            (NotFastForward, Net, "early EOF", false),
            (GenericError, Ssh, "remote rejected update", false),
        ] {
            let error = Error::new(code, class, text);
            let issue = Issue::git("push", &error);
            assert_eq!(matches!(issue, Issue::Connection(_)), expected, "{issue}");
        }
        for (text, expected) in [
            (
                "ssh: connect to host example port 22: Connection refused",
                true,
            ),
            (
                "fatal: unable to access 'https://example/': Could not resolve host: example",
                true,
            ),
            ("remote: failed to connect to a hook", false),
            ("fatal: Could not read from remote repository.", false),
            (
                "ssh: connect to host example port 22: timed out\nremote rejected",
                false,
            ),
        ] {
            let issue = Issue::output("fetch", text.as_bytes());
            assert_eq!(matches!(issue, Issue::Connection(_)), expected, "{issue}");
        }
    }

    #[test]
    fn lfs_retries_only_local_batch_connection_failures() {
        for (text, retry) in [
            (
                "batch request: ssh: connect to host host port 22: Connection refused: exit status 255",
                true,
            ),
            (
                "batch response: Post \"https://host/path\": dial tcp 127.0.0.1:443: connect: connection refused",
                true,
            ),
            (
                "Error downloading object: <unknown file> (abc): Smudge error: Error downloading <unknown file> (abc123): batch response: Post \"https://host/path\": dial tcp: lookup host: no such host",
                true,
            ),
            (
                "remote: batch request: ssh: connect to host host port 22: Connection refused",
                false,
            ),
            ("batch request: ssh: Permission denied (publickey)", false),
            (
                "batch response: Post \"https://host/path\": tls: failed to verify certificate",
                false,
            ),
            (
                "batch response: server reported dial tcp 127.0.0.1:443: connect: connection refused",
                false,
            ),
        ] {
            let issue = Issue::output("Git LFS upload", text.as_bytes());
            assert_eq!(matches!(issue, Issue::Connection(_)), retry, "{text}");
            assert!(!issue.to_string().contains("https://"));
        }
    }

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
            assert!(issue.to_string().contains(hint));
            assert!(
                !issue.to_string().contains("token") && !issue.to_string().contains("injected")
            );
        }
    }
}
