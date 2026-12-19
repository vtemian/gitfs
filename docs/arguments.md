---
title: Mount options
description: GitFS 2.5.0 mount flags, default values and limits.
---

`gitfs REMOTE MOUNT -o key=value,key=value`

`sudo mount -t fuse.gitfs -o key=value,key=value REMOTE MOUNT`

Use an empty directory for `MOUNT`. The branch must already exist. For the direct command, you can repeat `-o`. Later values win. A value may contain `=` but not a comma. Boolean options accept `true`, `false`, `1` or `0`. Unknown options fail the mount.

The [Linux mount helper](usage.md#linux-mount) also accepts `exec`, `noexec`, `atime`, `noatime`, `sync`, `async` and `dirsync`. GitFS keeps FUSE’s `nodev,nosuid` defaults.

## Checkout and views

| Option | Default | Meaning |
| --- | --- | --- |
| `ro`, `rw` | `rw` | Mount read-only or writable. History is always read-only |
| `branch` | `main` | Existing branch to clone, fetch and push |
| `depth` | 0 | Initial Git history depth. Zero requests all available history. Later commits accumulate |
| `cache` | false | Reuse a private checkout per remote, branch and depth. Mutually exclusive with `repo_path` |
| `cache_dir` | Unset | Enables caching in a dedicated directory owned by the mounting user with mode 0700. Conflicts with `cache=false` and `repo_path` |
| `repo_path` | Temporary | Dedicated checkout. Initially empty or absent. Explicit paths persist and can be reused after a clean shutdown |
| `search_index` | Off | [Index one directory for agent search](#agent-search) on read-only Linux mounts |
| `singlethread` | Off | Linux flag. Serve one FUSE request at a time. A slow read blocks other requests |
| `current_path` | `current` | Working directory name. Use `/` to put the working tree at the mount root |
| `history_path` | `history` | Read-only directory name. This name is reserved at the root, including in root mode |
| `max_size` | 10 | Maximum resulting write end or truncate length in MiB. Zero disables the limit |
| `max_offset` | 0 | Maximum write start in MiB. Zero disables the additional offset limit |
| `metadata_timeout` | [By mount](#kernel-cache-behavior) | Kernel attribute lifetime in seconds |
| `cache_size` | 800 | Number of cached snapshot path lookups. Zero disables caching |
| `ignore_file` | Empty | Extra Git ignore rules loaded at startup |
| `hard_ignore` | Empty | Additional glob patterns separated by a vertical bar, for example `*.bak\|cache` |
| `max_open_files` | -1 | Process soft file descriptor limit. -1 leaves it unchanged |

Keep each cache private. GitFS does not evict old checkouts. Before removing one, unmount it and check for [unpublished work](synchronization.md#after-a-failed-unmount), including LFS objects. Reusing an explicit `repo_path` requires the same remote, branch and depth.

### Kernel cache behavior

`metadata_timeout` controls how long the kernel can reuse file attributes. It does not set the fetch interval. A checkout invalidates the paths that changed, their parents and the affected dates under `history/`. Edit through the mount. Changes made directly in the private checkout bypass those notifications.

| Mount | Default in seconds |
| --- | --- |
| Writable Linux | 1 with notifications and custom I/O, otherwise 0 |
| Read-only Linux | 30 with zero-message opens, 1 with basic invalidation, otherwise 0 |
| macOS | 0 |

Fractional seconds are allowed. The upper limit is one second except on Linux read-only mounts with zero-message opens, where it is 30. Set `metadata_timeout=0` to disable metadata caching and page reuse across opens.

On writable mounts GitFS skips attribute caching for files with multiple hard links. On supported read-only Linux mounts the kernel can reuse file pages and skip repeated open requests. An open file can then reflect a later checkout or fail if its path disappears. Read a [snapshot](filesystem.md#snapshots) when you need an exact version.

If a read returns `ESTALE`, reopen the file. If an invalidation failure stops a read-only mount, remount it. See [checkout and cache invalidation](how-it-works.md#checkout-and-cache-invalidation).

## Agent search

`search_index` names one directory relative to `current/` on a read-only Linux mount. Use `.` for the root. The first query builds an in-memory index. A checkout affecting that directory invalidates cached answers. Unmounting discards the index.

`gitfs search DIRECTORY QUERY` prints a sorted JSON array of matching filenames. The match is literal and case-sensitive. Use `--` before a query beginning with a dash. For [repeated queries](examples.md#search-a-shared-notebook), `--stdin` accepts one UTF-8 query per line. A blank line or failed lookup ends the process with an error. Close it before unmounting.

| Limit | Value |
| --- | --- |
| Directory | 4,096 entries, including skipped entries |
| Contents examined | 8 MiB, including binary files |
| Query | 1–237 UTF-8 bytes without NUL |
| Answer | 64 KiB of JSON. A larger result fails instead of being truncated |

Search includes only direct, owner-readable regular files with UTF-8 names and text. It skips symbolic links, files containing NUL, GitFS metadata and active LFS pointers. Search never downloads LFS objects.

Only root and the UID that owns the mounted files can query the index. Clients can also read the directory attribute `user.gitfs.search.QUERY`. Query text may appear in traces or debug logs.

## Git LFS

The [Git LFS client](examples.md#git-lfs) needs its own credentials. Use an SSH agent or a Git credential helper. GitFS does not pass its `password` option to the LFS client.

| Option | Default | Meaning |
| --- | --- | --- |
| `lfs_enabled` | true | Resolve LFS pointers in both views and store matching writes as pointers |
| `lfs_size_threshold` | 100 | Select files at or above this size in MiB in addition to `filter=lfs`. Zero disables size selection. The separate `max_size` limit still applies |
| `lfs_auto_fetch` | true | Download missing LFS payloads on demand. False limits reads to the local cache |
| `lfs_auto_push` | true | Upload LFS objects before Git push. False requires persistent storage (`repo_path` or a persistent cache) and leaves object uploads to the operator |

With `lfs_auto_push=false` a push can leave other clients with pointers they cannot resolve. Keep `.git/lfs/objects` with the checkout. After unmounting, find each missing object's SHA-256 in the Git pointer. From the saved checkout, run `git lfs push --object-id origin OID` with the hexadecimal digest alone. Uploading the entire history can fail if this checkout never downloaded older objects.

If an automatic upload failed, upload the missing objects before pushing any outstanding Git commits.

## Synchronization and identity

| Option | Default | Meaning |
| --- | --- | --- |
| `committer_name` | User name | Git author and committer name |
| `committer_email` | User and host name | Git author and committer email |
| `merge_timeout` | 5 | Quiet period in seconds before processing writes |
| `fetch_timeout` | 30 | Active polling interval in seconds, including while a writer is open |
| `min_idle_times` | 10 | Number of quiet periods without filesystem requests or open writers before idle polling |
| `idle_fetch_timeout` | 1800 | Idle polling interval in seconds |
| `username` | URL user | Username for HTTP authentication with a password |
| `password` | Empty | HTTP password or token. Prefer a Git credential helper to keep secrets out of process arguments |
| `ssh_user` | URL user or git | SSH login |
| `ssh_key` | ~/.ssh/id_rsa if present | SSH private key. With no key file configured GitFS uses the SSH agent |

The legacy spellings `commiter_name`, `commiter_email`, `key` and `fetch_delay` are accepted. Polling intervals and the quiet period accept positive fractional seconds.

## FUSE and logging

On Linux, `allow_root` and `allow_other` also work as bare flags. Non-root mounts may require `user_allow_other` in `/etc/fuse.conf`. Use `allow_root=false` for an owner-only mount.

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
