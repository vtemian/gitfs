//! The CLI owns Git, the control socket and final sync. FSKit owns the
//! mount and connects the volume back to this process during loadResource.
mod channel;
mod operations;

use crate::{config::Config, fs::Filesystem, worker::Worker};
use anyhow::{Context, Result, bail, ensure};
use channel::Endpoint;
use std::{
    env,
    io::{IsTerminal, Read, Write},
    net::Shutdown,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const CHILD: &str = "_GITFS_MOUNT_CHILD";
static STOP: AtomicBool = AtomicBool::new(false);

// A standalone cargo binary can use an already installed extension. For
// the bundled helper, diagnose unsigned or disabled builds before cloning.
fn check_extension(exe: &Path) -> Result<()> {
    if !exe.ends_with("Contents/Helpers/gitfs") {
        return Ok(());
    }
    let contents = exe
        .parent()
        .and_then(Path::parent)
        .context("invalid app bundle")?;
    let profile = contents.join("Extensions/GitFSModule.appex/Contents/embedded.provisionprofile");
    ensure!(
        profile.is_file(),
        "this GitFS.app has no FSKit provisioning profile. Build a signed app with make macos-app"
    );
    let status = Command::new(contents.join("MacOS/GitFS"))
        .arg("--check-extension")
        .status()?;
    // If discovery itself failed, let the system mount helper decide.
    if status.code() == Some(69) {
        if std::io::stdin().is_terminal()
            && let Some(app) = contents.parent()
        {
            let _ = Command::new("/usr/bin/open").arg(app).status();
        }
        bail!("open GitFS.app, enable GitFS in File System Extensions, then retry");
    }
    Ok(())
}

// Re-exec before opening Git or creating threads. Wait for both the extension
// handshake and /sbin/mount success before returning control to the shell.
pub fn background(cfg: &Config) -> Result<bool> {
    ensure!(!cfg.allow_other, "allow_other is a Linux FUSE option");
    ensure!(
        cfg.attribute_timeout().is_zero(),
        "metadata_timeout is managed by FSKit on macOS"
    );
    if env::var_os(CHILD).is_none() {
        check_extension(&env::current_exe()?)?;
    }
    if cfg.foreground {
        return Ok(false);
    }
    if env::var_os(CHILD).is_some() {
        // This is the newly spawned child, before starting the Git worker.
        ensure!(
            unsafe { libc::setsid() } >= 0,
            "could not detach mount process"
        );
        return Ok(false);
    }
    let mut command = Command::new(env::current_exe()?);
    command.args(env::args_os().skip(1));
    launch_background(command)?;
    Ok(true)
}

fn launch_background(mut command: Command) -> Result<Child> {
    let (mut parent, child) = UnixStream::pair()?;
    let mut process = command
        .env(CHILD, "1")
        .stdin(Stdio::from(OwnedFd::from(child)))
        .spawn()?;
    // Drop the command's copy of the socket so an early exit delivers EOF.
    drop(command);
    let mut ready = [0];
    if parent.read_exact(&mut ready).is_err() || ready != [1] {
        bail!("mount process stopped before startup ({})", process.wait()?);
    }
    Ok(process)
}

fn ready(cfg: &Config) -> Result<()> {
    // The mount helper succeeded and the volume is being served.
    crate::startup::mounted(&cfg.mount);
    if !cfg.foreground {
        use std::os::fd::{AsFd, AsRawFd};
        let mut parent = UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned()?);
        // Release the parent's pipes before acknowledging startup.
        let null = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/null")?;
        for fd in 0..=2 {
            // The replacement descriptor is valid for this entire loop.
            if unsafe { libc::dup2(null.as_raw_fd(), fd) } < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        parent.write_all(&[1])?;
    }
    Ok(())
}

extern "C" fn stop(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

pub fn mount(fs: Filesystem, cfg: &Config) -> Result<()> {
    let endpoint = Endpoint::bind()?;
    let mut mount = Command::new("/sbin/mount");
    mount.args(["-F", "-t", "gitfs", "-o"]);
    let mut options = vec!["nodev", "nosuid"];
    options.extend(cfg.mount_flags.iter().map(String::as_str));
    mount
        .arg(options.join(","))
        .arg(endpoint.directory.path())
        .arg(&cfg.mount);
    // Only the main CLI installs handlers. Never interrupt the final push.
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // The handler only sets an atomic flag.
        unsafe { libc::signal(signal, stop as *const () as libc::sighandler_t) };
    }
    session(fs, cfg, endpoint, &mut mount)
}

fn session(fs: Filesystem, cfg: &Config, endpoint: Endpoint, mount: &mut Command) -> Result<()> {
    let mut helper = mount.stdin(Stdio::null()).spawn()?;
    let result = supervise(fs, cfg, endpoint, &mut helper);
    if result.is_err() && helper.try_wait()?.is_none() {
        let _ = helper.kill();
        let _ = helper.wait();
    }
    result
}

fn supervise(
    mut fs: Filesystem,
    cfg: &Config,
    mut endpoint: Endpoint,
    helper: &mut Child,
) -> Result<()> {
    let start = Instant::now();
    let check = |helper: &mut Child| -> Result<bool> {
        if let Some(status) = helper.try_wait()? {
            if status.code() == Some(69) {
                bail!(
                    "FSKit unavailable ({status}). Open GitFS.app and enable GitFS in System Settings → General → Login Items & Extensions → File System Extensions"
                );
            }
            ensure!(status.success(), "mount helper failed ({status})");
            return Ok(true);
        }
        ensure!(
            start.elapsed() < Duration::from_secs(60),
            "mount helper timed out"
        );
        Ok(false)
    };
    let stream = loop {
        if let Some(stream) = endpoint.accept()? {
            break stream;
        }
        check(helper)?;
        ensure!(!STOP.load(Ordering::Relaxed), "mount interrupted");
        ensure!(
            start.elapsed() < Duration::from_secs(60),
            "FSKit did not connect"
        );
        thread::sleep(Duration::from_millis(25));
    };
    let stream = Arc::new(stream);
    endpoint.install_notifications(&mut fs, &stream);
    // FSKit may request root attributes before the helper exits.
    let state = Arc::new(Mutex::new(fs));
    let cancel = stream.try_clone()?;
    let worker = Worker::start(state.clone())?;
    let result = thread::scope(|scope| -> Result<()> {
        let server = scope.spawn(move || channel::serve(&stream, &state));
        let startup = (|| {
            loop {
                let mounted = check(helper)?;
                ensure!(!server.is_finished(), "FSKit disconnected during startup");
                if mounted {
                    return ready(cfg);
                }
                thread::sleep(Duration::from_millis(25));
            }
        })();
        if let Err(e) = startup {
            let _ = cancel.shutdown(Shutdown::Both);
            return Err(e);
        }
        while !server.is_finished() {
            if STOP.swap(false, Ordering::Relaxed) {
                let unmount = Command::new("/sbin/umount").arg(&cfg.mount).status();
                if !unmount.is_ok_and(|s| s.success()) {
                    log::warn!("Unmount failed. Close open files and retry umount.");
                }
            }
            thread::sleep(Duration::from_millis(100));
        }
        server
            .join()
            .map_err(|_| anyhow::anyhow!("FSKit server panicked"))??;
        Ok(())
    });
    worker.finish().context("shutdown sync failed")?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::fixture;

    #[test]
    fn unsigned_app_fails_before_opening_a_repository() {
        let dir = tempfile::tempdir().unwrap();
        check_extension(&dir.path().join("target/debug/gitfs")).unwrap();
        let err =
            check_extension(&dir.path().join("GitFS.app/Contents/Helpers/gitfs")).unwrap_err();
        assert!(err.to_string().contains("provisioning profile"));
    }

    #[test]
    fn background_rejects_exit_without_a_ready_signal() {
        for program in ["/usr/bin/true", "/usr/bin/false"] {
            let err = launch_background(Command::new(program)).unwrap_err();
            assert!(err.to_string().contains("before startup"));
        }
    }

    #[test]
    fn failed_mount_reaps_helper_and_removes_endpoint() {
        let f = fixture("foreground=true");
        let cfg = f.fs.config.clone();
        let endpoint = Endpoint::bind().unwrap();
        let dir = endpoint.directory.path().to_owned();
        let err = session(f.fs, &cfg, endpoint, &mut Command::new("/usr/bin/false")).unwrap_err();
        assert!(err.to_string().contains("mount helper failed"));
        assert!(!dir.exists());
    }
}
