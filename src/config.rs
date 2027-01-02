use std::{
    env,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use clap::{ArgAction, Parser};
use nix::{
    sys::resource::{Resource, getrlimit, setrlimit},
    unistd::{Gid, Group, Uid, User, gethostname},
};

#[derive(Parser)]
#[command(
    version,
    disable_version_flag = true,
    about,
    after_help = "Mounted branches:\n  gitfs status [MOUNT]\n  gitfs sync [--wait] [MOUNT]\n  gitfs search DIRECTORY <QUERY|--stdin>\n\nExample: gitfs /srv/data.git /mnt/data -o branch=main,foreground=true\nSee docs/arguments.md for mount options."
)]
pub struct Cli {
    #[arg(short='v', long, action=ArgAction::Version)]
    version: (),
    remote_url: String,
    mount_point: PathBuf,
    /// Comma-separated mount flags and key=value options. May be repeated.
    #[arg(short = 'o', value_name = "OPTIONS")]
    options: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Credentials {
    pub username: String,
    pub password: String,
    pub ssh_user: String,
    pub ssh_key: Option<PathBuf>,
}

#[derive(Clone)]
pub struct Config {
    pub remote: String,
    pub fallback_url: Option<url::Url>,
    pub mount: PathBuf,
    pub repo: Option<PathBuf>,
    pub depth: i32,
    cache: Option<bool>,
    cache_dir: Option<PathBuf>,
    pub branch: String,
    pub branches: Vec<String>,
    pub current: String,
    pub singlethread: bool,
    pub search_index: Option<PathBuf>,
    pub search_ioctl: bool,
    pub history: String,
    pub credentials: Credentials,
    pub uid: u32,
    pub gid: u32,
    pub name: String,
    pub email: String,
    pub lfs: crate::lfs::Options,
    pub max_size: u64,
    pub max_offset: u64,
    pub max_open_files: Option<u64>,
    pub ignore: String,
    pub hard_ignore: Vec<String>,
    pub cache_size: usize,
    pub metadata_timeout: Option<Duration>,
    pub foreground: bool,
    pub progress: Option<bool>,
    pub debug: bool,
    pub allow_root: bool,
    pub allow_other: bool,
    pub mount_flags: Vec<String>,
    pub log: String,
    pub level: log::LevelFilter,
    pub sentry: Option<String>,
    pub fetch: Duration,
    pub idle_fetch: Duration,
    pub merge: Duration,
    pub min_idle: u32,
}

fn interval(s: &str) -> Result<Duration> {
    let d = Duration::try_from_secs_f64(s.parse()?)?;
    ensure!(
        !d.is_zero() && d.as_secs() <= u32::MAX as u64,
        "invalid interval"
    );
    Ok(d)
}

fn size(s: &str) -> Result<u64> {
    let n = s.parse::<f64>()? * 1048576.0;
    ensure!(
        n == 0.0 || (1.0..i64::MAX as f64).contains(&n),
        "invalid size in MiB"
    );
    Ok(n as u64)
}

fn flag(s: &str) -> Result<bool> {
    match s.to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => bail!("expected true or false"),
    }
}

fn directory_name(s: &str) -> bool {
    !matches!(s, "" | "." | ".." | ".keep") && !s.eq_ignore_ascii_case(".git") && !s.contains('/')
}

impl Cli {
    pub fn config(self) -> Result<Config> {
        let uid = Uid::effective();
        let user = User::from_uid(uid)?.context("unknown user")?;
        let mut owner = user.name;
        let mut opts = Config {
            remote: self.remote_url,
            fallback_url: None,
            mount: self.mount_point,
            repo: None,
            depth: 0,
            cache: None,
            cache_dir: None,
            branch: "main".into(),
            branches: Vec::new(),
            current: "current".into(),
            singlethread: false,
            search_index: None,
            search_ioctl: false,
            history: "history".into(),
            credentials: Credentials::default(),
            uid: uid.as_raw(),
            gid: Gid::effective().as_raw(),
            name: String::new(),
            email: String::new(),
            lfs: crate::lfs::Options::default(),
            max_size: 10 * 1024 * 1024,
            max_offset: 0,
            max_open_files: None,
            ignore: String::new(),
            hard_ignore: Vec::new(),
            cache_size: 800,
            metadata_timeout: None,
            foreground: false,
            progress: None,
            allow_root: true,
            allow_other: false,
            mount_flags: Vec::new(),
            debug: false,
            log: "syslog".into(),
            level: log::LevelFilter::Warn,
            sentry: env::var("SENTRY_DSN").ok().filter(|s| !s.is_empty()),
            fetch: Duration::from_secs(30),
            idle_fetch: Duration::from_secs(1800),
            merge: Duration::from_secs(5),
            min_idle: 10,
        };
        let mut search_ioctl = None;
        for item in self.options.iter().flat_map(|s| s.split(',')) {
            // mount.fuse supplies rw (or ro) and often appends dev,suid.
            // Keep libfuse's safer nodev,nosuid defaults even for those hints.
            let Some((key, value)) = item.split_once('=') else {
                match item {
                    "defaults" | "_netdev" | "dev" | "suid" | "nodev" | "nosuid" => (),
                    "rw" | "ro" | "exec" | "noexec" | "atime" | "noatime" | "sync" | "async"
                    | "dirsync" => opts.mount_flags.push(item.to_owned()),
                    "singlethread" => {
                        ensure!(cfg!(target_os = "linux"), "singlethread requires Linux");
                        opts.singlethread = true;
                    }
                    "allow_other" => opts.allow_other = true,
                    "allow_root" => opts.allow_root = true,
                    _ => bail!("expected a supported mount flag or key=value"),
                }
                continue;
            };
            match key {
                "depth" => {
                    opts.depth = value
                        .parse()
                        .context("depth must be a nonnegative integer")?;
                    ensure!(
                        (0..i32::MAX).contains(&opts.depth),
                        "depth must be between 0 and 2147483646"
                    );
                }
                "cache" => opts.cache = Some(flag(value)?),
                "cache_dir" => {
                    ensure!(!value.is_empty(), "cache_dir requires a private directory");
                    opts.cache_dir = Some(std::path::absolute(value)?);
                }
                "fallback_url" => {
                    let url = url::Url::parse(value).context("invalid fallback_url")?;
                    ensure!(
                        matches!(url.scheme(), "https" | "ssh")
                            && value
                                .split_once(':')
                                .is_some_and(|(_, rest)| rest.starts_with("//"))
                            && url.host().is_some()
                            && url.path().len() > 1
                            && url.password().is_none()
                            && (url.scheme() == "ssh" || url.username().is_empty())
                            && url.query().is_none()
                            && url.fragment().is_none()
                            && !value.chars().any(|c| c.is_control() || c.is_whitespace()),
                        "fallback_url requires an HTTPS or SSH repository URL without secrets"
                    );
                    opts.fallback_url = Some(url);
                }
                "repo_path" => opts.repo = Some(std::path::absolute(value)?),
                "search_transport" => {
                    ensure!(cfg!(target_os = "linux"), "search_transport requires Linux");
                    search_ioctl = Some(match value {
                        "xattr" => false,
                        "ioctl" => true,
                        _ => bail!("search_transport must be xattr or ioctl"),
                    });
                }
                "search_index" => {
                    ensure!(
                        value == "." || value.split('/').all(directory_name),
                        "search_index must be a relative directory under current or ."
                    );
                    opts.search_index = Some(if value == "." {
                        PathBuf::new()
                    } else {
                        value.into()
                    });
                }
                "branch" => opts.branch = value.into(),
                "branches" => {
                    opts.branches = value.split(':').map(String::from).collect();
                }
                "current_path" => opts.current = value.into(),
                "history_path" => opts.history = value.into(),
                "username" => opts.credentials.username = value.into(),
                "password" => opts.credentials.password = value.into(),
                "ssh_user" => opts.credentials.ssh_user = value.into(),
                "ssh_key" | "key" => opts.credentials.ssh_key = Some(std::path::absolute(value)?),
                "user" => {
                    let u = User::from_name(value)?.context("unknown user")?;
                    opts.uid = u.uid.as_raw();
                    owner = u.name;
                }
                "group" => {
                    opts.gid = Group::from_name(value)?
                        .context("unknown group")?
                        .gid
                        .as_raw()
                }
                "committer_name" | "commiter_name" => opts.name = value.into(),
                "committer_email" | "commiter_email" => opts.email = value.into(),
                "lfs_enabled" => opts.lfs.enabled = flag(value)?,
                "lfs_size_threshold" => opts.lfs.threshold = size(value)?,
                "lfs_auto_fetch" => opts.lfs.auto_fetch = flag(value)?,
                "lfs_auto_push" => opts.lfs.auto_push = flag(value)?,
                "max_size" => opts.max_size = size(value)?,
                "max_offset" => opts.max_offset = size(value)?,
                "max_open_files" => {
                    opts.max_open_files = match value {
                        "-1" => None,
                        _ => Some(value.parse()?),
                    };
                }
                "metadata_timeout" => {
                    let ttl = Duration::try_from_secs_f64(value.parse()?)?;
                    opts.metadata_timeout = Some(ttl);
                }
                "cache_size" => opts.cache_size = value.parse()?,
                "ignore_file" => {
                    opts.ignore = std::fs::read_to_string(value).context("reading ignore_file")?
                }
                "hard_ignore" => {
                    opts.hard_ignore = value
                        .split('|')
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect()
                }
                "foreground" => opts.foreground = flag(value)?,
                "progress" => {
                    opts.progress = match value {
                        "auto" => None,
                        _ => Some(flag(value)?),
                    }
                }
                "allow_other" => opts.allow_other = flag(value)?,
                "allow_root" => opts.allow_root = flag(value)?,
                "debug" => opts.debug = flag(value)?,
                "log" => opts.log = value.into(),
                "log_level" => {
                    opts.level = if value.eq_ignore_ascii_case("warning") {
                        log::LevelFilter::Warn
                    } else {
                        value.parse()?
                    }
                }
                "sentry_dsn" => opts.sentry = (!value.is_empty()).then(|| value.into()),
                "fetch_timeout" | "fetch_delay" => opts.fetch = interval(value)?,
                "idle_fetch_timeout" => opts.idle_fetch = interval(value)?,
                "merge_timeout" => opts.merge = interval(value)?,
                "min_idle_times" => opts.min_idle = value.parse()?,
                _ => bail!("unknown mount option {key}"),
            }
        }
        // Resolve the default after the last ro/rw flag, including mount.fuse hints.
        let writable_index =
            cfg!(target_os = "linux") && opts.search_index.is_some() && !opts.read_only();
        opts.search_ioctl = search_ioctl.unwrap_or(writable_index);
        ensure!(
            !opts.search_ioctl || writable_index,
            "search_transport=ioctl requires search_index on a writable Linux mount"
        );
        if let Some(dir) = &opts.search_index {
            ensure!(
                opts.current != "/" || !dir.starts_with(&opts.history),
                "search_index cannot target history"
            );
        }
        let limit = opts.metadata_limit();
        ensure!(
            opts.metadata_timeout.is_none_or(|ttl| ttl <= limit),
            "metadata_timeout must be between 0 and {} seconds",
            limit.as_secs()
        );
        if opts.debug {
            opts.level = log::LevelFilter::Debug;
        }
        if opts.allow_other {
            opts.allow_root = false;
        }
        if opts.name.is_empty() {
            opts.name = owner.clone();
        }
        if opts.email.is_empty() {
            opts.email = format!("{}@{}", owner, gethostname()?.to_string_lossy());
        }
        if opts.credentials.ssh_user.is_empty() {
            let authority = opts
                .remote
                .split_once("://")
                .map_or(opts.remote.as_str(), |(_, s)| s);
            if let Some((username, _)) = authority.split('/').next().unwrap_or("").split_once('@') {
                opts.credentials.ssh_user = username.split(':').next().unwrap_or("").to_owned();
            }
        }
        if opts.credentials.ssh_key.is_none() {
            let path = env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or(user.dir)
                .join(".ssh/id_rsa");
            opts.credentials.ssh_key = path.is_file().then_some(path);
        }
        if !opts.branches.is_empty() {
            let single = self.options.iter().flat_map(|s| s.split(','));
            ensure!(
                !single.into_iter().any(|item| item.starts_with("branch=")),
                "choose either branch or branches"
            );
            crate::branches::validate(&opts.branches, opts.depth)?;
            opts.branch = opts.branches[0].clone();
        }
        ensure!(git2::Branch::name_is_valid(&opts.branch)?, "invalid branch");
        ensure!(
            directory_name(&opts.history)
                && (directory_name(&opts.current) || opts.current == "/")
                && opts.current != opts.history,
            "current_path and history_path must be distinct directory names, or current_path=/"
        );
        git2::Signature::now(&opts.name, &opts.email).context("invalid committer")?;
        Ok(opts)
    }
}

impl Config {
    #[cfg(target_os = "linux")]
    pub fn search_xattrs(&self) -> bool {
        self.search_index.is_some() && !self.search_ioctl
    }

    pub fn read_only(&self) -> bool {
        self.mount_flags
            .iter()
            .rev()
            .map(String::as_str)
            .find(|f| matches!(*f, "ro" | "rw"))
            == Some("ro")
    }

    fn metadata_limit(&self) -> Duration {
        Duration::from_secs(if cfg!(target_os = "linux") && self.read_only() {
            30
        } else {
            1
        })
    }

    // Only raise the one-second ceiling after negotiating checkout invalidation.
    #[cfg(any(test, target_os = "linux"))]
    pub fn initial_attribute_timeout(&self) -> Duration {
        self.attribute_timeout().min(Duration::from_secs(1))
    }

    pub fn attribute_timeout(&self) -> Duration {
        self.metadata_timeout.unwrap_or_else(|| {
            if cfg!(target_os = "linux") {
                self.metadata_limit()
            } else {
                Duration::ZERO
            }
        })
    }

    pub fn prepare(&mut self) -> Result<()> {
        ensure!(
            self.cache != Some(false) || self.cache_dir.is_none(),
            "cache_dir conflicts with cache=false"
        );
        let persistent_cache = self.cache.unwrap_or(self.cache_dir.is_some());
        ensure!(
            !persistent_cache || self.repo.is_none(),
            "choose either cache or repo_path"
        );
        ensure!(
            !self.lfs.enabled || self.lfs.auto_push || self.repo.is_some() || persistent_cache,
            "lfs_auto_push=false requires cache=true or a persistent repo_path to retain unpublished objects"
        );
        self.mount = self.mount.canonicalize().context("resolving mount point")?;
        ensure!(
            self.mount.read_dir()?.next().is_none(),
            "mount point must be an empty directory"
        );
        if let Some(limit) = self.max_open_files {
            let (_, hard) = getrlimit(Resource::RLIMIT_NOFILE)?;
            ensure!(limit > 0 && limit <= hard, "invalid max_open_files");
            setrlimit(Resource::RLIMIT_NOFILE, limit, hard)?;
        }
        if Path::new(&self.remote).exists() {
            let path = Path::new(&self.remote).canonicalize()?;
            ensure!(
                !path.starts_with(&self.mount),
                "mount point overlaps local remote"
            );
            self.remote = path.to_str().context("non-UTF-8 remote")?.into();
        }
        if persistent_cache {
            let root = self.cache_dir.take();
            self.repo = Some(crate::cache::checkout(self, root)?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config(options: &str) -> Result<Config> {
        Cli::try_parse_from(["gitfs", "-o", options, "git@example.test:org/repo", "/mnt"])?.config()
    }

    #[test]
    fn fallback_url_is_optional_and_does_not_accept_inline_secrets() {
        assert!(config("ro").unwrap().fallback_url.is_none());
        for url in [
            "https://example.test/a.git",
            "ssh://git@example.test:22/a.git",
            "HTTPS://example.test/a.git",
            "Ssh://git@example.test:22/a.git",
        ] {
            let cfg = config(&format!("fallback_url={url}")).unwrap();
            assert_eq!(cfg.fallback_url.unwrap().as_str(), url.to_ascii_lowercase());
        }
        for invalid in [
            "",
            "http://example.test/a",
            "https:example.test/a",
            "file:///tmp/a",
            "https://token@example.test/a",
            "ssh://git:token@example.test/a",
            "https://example.test/a?token=secret",
            "https://example.test/a#secret",
            "ssh://host",
            "ssh://host/a\n",
        ] {
            let err = config(&format!("fallback_url={invalid}")).err().unwrap();
            assert!(!format!("{err:#}").contains("token"));
        }
    }

    #[test]
    fn singlethread_is_opt_in_on_linux() {
        assert!(!config("ro").unwrap().singlethread);
        assert_eq!(
            config("ro,singlethread").is_ok_and(|c| c.singlethread),
            cfg!(target_os = "linux")
        );
    }

    #[test]
    fn search_transport_follows_the_final_mount_mode() {
        let linux = cfg!(target_os = "linux");
        assert!(!config("rw").unwrap().search_ioctl);
        assert_eq!(config("search_index=.").unwrap().search_ioctl, linux);
        assert_eq!(config("ro,search_index=.,rw").unwrap().search_ioctl, linux);
        assert!(!config("rw,search_index=.,ro").unwrap().search_ioctl);
        assert!(config("search_transport=ioctl").is_err());
        assert!(config("search_index=.,ro,search_transport=ioctl").is_err());
        assert!(config("search_index=.,search_transport=other").is_err());
        assert_eq!(
            config("search_transport=ioctl,search_index=.,rw").is_ok(),
            linux
        );
        assert_eq!(
            config("search_transport=xattr,search_index=.").is_ok(),
            linux
        );
        #[cfg(target_os = "linux")]
        {
            assert!(!config("rw").unwrap().search_xattrs());
            assert!(!config("search_index=.").unwrap().search_xattrs());
            assert!(config("search_index=.,ro").unwrap().search_xattrs());
            assert!(
                config("search_transport=ioctl,search_index=.,search_transport=xattr")
                    .unwrap()
                    .search_xattrs()
            );
        }
    }

    #[test]
    fn search_index_is_explicit_and_scoped_to_the_current_tree() {
        assert!(config("ro").unwrap().search_index.is_none());
        assert!(config("rw").unwrap().search_index.is_none());
        assert!(config("search_index=.").is_ok());
        assert!(config("ro,search_index=notes,rw").is_ok());
        for opts in [
            "current_path=/,search_index=history",
            "ro,search_index=../private",
            "ro,search_index=a/.git",
            "ro,search_index=/etc",
            "ro,search_index=",
            "ro,current_path=/,search_index=history/day",
        ] {
            assert!(config(opts).is_err(), "{opts}");
        }
        assert!(config("rw,search_index=notes/day,ro").is_ok());
    }

    #[test]
    fn legacy_options_and_credentials() {
        let c = config("max_size=0.5,debug=True,password=a=b,allow_other=true,commiter_name=Test,merge_timeout=0.1").unwrap();
        assert_eq!(c.max_size, 524288);
        assert!(c.allow_other && !c.allow_root && c.debug);
        assert_eq!(c.credentials.password, "a=b");
        assert_eq!(c.credentials.ssh_user, "git");
        assert_eq!(c.name, "Test");
        assert_eq!(c.merge, Duration::from_millis(100));
        assert_eq!(c.branch, "main");
    }

    #[test]
    fn mount_fuse_flags() {
        let c = config("rw,branch=demo,dev,suid").unwrap();
        assert_eq!(c.branch, "demo");
        assert_eq!(c.mount_flags, ["rw"]);
        let c = config("ro,nodev,nosuid,noexec,allow_other,branch=demo").unwrap();
        assert_eq!(c.mount_flags, ["ro", "noexec"]);
        assert!(c.allow_other && !c.allow_root);
        assert!(config("ro,unknown_flag").is_err());
        assert!(config("ro=false").is_err());
    }

    #[test]
    fn attribute_cache_defaults_and_overrides() {
        if cfg!(target_os = "linux") {
            let ro = config("metadata_timeout=7,ro").unwrap();
            assert_eq!(ro.attribute_timeout(), Duration::from_secs(7));
            assert_eq!(ro.initial_attribute_timeout(), Duration::from_secs(1));
        } else {
            assert!(config("metadata_timeout=7,ro").is_err());
        }
        for options in ["branch=main", "rw", "ro,rw"] {
            let writable = config(options).unwrap();
            let expected = Duration::from_secs(u64::from(cfg!(target_os = "linux")));
            assert_eq!(writable.attribute_timeout(), expected);
            assert_eq!(writable.initial_attribute_timeout(), expected);
        }
        for options in [
            "metadata_timeout=0",
            "rw,metadata_timeout=0",
            "ro,metadata_timeout=0",
        ] {
            assert_eq!(config(options).unwrap().attribute_timeout(), Duration::ZERO);
        }
        assert_eq!(
            config("rw,ro,noexec").unwrap().attribute_timeout(),
            Duration::from_secs(30 * u64::from(cfg!(target_os = "linux")))
        );
        assert_eq!(
            config("metadata_timeout=0.25").unwrap().attribute_timeout(),
            Duration::from_millis(250)
        );
    }

    #[test]
    fn lfs_options() {
        let defaults = config("branch=main").unwrap().lfs;
        assert!(defaults.enabled && defaults.auto_fetch && defaults.auto_push);
        assert_eq!(defaults.threshold, 100 * 1024 * 1024);
        let custom = config(
            "lfs_enabled=0,lfs_size_threshold=0.25,lfs_auto_fetch=false,lfs_auto_push=false",
        )
        .unwrap()
        .lfs;
        assert!(!custom.enabled && !custom.auto_fetch && !custom.auto_push);
        assert_eq!(custom.threshold, 262144);
    }

    #[test]
    fn branches_select_a_sibling_directory_layout() {
        assert!(config("ro").unwrap().branches.is_empty());
        let c = config("branches=demo:feature/login").unwrap();
        assert_eq!(c.branches, ["demo", "feature/login"]);
        assert_eq!(c.branch, "demo");
        assert_eq!(config("branches=main").unwrap().branches, ["main"]);
        assert!(config("branches=main:demo,depth=0").is_ok());
        for options in [
            "branches=",
            "branches=main:",
            "branches=main:main",
            "branches=main:..",
            "branches=Feature/x:feature/x",
            "branch=main,branches=main:demo",
            "branches=main:demo,branch=demo",
            "branches=main:demo,depth=1",
        ] {
            assert!(config(options).is_err(), "{options}");
        }
    }

    #[test]
    fn invalid_options() {
        for o in [
            "current_path=history",
            "current_path=../x",
            "history_path=/",
            "branch=..",
            "depth=-1",
            "depth=2147483647",
            "depth=1.5",
            "cache=maybe",
            "cache_dir=",
            "fetch_timeout=0",
            "merge_timeout=NaN",
            "metadata_timeout=1.1",
            "ro,metadata_timeout=30.1",
            "ro,metadata_timeout=5,rw",
            "metadata_timeout=-1",
            "metadata_timeout=NaN",
            "max_size=-2",
            "lfs_size_threshold=-1",
            "lfs_auto_push=maybe",
            "typo=bad",
            "debug=foo",
            "bad",
        ] {
            assert!(config(o).is_err(), "{o}");
        }
    }
}
