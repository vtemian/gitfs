use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    os::unix::net::UnixDatagram,
    path::PathBuf,
    sync::{
        Mutex, OnceLock,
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
                    std::fs::rename(&*path, archived)?;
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
    tx: OnceLock<SyncSender<String>>,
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
            tx: OnceLock::new(),
        })
    }

    fn send(&self, msg: &str) {
        let tx=self.tx.get_or_init(||{
            let (tx,rx)=mpsc::sync_channel::<String>(16);
            let endpoint=self.endpoint.clone();
            std::thread::spawn(move || {
                let Ok(client)=reqwest::blocking::Client::builder().timeout(Duration::from_secs(5)).build() else { return };
                for message in rx {
                    let event=serde_json::json!({"message":message,"level":"error","platform":"native","logger":"gitfs","timestamp":chrono::Utc::now().to_rfc3339()});
                    let _=client.post(endpoint.clone()).json(&event).send();
                }
            });
            tx
        });
        let _ = tx.try_send(msg.to_owned());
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
            reporter.send(&msg);
        }
    }
    fn flush(&self) {}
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
