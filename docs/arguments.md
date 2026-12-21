---
title: Mount options
description: Configure the branch, checkout, sync interval, authentication, permissions and logging for a GitFS mount.
---

Pass options with `-o`. For example, mount only the latest commit of a public GitHub repository and keep it read-only.

```sh
mkdir demo
gitfs https://github.com/vtemian/gitfs.git demo \
  -o ro,depth=1,allow_root=false
```

Separate options with commas or repeat `-o`. Later values override earlier ones. Values can contain equals signs. Use `true` or `false` for booleans. GitFS rejects unknown options and invalid values.

## Checkout and views

| Option | Default | Meaning |
| --- | --- | --- |
| `ro`, `rw` | `rw` | Mount read-only or allow writes. The last flag wins |
| `branch` | `main` | Existing branch to clone, fetch and push |
| `depth` | 0 | Initial Git history depth. Zero requests all available history. Later commits accumulate |
| `cache` | false | Reuse a private checkout per remote, branch and depth. Mutually exclusive with `repo_path` |
| `cache_dir` | Unset | Enables caching in a dedicated directory owned by the mounting user with mode 0700. Conflicts with `cache=false` and `repo_path` |
| `repo_path` | Temporary | Dedicated checkout. Initially empty or absent. Explicit paths persist and can be reused after a clean shutdown |
| `search_index` | Off | [Index one directory for agent search](#agent-search) on writable or read-only mounts |
| `search_transport` | `ioctl` for `rw`, `xattr` for `ro` | Linux only. Set `xattr` on writable mounts for [older clients and direct attribute reads](#agent-search) |
| `singlethread` | Off | Linux flag to serve one FUSE request at a time for a dedicated reader |
| `current_path` | `current` | Writable directory name. Use `/` to put the working tree at the mount root |
| `history_path` | `history` | Read-only directory name. This name is reserved at the root, including in root mode |
| `max_size` | 10 | Maximum resulting write end or truncate length in MiB. Zero disables the limit |
| `max_offset` | 0 | Maximum write start in MiB. Zero disables the additional offset limit |
| `metadata_timeout` | [By platform](#kernel-cache-behavior) | Linux kernel metadata lifetime in seconds. On macOS, omit this option or use zero |
| `cache_size` | 800 | Number of cached snapshot path lookups. Zero disables caching |
| `ignore_file` | Empty | Extra Git ignore rules loaded at startup |
| `hard_ignore` | Empty | Additional glob patterns separated by a vertical bar, for example `*.bak&#124;cache` |
| `max_open_files` | -1 | Process soft file descriptor limit. -1 leaves it unchanged |

## Git LFS

See [Git LFS setup and recovery](mounts.md#git-lfs). Install the Git LFS client for transfers.

| Option | Default | Meaning |
| --- | --- | --- |
| `lfs_enabled` | true | Resolve LFS pointers in both views and store matching writes as pointers |
| `lfs_size_threshold` | 100 | Select files at or above this size in MiB in addition to `filter=lfs`. Zero disables size selection. The separate `max_size` limit still applies |
| `lfs_auto_fetch` | true | Download missing LFS payloads on demand. False limits reads to the local cache |
| `lfs_auto_push` | true | Upload LFS objects before Git push. False requires persistent storage (`repo_path` or a persistent cache) and leaves object uploads to the operator |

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
| `ssh_key` | `~/.ssh/id_rsa` | SSH private key. If the default file is absent and you omit this option, GitFS uses the SSH agent |

The legacy spellings `commiter_name`, `commiter_email`, `key` and `fetch_delay` are accepted. The polling and merge intervals accept positive fractional seconds.

## Mount permissions and logging

On Linux, [`mount -t fuse.gitfs`](mounts.md#linux-mount) also accepts `exec`, `noexec`, `atime`, `noatime`, `sync`, `async` and `dirsync`. GitFS keeps FUSE’s `nodev,nosuid` defaults even if the helper passes `dev,suid`. Bare `allow_other` and `allow_root` are equivalent to setting them to `true`.

| Option | Default | Meaning |
| --- | --- | --- |
| `user`, `group` | Effective user and group | Names used for the ownership displayed by GitFS. Process privileges stay unchanged |
| `foreground` | false | Keep the mount in this terminal |
| `allow_root` | true | Linux only. Allow the mounting user and root |
| `allow_other` | false | Linux only. Allow other users subject to kernel permissions. Takes precedence over allow_root |
| `debug` | false | Enable debug logging. On Linux, also enable FUSE diagnostics and run in the foreground |
| `log` | syslog | System log, a daily rotated file, or `-` for stdout in foreground mode |
| `log_level` | warning | error, warning, info or debug |
| `sentry_dsn` | `SENTRY_DSN` | Send fixed error categories and the GitFS version asynchronously. Detailed messages stay local. An empty value disables reporting |

### FUSE and logging

For a Linux mount that fails at startup, add `-o debug=true,log=-` to see the FUSE requests in your terminal. Debug output may contain filenames and search text. Remove the options when you finish troubleshooting.

## Kernel cache behavior

On Linux, set `-o metadata_timeout=0` to disable kernel caching. This setting is independent of `fetch_timeout`, which controls how often GitFS checks the remote.

| Mount | Default | Requirements |
| --- | --- | --- |
| Linux, writable | Up to 1 s | libfuse notifications and custom I/O. Otherwise metadata caching is off |
| Linux, read-only | Up to 30 s | Requires zero-message opens. Falls back to at most 1 s without them and 0 without inode notifications |
| macOS | Managed by FSKit | GitFS rejects positive metadata timeouts |

Linux accepts fractional seconds, up to 30 seconds for `ro` mounts and one second for writable mounts. Edit files through `current/`. Changes in the private checkout bypass cache invalidation.

On Linux, checkout invalidates changed paths, their parents and affected history dates before `gitfs sync --wait` succeeds. Writable mounts skip attribute caching for files with multiple hard links. A local commit also invalidates the affected history date.

On read-only mounts, [entry expiry](../benchmarks/memory/entries.md) requires FUSE protocol 7.38 or newer and libfuse notification support. Linux can cache existing names and, on little-endian systems, [file pages across opens](../benchmarks/memory/pages.md). Missing names stay uncached. A failed name expiry delays sync until the timeout.

With [zero-message opens](../benchmarks/memory/open.md), Linux skips per-file open and release requests after the first open. A first read can trigger a Git LFS download. A descriptor held across checkout may see newer data or a missing file. Read from `history/` to pin a version.

If a read returns `ESTALE`, reopen the file. A failed inode notification disables page reuse. With zero-message opens the mount must stop instead to prevent stale reads. Remount to resume.

## Agent search

GitFS 3.0.0 supports indexed search on writable mounts. On Linux, [GitFS 2.5.0](https://github.com/vtemian/gitfs/blob/v2.5.0/docs/arguments.md#agent-search) requires a read-only mount for indexing. See [what happens to a search after a write](https://gitfs.md/blog/search-agent-memory-after-a-write/).

On Linux and macOS, set `search_index` to one directory relative to `current/`. Use `.` for the root of the working tree. This example gives an agent a writable mount and indexes text files directly under `memory/archive` in a local repository. Add `ro` for a read-only mount.

```sh
mkdir notes
gitfs /srv/memory.git notes \
  -o allow_root=false,search_index=memory/archive
gitfs search notes/current/memory/archive "escalate to payments"
```

The result is a sorted JSON array of matching filenames, or `[]`. Matches are literal and case-sensitive. Read the files through the mount. A write or checkout can change a file between search and read.

Write through `current/`. The next query sees writes that have reached GitFS, even while the file is open and before GitFS commits or pushes. For a note that should appear all at once, write a temporary file outside the indexed directory on the same mount and rename it into place.

Use `--` before a query beginning with a dash. For repeated searches send one UTF-8 query per line. The client flushes each answer and stops on an invalid query. Close the client before unmounting or replacing the indexed directory.

```sh
printf '%s\n' 'escalate to payments' 'close after retry' |
  gitfs search --stdin notes/current/memory/archive
```

On macOS, run `gitfs search` as the user who mounted the repository. The CLI uses that user's private socket, just like `gitfs status` and `gitfs sync`. The mounting user must also own the mounted files. Only a mount started by root is exempt from this ownership check.

On Linux, `gitfs search` and `gitfs search --stdin` detect the transport automatically. Writable mounts with `search_index` default to `ioctl` to [avoid repeated kernel requests on writes](https://gitfs.md/blog/fuse-security-capability/). If a large answer changes between pages, retry the query. Read-only mounts use `xattr`.

For Python `os.getxattr`, older GitFS clients or a sandbox that blocks directory ioctls, set `search_transport=xattr` when creating the writable mount. Use this alternative to the mount command above.

```sh
gitfs /srv/memory.git notes \
  -o allow_root=false,search_index=memory/archive,search_transport=xattr
```

With `xattr`, a process can read the same JSON through a directory extended attribute, even through a bind mount.

```python
import json
import os

query = "escalate to payments"
names = json.loads(os.getxattr("notes/current/memory/archive", "user.gitfs.search." + query))
```

- **Linux access** is limited to root and the UID that owns the mounted files. `allow_other` can expose ordinary files to other local users. Queries may appear in traces.
- **Files** must be regular, owner-readable UTF-8 text with UTF-8 names. Subdirectories, symlinks, NUL-containing files, GitFS metadata and active LFS pointers are excluded.
- **Limits** are 1–237 bytes per query, 64 KiB per answer, 4,096 directory entries including skipped items, and 8 MiB of file contents including binary data. Excess input or output fails the query.
- **Indexing** starts on the first query. GitFS keeps the index and up to four answers in memory. The next query after local edits or a Git checkout refreshes changed entries. Replacing the indexed directory triggers a rebuild. See [search latency after a write](../benchmarks/memory/writable-index.md).
- **`singlethread`** can help a dedicated Linux reader. On a shared mount, one slow read or LFS transfer would block other requests. See the [Linux search benchmarks](../benchmarks/memory/index.md).
