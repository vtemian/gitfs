---
title: Mount options
linktitle: Arguments
menu:
  global:
    weight: 3
---

Run `gitfs REMOTE_URL MOUNT_POINT -o key=value,key=value`. Repeat `-o` to supply additional options. Later values override earlier ones. Values can contain equals signs. Commas separate options. Use `true` or `false` for booleans. Unknown options and invalid values are rejected.

On Linux, [mount -t fuse.gitfs](usage.md#linux-mount) accepts GitFS options together with `ro`, `rw`, `exec`, `noexec`, `atime`, `noatime`, `sync`, `async` and `dirsync`. Bare `allow_other` and `allow_root` enable their respective options. GitFS keeps FUSE’s `nodev,nosuid` defaults when the helper supplies `dev,suid`.

## Checkout and views

| Option | Default | Meaning |
| --- | --- | --- |
| `branch` | `main` | Existing branch to clone, fetch and push |
| `depth` | 0 | Development build. Initial Git history depth. Zero requests all available history. Later commits accumulate |
| `cache` | false | Development build. Reuse a private checkout per remote, branch and depth. Mutually exclusive with `repo_path` |
| `cache_dir` | Unset | Development build. Enables caching in a dedicated directory owned by the mounting user with mode 0700. Conflicts with `cache=false` and `repo_path` |
| `repo_path` | Temporary | Dedicated checkout. Initially empty or absent. Explicit paths persist and can be reused after a clean shutdown |
| `current_path` | `current` | Writable directory name. Use `/` to put the working tree at the mount root |
| `history_path` | `history` | Read-only directory name. This name is reserved at the root, including in root mode |
| `max_size` | 10 | Maximum resulting write end or truncate length in MiB. Zero disables the limit |
| `max_offset` | 0 | Maximum write start in MiB. Zero disables the additional offset limit |
| `metadata_timeout` | 0 | Optional kernel entry and attribute cache lifetime in seconds (0 to 1). Speeds repeated lookups. After a remote checkout, names, permissions and sizes can remain stale for this interval. Leave at zero when immediate visibility matters. |
| `cache_size` | 800 | Number of cached snapshot path lookups. Zero disables caching |
| `ignore_file` | Empty | Extra Git ignore rules loaded at startup |
| `hard_ignore` | Empty | Additional glob patterns separated by a vertical bar, for example `*.bak&#124;cache` |
| `max_open_files` | -1 | Process soft file descriptor limit. -1 leaves it unchanged |

## Git LFS

See [Git LFS setup and recovery](usage.md#git-lfs). Transfer operations require the Git LFS client on PATH. These options are available starting in GitFS 2.1.0.

| Option | Default | Meaning |
| --- | --- | --- |
| `lfs_enabled` | true | Resolve LFS pointers in both views and store matching writes as pointers |
| `lfs_size_threshold` | 100 | Select files at or above this size in MiB in addition to `filter=lfs`. Zero disables size selection. The separate `max_size` limit still applies |
| `lfs_auto_fetch` | true | Download missing LFS payloads on demand. False limits reads to the local cache |
| `lfs_auto_push` | true | Upload LFS objects before Git push. False requires persistent storage (`repo_path` or the development build’s cache) and leaves object uploads to the operator |

## Synchronization and identity

| Option | Default | Meaning |
| --- | --- | --- |
| `committer_name` | User name | Git author and committer name |
| `committer_email` | user@hostname | Git author and committer email |
| `merge_timeout` | 5 | Quiet period in seconds before processing writes |
| `fetch_timeout` | 30 | Active polling interval in seconds, including while a writer is open |
| `min_idle_times` | 10 | Number of quiet periods without filesystem requests or open writers before idle polling |
| `idle_fetch_timeout` | 1800 | Idle polling interval in seconds |
| `username` | URL user | Username for HTTP authentication with a password |
| `password` | Empty | HTTP password or token. Prefer a Git credential helper to keep secrets out of process arguments |
| `ssh_user` | URL user or git | SSH login |
| `ssh_key` | ~/.ssh/id_rsa if present | SSH private key. With no key file configured GitFS uses the SSH agent |

The legacy spellings `commiter_name`, `commiter_email`, `key` and `fetch_delay` are accepted. Timeouts accept positive fractional seconds.

## FUSE and logging

| Option | Default | Meaning |
| --- | --- | --- |
| `user`, `group` | Effective user and group | Names used for the ownership displayed by FUSE. Process privileges stay unchanged |
| `foreground` | false | Keep the mount in this terminal |
| `allow_root` | true | Allow the mounting user and root |
| `allow_other` | false | Allow other users subject to kernel permissions. Takes precedence over allow_root |
| `debug` | false | Enable verbose FUSE diagnostics and debug logging. FUSE runs in the foreground |
| `log` | syslog | System log, a daily rotated file, or `-` for stdout in foreground mode |
| `log_level` | warning | error, warning, info or debug |
| `sentry_dsn` | SENTRY_DSN environment variable | Send fixed error categories and the GitFS version asynchronously. Detailed messages stay local. An empty value disables reporting |
