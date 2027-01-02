//! Startup progress for an interactive mount. Every line is built from a
//! fixed phase name, counters and the local mount point. Remote URLs and the
//! text of Git or server messages never reach the terminal through here.
use crate::config::Config;
use std::{
    fs::File,
    io::{IsTerminal, Write},
    os::fd::AsFd,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

pub const REMOTE: &str = "Waiting for the remote to pack objects";
pub const FETCH: &str = "Fetching objects";
pub const DELTAS: &str = "Resolving deltas";
pub const CHECKOUT: &str = "Checking out files";
pub const UPDATE: &str = "Updating the existing checkout";
pub const HISTORY: &str = "Indexing history";
pub const FILESYSTEM: &str = "Starting the filesystem";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Step {
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
    pub bytes: usize,
}

impl Step {
    fn render(&self) -> String {
        let mut line = format!("gitfs: {}", self.phase);
        if self.total > 0 {
            let done = self.done.min(self.total);
            let percent = done as u128 * 100 / self.total as u128;
            line.push_str(&format!(" {percent}% ({done}/{})", self.total));
        }
        // Smaller transfers would round to zero.
        if self.bytes >= 104858 {
            line.push_str(&format!(", {:.1} MiB", self.bytes as f64 / 1048576.0));
        }
        line
    }
}

struct Reporter<W> {
    out: W,
    // A terminal redraws one line per phase. Other streams get whole lines.
    inline: bool,
    interval: Duration,
    step: Step,
    drawn: Option<Instant>,
    pending: bool,
    open: bool,
}

impl<W: Write> Reporter<W> {
    fn new(out: W, inline: bool) -> Self {
        Self {
            out,
            inline,
            interval: Duration::from_millis(if inline { 100 } else { 1000 }),
            step: Step::default(),
            drawn: None,
            pending: false,
            open: false,
        }
    }

    fn draw(&mut self) {
        let line = self.step.render();
        let _ = if self.inline {
            self.open = true;
            write!(self.out, "\r\x1b[K{line}")
        } else {
            writeln!(self.out, "{line}")
        };
        let _ = self.out.flush();
        self.drawn = Some(Instant::now());
        self.pending = false;
    }

    // Show the last counters of the phase, then leave its line behind.
    fn close(&mut self) {
        if self.pending {
            self.draw();
        }
        if self.open {
            let _ = writeln!(self.out);
            self.open = false;
        }
    }

    fn update(&mut self, step: Step) {
        if step == self.step {
            return;
        }
        if step.phase != self.step.phase {
            self.close();
            self.step = step;
            self.draw();
            return;
        }
        self.step = step;
        if self.drawn.is_none_or(|at| at.elapsed() >= self.interval) {
            self.draw();
        } else {
            self.pending = true;
        }
    }

    fn mounted(&mut self, mount: &Path) {
        self.close();
        // A path may hold control characters. Keep them from forging lines
        // or driving the terminal.
        let mount: String = mount
            .to_string_lossy()
            .chars()
            .map(|c| if c.is_control() { '?' } else { c })
            .collect();
        let _ = writeln!(self.out, "gitfs: Mounted at {mount}");
        let _ = self.out.flush();
    }
}

static ACTIVE: Mutex<Option<Reporter<File>>> = Mutex::new(None);

fn with(f: impl FnOnce(&mut Reporter<File>)) {
    if let Ok(mut active) = ACTIVE.lock()
        && let Some(reporter) = active.as_mut()
    {
        f(reporter);
    }
}

fn take() -> Option<Reporter<File>> {
    ACTIVE.lock().ok().and_then(|mut active| active.take())
}

// Keep a private copy of stderr. Both platforms redirect the standard streams
// when the mount moves to the background, before it can be reported as ready.
pub fn init(cfg: &Config) {
    let stderr = std::io::stderr();
    let inline = stderr.is_terminal();
    if cfg.progress.unwrap_or(inline)
        && let Ok(fd) = stderr.as_fd().try_clone_to_owned()
        && let Ok(mut active) = ACTIVE.lock()
    {
        *active = Some(Reporter::new(File::from(fd), inline));
    }
}

pub fn enabled() -> bool {
    ACTIVE.lock().is_ok_and(|active| active.is_some())
}

pub fn phase(phase: &'static str) {
    step(Step {
        phase,
        ..Step::default()
    });
}

pub fn step(step: Step) {
    with(|reporter| reporter.update(step));
}

pub fn transfer(stats: &git2::Progress<'_>) {
    let (received, total) = (stats.received_objects(), stats.total_objects());
    step(if stats.total_deltas() > 0 && received == total {
        Step {
            phase: DELTAS,
            done: stats.indexed_deltas(),
            total: stats.total_deltas(),
            bytes: 0,
        }
    } else {
        Step {
            phase: FETCH,
            done: received,
            total,
            bytes: stats.received_bytes(),
        }
    });
}

pub fn checkout(done: usize, total: usize) {
    step(Step {
        phase: CHECKOUT,
        done,
        total,
        bytes: 0,
    });
}

/// Report a usable mount, then release the terminal.
pub fn mounted(mount: &Path) {
    if let Some(mut reporter) = take() {
        reporter.mounted(mount);
    }
}

/// End the current line so a startup error starts on its own line.
pub fn finish() {
    if let Some(mut reporter) = take() {
        reporter.close();
    }
}

/// Recognize a line of `git --progress` output. Only the phase and the
/// parsed counters are kept, so server-controlled text is never echoed.
pub fn git_line(line: &[u8]) -> Option<Step> {
    let line = std::str::from_utf8(line).ok()?.trim();
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    let (name, rest) = line.split_once(':')?;
    let phase = match name {
        "Enumerating objects" | "Counting objects" | "Compressing objects" => REMOTE,
        "Receiving objects" => FETCH,
        "Resolving deltas" => DELTAS,
        _ => return None,
    };
    let counts = || {
        let (done, total) = rest.split_once('(')?.1.split_once(')')?.0.split_once('/')?;
        Some((done.parse().ok()?, total.parse().ok()?))
    };
    // The remote phases restart their counters, so report only the phase.
    let (done, total) = match phase {
        REMOTE => (0, 0),
        _ => counts().unwrap_or((0, 0)),
    };
    Some(Step {
        phase,
        done,
        total,
        bytes: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetch(done: usize, total: usize) -> Step {
        Step {
            phase: FETCH,
            done,
            total,
            bytes: 0,
        }
    }

    fn output(reporter: Reporter<Vec<u8>>) -> String {
        String::from_utf8(reporter.out).unwrap()
    }

    #[test]
    fn piped_output_prints_whole_lines_and_the_last_count_of_each_phase() {
        let mut r = Reporter::new(Vec::new(), false);
        r.update(fetch(0, 0));
        // Updates inside the interval are coalesced, the final one survives.
        for done in 1..=10 {
            r.update(fetch(done, 10));
        }
        r.update(Step {
            phase: CHECKOUT,
            done: 3,
            total: 4,
            bytes: 0,
        });
        r.mounted(Path::new("/mnt/data"));
        assert_eq!(
            output(r),
            "gitfs: Fetching objects\n\
             gitfs: Fetching objects 100% (10/10)\n\
             gitfs: Checking out files 75% (3/4)\n\
             gitfs: Mounted at /mnt/data\n"
        );
    }

    #[test]
    fn terminal_output_redraws_one_line_per_phase() {
        let mut r = Reporter::new(Vec::new(), true);
        r.interval = Duration::ZERO;
        r.update(Step {
            bytes: 1572864,
            ..fetch(1, 2)
        });
        r.update(fetch(2, 2));
        r.update(Step {
            phase: FILESYSTEM,
            ..Step::default()
        });
        r.close();
        r.close();
        assert_eq!(
            output(r),
            "\r\x1b[Kgitfs: Fetching objects 50% (1/2), 1.5 MiB\
             \r\x1b[Kgitfs: Fetching objects 100% (2/2)\n\
             \r\x1b[Kgitfs: Starting the filesystem\n"
        );
    }

    #[test]
    fn control_characters_in_the_mount_point_are_replaced() {
        let mut r = Reporter::new(Vec::new(), false);
        r.mounted(Path::new("/mnt/a\nb\x1b[2Jc"));
        assert_eq!(output(r), "gitfs: Mounted at /mnt/a?b?[2Jc\n");
    }

    #[test]
    fn unknown_totals_show_only_the_phase() {
        let mut r = Reporter::new(Vec::new(), false);
        r.update(fetch(7, 0));
        r.close();
        assert_eq!(output(r), "gitfs: Fetching objects\n");
    }

    #[test]
    fn git_progress_is_parsed_into_counters() {
        assert_eq!(
            git_line(b"Receiving objects:  45% (9/20), 1.20 MiB | 1.00 MiB/s"),
            Some(fetch(9, 20))
        );
        assert_eq!(
            git_line(b"Resolving deltas: 100% (3/3), done."),
            Some(Step {
                phase: DELTAS,
                done: 3,
                total: 3,
                bytes: 0
            })
        );
        for line in [
            &b"remote: Enumerating objects: 5, done."[..],
            b"remote: Counting objects: 100% (5/5), done.",
            b"remote: Compressing objects:  50% (1/2)",
        ] {
            assert_eq!(git_line(line).unwrap().render(), format!("gitfs: {REMOTE}"));
        }
    }

    #[test]
    fn git_messages_and_hostile_remote_text_are_never_echoed() {
        for line in [
            &b"Cloning into '/tmp/checkout'..."[..],
            b"fatal: unable to access 'https://user:secret@example.invalid/repo.git/'",
            b"remote: https://user:secret@example.invalid/",
            b"remote: Receiving objects https://user:secret@example.invalid/",
            b"\xff\xfe",
            b"",
        ] {
            assert_eq!(git_line(line), None);
        }
        let step = git_line(b"remote: Receiving objects: \x1b[2J secret (1/x)").unwrap();
        assert_eq!(step.render(), "gitfs: Fetching objects");
    }
}
