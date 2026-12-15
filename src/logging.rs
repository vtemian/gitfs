use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    os::unix::net::UnixDatagram,
    path::PathBuf,
    sync::{
        Mutex,
        mpsc::{self, SyncSender},
    },
    time::Duration,
};

use crate::config::Config;
use anyhow::{Context, Result, ensure};
use chrono::{Local, NaiveDate};
use log::{Level, Log, Metadata, Record};
use url::Url;

enum Output {
    Syslog,
    Stdout,
    Daily {
        path: PathBuf,
        date: NaiveDate,
        file: File,
    },
}

impl Output {
    fn write(&mut self, level: Level, msg: &str) -> io::Result<()> {
        let now = Local::now();
        let line = format!("{} {level} {msg}", now.format("%F %T"));
        match self {
            Self::Stdout => writeln!(io::stdout(), "{line}"),
            Self::Syslog => {
                let sock = UnixDatagram::unbound()?;
                let socket = if cfg!(target_os = "macos") {
                    "/var/run/syslog"
                } else {
                    "/dev/log"
                };
                let priority = match level {
                    Level::Error => 11,
                    Level::Warn => 12,
                    Level::Info => 14,
                    _ => 15,
                };
                sock.send_to(
                    format!("<{priority}>gitfs[{}]: {line}", std::process::id()).as_bytes(),
                    socket,
                )?;
                Ok(())
            }
            Self::Daily { path, date, file } => {
                if *date != now.date_naive() {
                    let mut archived = path.as_os_str().to_owned();
                    archived.push(format!(".{date}"));
                    // A previous rotation may have renamed the file but failed
                    // to open its replacement. Retry the open in that case.
                    if let Err(e) = std::fs::rename(&*path, archived)
                        && e.kind() != io::ErrorKind::NotFound
                    {
                        return Err(e);
                    }
                    *file = OpenOptions::new().create(true).append(true).open(&*path)?;
                    *date = now.date_naive();
                }
                writeln!(file, "{line}")
            }
        }
    }
}

struct Reporter {
    endpoint: Url,
    worker: Mutex<Option<ReporterWorker>>,
}

struct ReporterWorker {
    tx: SyncSender<&'static str>,
    done: mpsc::Receiver<()>,
}

impl Reporter {
    fn new(dsn: &str) -> Result<Self> {
        let mut endpoint = Url::parse(dsn).context("invalid Sentry DSN")?;
        ensure!(
            matches!(endpoint.scheme(), "http" | "https") && !endpoint.username().is_empty(),
            "invalid Sentry DSN"
        );
        let key = endpoint.username().to_string();
        let (prefix, project) = endpoint
            .path()
            .trim_end_matches('/')
            .rsplit_once('/')
            .context("missing Sentry project")?;
        ensure!(!project.is_empty(), "missing Sentry project");
        endpoint.set_path(&format!("{prefix}/api/{project}/store/"));
        let _ = endpoint.set_username("");
        let _ = endpoint.set_password(None);
        endpoint.set_query(None);
        endpoint
            .query_pairs_mut()
            .append_pair("sentry_key", &key)
            .append_pair("sentry_version", "7");
        Ok(Self {
            endpoint,
            worker: Mutex::new(None),
        })
    }

    fn send(&self, record: &Record<'_>) {
        // Never send formatted errors or arbitrary targets. Either may contain
        // private checkout paths, remote credentials or repository contents.
        let category = match record.target() {
            "gitfs::worker" => "GitFS synchronization failed",
            "gitfs::fs" => "GitFS object lookup failed",
            _ => "GitFS operation failed",
        };
        let Ok(mut worker) = self.worker.lock() else {
            return;
        };
        let worker = worker.get_or_insert_with(|| {
            let (tx, rx) = mpsc::sync_channel(16);
            let (finished, done) = mpsc::channel();
            let endpoint = self.endpoint.clone();
            std::thread::spawn(move || {
                let client = match reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(2))
                    .build()
                {
                    Ok(client) => client,
                    Err(error) => {
                        eprintln!("gitfs: could not initialize Sentry client: {error}");
                        return;
                    }
                };
                for message in rx {
                    let event = serde_json::json!({
                        "message": message,
                        "level": "error",
                        "platform": "native",
                        "logger": "gitfs",
                        "release": env!("CARGO_PKG_VERSION"),
                        "timestamp": chrono::Utc::now().to_rfc3339(),
                    });
                    let _ = client.post(endpoint.clone()).json(&event).send();
                }
                let _ = finished.send(());
            });
            ReporterWorker { tx, done }
        });
        let _ = worker.tx.try_send(category);
    }

    fn flush(&self) {
        let Some(worker) = self.worker.lock().ok().and_then(|mut slot| slot.take()) else {
            return;
        };
        drop(worker.tx);
        // Bound total shutdown time even if all queued requests time out.
        let _ = worker.done.recv_timeout(Duration::from_secs(3));
    }
}

struct Logger {
    output: Mutex<Output>,
    reporter: Option<Reporter>,
}

impl Log for Logger {
    fn enabled(&self, m: &Metadata<'_>) -> bool {
        m.target().starts_with("gitfs") && m.level() <= log::max_level()
    }
    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let msg = record.args().to_string();
        if let Ok(mut output) = self.output.lock()
            && output.write(record.level(), &msg).is_err()
        {
            let _ = writeln!(io::stderr(), "gitfs: {msg}");
        }
        if record.level() == Level::Error
            && let Some(reporter) = &self.reporter
        {
            reporter.send(record);
        }
    }
    fn flush(&self) {
        if let Some(reporter) = &self.reporter {
            reporter.flush();
        }
    }
}

pub fn init(cfg: &Config) -> Result<()> {
    let output = match cfg.log.as_str() {
        "syslog" => Output::Syslog,
        "-" | "/dev/stdout" => Output::Stdout,
        path => Output::Daily {
            path: std::path::absolute(path)?,
            date: Local::now().date_naive(),
            file: OpenOptions::new().create(true).append(true).open(path)?,
        },
    };
    let reporter = cfg.sentry.as_deref().map(Reporter::new).transpose()?;
    log::set_boxed_logger(Box::new(Logger {
        output: Mutex::new(output),
        reporter,
    }))?;
    log::set_max_level(cfg.level);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reporter_sends_only_categories_and_drains_before_exit() {
        let reporter = Reporter::new("https://public@example.invalid/123").unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        let (finished, done) = mpsc::channel();
        *reporter.worker.lock().unwrap() = Some(ReporterWorker { tx, done });
        reporter.send(
            &Record::builder()
                .level(Level::Error)
                .target("gitfs::worker")
                .args(format_args!(
                    "https://user:secret@example.invalid /private/checkout"
                ))
                .build(),
        );
        let worker = std::thread::spawn(move || {
            assert_eq!(rx.recv().unwrap(), "GitFS synchronization failed");
            assert!(rx.recv().is_err());
            finished.send(()).unwrap();
        });
        reporter.flush();
        worker.join().unwrap();
    }

    #[test]
    fn log_reopens_after_a_failed_rotation() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("log");
        let file = File::create(&path).unwrap();
        let date = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap();
        let mut output = Output::Daily {
            path: path.clone(),
            date,
            file,
        };
        std::fs::rename(&path, root.path().join("log.2000-01-01")).unwrap();
        output.write(Level::Info, "recovered").unwrap();
        assert!(std::fs::read_to_string(path).unwrap().contains("recovered"));
    }
}
