//! The mount options accepted by `-o`, as listed by `gitfs --help`.
//!
//! The parser in `config.rs` rejects any name missing from this table, and the
//! tests compare the table with `docs/arguments.md`.

use anyhow::{Result, bail};

pub enum Value {
    /// Stands alone, like `ro`.
    Flag,
    /// Stands alone or takes a value, like `allow_other` and `allow_other=false`.
    Optional(&'static str),
    /// Needs a value, like `depth=1`.
    Required(&'static str),
}

pub struct MountOption {
    pub names: &'static [&'static str],
    pub aliases: &'static [&'static str],
    pub value: Value,
    /// Matches the Default column in `docs/arguments.md`. Empty when there is none.
    pub default: &'static str,
    pub linux: bool,
    pub help: &'static str,
}

const fn flag(names: &'static [&'static str], help: &'static str) -> MountOption {
    MountOption {
        names,
        aliases: &[],
        value: Value::Flag,
        default: "",
        linux: false,
        help,
    }
}

const fn opt(
    name: &'static [&'static str],
    value: &'static str,
    default: &'static str,
    help: &'static str,
) -> MountOption {
    MountOption {
        names: name,
        aliases: &[],
        value: Value::Required(value),
        default,
        linux: false,
        help,
    }
}

impl MountOption {
    const fn default(mut self, default: &'static str) -> Self {
        self.default = default;
        self
    }

    const fn linux(mut self) -> Self {
        self.linux = true;
        self
    }

    const fn optional(mut self) -> Self {
        if let Value::Required(value) = self.value {
            self.value = Value::Optional(value);
        }
        self
    }

    const fn aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }
}

pub const SECTIONS: &[(&str, &[MountOption])] = &[
    (
        "Flags",
        &[
            flag(
                &["ro", "rw"],
                "Mount read-only or allow writes. The last flag wins",
            )
            .default("rw"),
            flag(
                &["singlethread"],
                "Serve one FUSE request at a time for a dedicated reader",
            )
            .default("Off")
            .linux(),
            flag(
                &[
                    "exec", "noexec", "atime", "noatime", "sync", "async", "dirsync",
                ],
                "Standard mount flags, passed on to the kernel",
            ),
            flag(
                &["defaults", "_netdev", "dev", "suid", "nodev", "nosuid"],
                "Accepted from mount helpers and ignored. GitFS always mounts with nodev,nosuid",
            ),
        ],
    ),
    (
        "Checkout and views",
        &[
            opt(
                &["branch"],
                "NAME",
                "main",
                "Existing branch to clone, fetch and push",
            ),
            opt(
                &["branches"],
                "NAME[:NAME...]",
                "Unset",
                "Mount up to 16 existing branches side by side. Omit branch and leave depth at zero",
            ),
            opt(
                &["depth"],
                "N",
                "0",
                "Initial Git history depth in commits. Zero requests all available history",
            ),
            opt(
                &["cache"],
                "BOOL",
                "false",
                "Reuse a private checkout per remote, branch and depth. Conflicts with repo_path",
            ),
            opt(
                &["cache_dir"],
                "PATH",
                "Unset",
                "Enable caching in this directory, owned by the mounting user with mode 0700. Conflicts with cache=false and repo_path",
            ),
            opt(
                &["repo_path"],
                "PATH",
                "Temporary",
                "Dedicated checkout, initially empty or absent. An explicit path persists and can be reused after a clean shutdown",
            ),
            opt(
                &["search_index"],
                "DIR",
                "Off",
                "Index one directory for gitfs search. Relative to the working tree, or . for its root",
            ),
            opt(
                &["search_transport"],
                "xattr|ioctl",
                "ioctl for rw, xattr for ro",
                "How gitfs search reaches the index. ioctl requires search_index on a writable mount",
            )
            .linux(),
            opt(
                &["current_path"],
                "NAME",
                "current",
                "Writable directory name. Use / to put the working tree at the mount root",
            ),
            opt(
                &["history_path"],
                "NAME",
                "history",
                "Read-only snapshot directory name",
            ),
            opt(
                &["max_size"],
                "MIB",
                "10",
                "Maximum resulting write end or truncate length in MiB. Zero disables the limit",
            ),
            opt(
                &["max_offset"],
                "MIB",
                "0",
                "Maximum write start in MiB. Zero disables this limit",
            ),
            opt(
                &["metadata_timeout"],
                "SECONDS",
                "By platform",
                "Linux kernel metadata lifetime in seconds: at most 1 for rw and 30 for ro, which are also the defaults. Zero disables caching. On macOS, omit this option or use zero",
            ),
            opt(
                &["cache_size"],
                "N",
                "800",
                "Number of cached snapshot path lookups. Zero disables caching",
            ),
            opt(
                &["ignore_file"],
                "PATH",
                "Empty",
                "Extra Git ignore rules loaded at startup",
            ),
            opt(
                &["hard_ignore"],
                "PATTERNS",
                "Empty",
                "Additional glob patterns separated by a vertical bar, for example *.bak|cache",
            ),
            opt(
                &["max_open_files"],
                "N",
                "-1",
                "Process soft file descriptor limit. -1 leaves it unchanged",
            ),
        ],
    ),
    (
        "Git LFS",
        &[
            opt(
                &["lfs_enabled"],
                "BOOL",
                "true",
                "Resolve LFS pointers in both views and store matching writes as pointers",
            ),
            opt(
                &["lfs_size_threshold"],
                "MIB",
                "100",
                "Also store files at or above this size in MiB as LFS objects. Zero disables size selection. max_size still applies",
            ),
            opt(
                &["lfs_auto_fetch"],
                "BOOL",
                "true",
                "Download missing LFS payloads on demand. False limits reads to the local cache",
            ),
            opt(
                &["lfs_auto_push"],
                "BOOL",
                "true",
                "Upload LFS objects before Git push. False requires repo_path or a cache",
            ),
        ],
    ),
    (
        "Synchronization and identity",
        &[
            opt(
                &["committer_name"],
                "NAME",
                "User name",
                "Git author and committer name",
            )
            .aliases(&["commiter_name"]),
            opt(
                &["committer_email"],
                "EMAIL",
                "user@hostname",
                "Git author and committer email",
            )
            .aliases(&["commiter_email"]),
            opt(
                &["merge_timeout"],
                "SECONDS",
                "5",
                "Quiet period in seconds before processing writes",
            ),
            opt(
                &["fetch_timeout"],
                "SECONDS",
                "30",
                "Active polling interval in seconds, including while a writer is open",
            )
            .aliases(&["fetch_delay"]),
            opt(
                &["min_idle_times"],
                "N",
                "10",
                "Number of quiet periods without filesystem requests or open writers before idle polling",
            ),
            opt(
                &["idle_fetch_timeout"],
                "SECONDS",
                "1800",
                "Idle polling interval in seconds",
            ),
            opt(
                &["fallback_url"],
                "URL",
                "Unset",
                "Alternate HTTPS or SSH URL for the same repository when a sync connection fails",
            ),
            opt(
                &["username"],
                "NAME",
                "URL user",
                "Username for HTTP authentication with a password",
            ),
            opt(
                &["password"],
                "TEXT",
                "Empty",
                "HTTP password or token. Prefer a Git credential helper to keep secrets out of process arguments",
            ),
            opt(&["ssh_user"], "NAME", "URL user or git", "SSH login"),
            opt(
                &["ssh_key"],
                "PATH",
                "~/.ssh/id_rsa",
                "SSH private key. Without this option and the default file, GitFS uses the SSH agent",
            )
            .aliases(&["key"]),
        ],
    ),
    (
        "Mount permissions and logging",
        &[
            opt(
                &["user", "group"],
                "NAME",
                "Effective user and group",
                "Names used for the ownership displayed by GitFS. Process privileges stay unchanged",
            ),
            opt(
                &["foreground"],
                "BOOL",
                "false",
                "Keep the mount in this terminal",
            ),
            opt(
                &["progress"],
                "auto|true|false",
                "auto",
                "Show startup progress on stderr. In auto mode, show it only on a terminal",
            ),
            opt(
                &["allow_root"],
                "BOOL",
                "true",
                "Allow the mounting user and root",
            )
            .optional()
            .linux(),
            opt(
                &["allow_other"],
                "BOOL",
                "false",
                "Allow other users subject to kernel permissions. Takes precedence over allow_root",
            )
            .optional()
            .linux(),
            opt(
                &["debug"],
                "BOOL",
                "false",
                "Enable debug logging. On Linux, also enable FUSE diagnostics and run in the foreground",
            ),
            opt(
                &["log"],
                "TARGET",
                "syslog",
                "syslog, the path of a daily rotated file, or - for stdout in foreground mode",
            ),
            opt(
                &["log_level"],
                "LEVEL",
                "warning",
                "error, warning, info or debug",
            ),
            opt(
                &["sentry_dsn"],
                "DSN",
                "SENTRY_DSN",
                "Report fixed error categories and the GitFS version. Defaults to the environment variable. An empty value disables reporting",
            ),
        ],
    ),
];

const COMMANDS: &str = "Mounted branches:\n  gitfs status [MOUNT]\n  gitfs sync [--wait] [MOUNT]\n  gitfs search DIRECTORY <QUERY|--stdin>\n\nExample: gitfs /srv/data.git /mnt/data -o branch=main,foreground=true";

const INTRO: &str = "Separate options with commas or repeat -o. Later values override earlier ones. A flag stands alone, like ro. Other options need a value, like depth=1, and a value in square brackets is optional. BOOL is true or false. MIB is a size in MiB and SECONDS a time in seconds. Both accept fractions.";

fn all() -> impl Iterator<Item = &'static MountOption> {
    SECTIONS.iter().flat_map(|(_, options)| options.iter())
}

/// Reject names missing from the table and values in the wrong form.
/// The messages never repeat a value, which may be a secret.
pub fn check(item: &str) -> Result<()> {
    let (name, has_value) = match item.split_once('=') {
        Some((name, _)) => (name, true),
        None => (item, false),
    };
    let Some(option) = all().find(|o| o.names.contains(&name) || o.aliases.contains(&name)) else {
        if has_value {
            bail!("unknown mount option {name}");
        }
        bail!("expected a supported mount flag or key=value");
    };
    match (&option.value, has_value) {
        (Value::Flag, true) => bail!("{name} is a flag and takes no value"),
        (Value::Required(value), false) => bail!("{name} requires a value, {name}={value}"),
        _ => Ok(()),
    }
}

pub fn short_help() -> String {
    format!("{COMMANDS}\nRun gitfs --help to list all mount options.")
}

fn wrap(out: &mut String, indent: usize, text: &str) {
    let mut width = 80;
    for word in text.split(' ') {
        if width + 1 + word.len() > 80 {
            out.push('\n');
            out.push_str(&" ".repeat(indent));
            width = indent;
        } else {
            out.push(' ');
            width += 1;
        }
        out.push_str(word);
        width += word.len();
    }
}

pub fn long_help() -> String {
    let mut out = format!("{COMMANDS}\n\nMount options (-o):");
    wrap(&mut out, 2, INTRO);
    for (title, options) in SECTIONS {
        out.push_str(&format!("\n\n{title}:"));
        for option in *options {
            let syntax: Vec<_> = option
                .names
                .iter()
                .map(|name| match option.value {
                    Value::Flag => name.to_string(),
                    Value::Optional(value) => format!("{name}[={value}]"),
                    Value::Required(value) => format!("{name}={value}"),
                })
                .collect();
            wrap(&mut out, 2, &syntax.join(", "));
            let mut help = option.help.to_owned();
            if !option.default.is_empty() {
                help.push_str(&format!(
                    " [default:\0{}]",
                    option.default.replace(' ', "\0")
                ));
            }
            if !option.aliases.is_empty() {
                help.push_str(&format!(" [aliases:\0{}]", option.aliases.join(",\0")));
            }
            if option.linux {
                help.push_str(" [Linux\0only]");
            }
            wrap(&mut out, 10, &help);
        }
    }
    out.replace('\0', " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Cli;
    use clap::{CommandFactory, Parser};
    use nix::unistd::{Gid, Group, Uid, User};
    use std::collections::HashSet;

    const MANUAL: &str = include_str!("../docs/arguments.md");

    fn parse(options: &str) -> Result<crate::config::Config> {
        Cli::try_parse_from(["gitfs", "-o", options, "git@example.test:org/repo", "/mnt"])?.config()
    }

    fn sample(name: &str, value: &str) -> String {
        match (name, value) {
            ("branches", _) => "main:feature/login".into(),
            ("user", _) => User::from_uid(Uid::effective()).unwrap().unwrap().name,
            ("group", _) => Group::from_gid(Gid::effective()).unwrap().unwrap().name,
            (_, "BOOL") => "true".into(),
            (_, "N" | "MIB" | "SECONDS") => "1".into(),
            (_, "PATH") => "/dev/null".into(),
            (_, "URL") => "https://example.test/a.git".into(),
            (_, "EMAIL") => "a@example.test".into(),
            (_, "LEVEL") => "info".into(),
            (_, "NAME" | "DIR" | "PATTERNS" | "TEXT" | "TARGET" | "DSN") => "notes".into(),
            _ => value.split('|').next().unwrap().into(),
        }
    }

    #[test]
    fn names_are_unique() {
        let mut seen = HashSet::new();
        for name in all().flat_map(|o| o.names.iter().chain(o.aliases)) {
            assert!(seen.insert(name), "{name} is listed twice");
        }
    }

    #[test]
    fn the_parser_implements_every_listed_option() {
        for option in all() {
            let supported = cfg!(target_os = "linux") || !option.linux;
            for name in option.names.iter().chain(option.aliases) {
                let mut forms = Vec::new();
                match option.value {
                    Value::Flag => {
                        forms.push(name.to_string());
                        assert!(parse(&format!("{name}=true")).is_err(), "{name}=true");
                    }
                    Value::Optional(value) => {
                        forms.push(name.to_string());
                        forms.push(format!("{name}={}", sample(name, value)));
                    }
                    Value::Required(value) => {
                        forms.push(format!("{name}={}", sample(name, value)));
                        let err = format!("{:#}", parse(name).err().unwrap());
                        assert_eq!(err, format!("{name} requires a value, {name}={value}"));
                    }
                }
                for form in forms {
                    match parse(&form) {
                        Ok(_) => (),
                        Err(e) if !supported => {
                            assert!(format!("{e:#}").contains("requires Linux"), "{form}: {e:#}")
                        }
                        Err(e) => panic!("{form}: {e:#}"),
                    }
                }
            }
        }
    }

    #[test]
    fn unlisted_options_are_rejected_without_echoing_values() {
        for (options, message) in [
            ("typo=secret", "unknown mount option typo"),
            ("secret", "expected a supported mount flag or key=value"),
            ("ro=secret", "ro is a flag and takes no value"),
            ("password", "password requires a value, password=TEXT"),
        ] {
            assert_eq!(format!("{:#}", parse(options).err().unwrap()), message);
        }
        assert_eq!(parse("password=a=b").unwrap().credentials.password, "a=b");
    }

    /// Remove code spans and keep the text of links.
    fn plain(cell: &str) -> String {
        let mut out = String::new();
        let mut rest = cell.trim();
        while let Some((before, link)) = rest.split_once('[') {
            let (text, after) = link.split_once("](").unwrap();
            out.push_str(before);
            out.push_str(text);
            rest = after.split_once(')').unwrap().1;
        }
        out.push_str(rest);
        out.replace('`', "")
    }

    #[test]
    fn the_manual_and_the_help_list_the_same_options() {
        for name in all().flat_map(|o| o.names.iter().chain(o.aliases)) {
            assert!(
                MANUAL.contains(&format!("`{name}`")),
                "docs/arguments.md does not mention `{name}`"
            );
        }
        let mut rows = 0;
        let mut in_options = false;
        for line in MANUAL.lines() {
            let cells: Vec<_> = line.split('|').map(str::trim).collect();
            if cells.len() < 5 {
                in_options = false;
            } else if cells[1] == "Option" {
                in_options = true;
            } else if in_options && !cells[1].starts_with("---") {
                for name in cells[1].split(',').map(plain) {
                    let option = all()
                        .find(|o| o.names.contains(&name.as_str()))
                        .unwrap_or_else(|| panic!("{name} is missing from the built-in help"));
                    assert_eq!(option.default, plain(cells[2]), "default of {name}");
                    assert_eq!(
                        option.linux,
                        cells[3].contains("Linux only") || cells[3].contains("Linux flag"),
                        "platform of {name}"
                    );
                    rows += 1;
                }
            }
        }
        let documented = all().filter(|o| !o.default.is_empty());
        assert_eq!(rows, documented.map(|o| o.names.len()).sum::<usize>());
    }

    #[test]
    fn long_help_is_a_complete_reference_and_short_help_stays_brief() {
        let long = Cli::command().render_long_help().to_string();
        assert!(long.lines().all(|line| line.len() <= 80), "{long}");
        for option in all() {
            for name in option.names {
                let start = match option.value {
                    Value::Flag => name.to_string(),
                    Value::Optional(value) => format!("{name}[={value}]"),
                    Value::Required(value) => format!("{name}={value}"),
                };
                assert!(
                    long.contains(&format!("\n  {start}")) || long.contains(&format!(", {start}")),
                    "{start}"
                );
            }
            for text in [option.default].iter().chain(option.aliases) {
                assert!(long.contains(text), "{text}");
            }
        }
        let short = Cli::command().render_help().to_string();
        assert!(short.contains("gitfs --help"));
        assert!(!short.contains("depth") && short.lines().count() < 25);
    }
}
