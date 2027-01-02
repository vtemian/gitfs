---
title: Mount options
description: Configure the branch, checkout, sync interval, authentication, permissions and logging for a GitFS mount.
---

On Linux, pass options to `mount` with `-o`. This example mounts only the latest commit of a public repository. The `allow_other` option lets other local users read the files.

```sh
mkdir demo
sudo mount -t fuse.gitfs -o ro,allow_other,depth=1 \
  https://github.com/vtemian/gitfs.git demo
ls demo/current
sudo umount demo
```

Separate options with commas or repeat `-o`. Later values override earlier ones. Values can contain equals signs. Use `true` or `false` for booleans. GitFS rejects unknown options and invalid values.

## Checkout and views

| Option | Default | Meaning |
| --- | --- | --- |
| `ro`, `rw` | `rw` | Mount read-only or allow writes. The last flag wins |
| `branch` | `main` | Existing branch to clone, fetch and push |
| `branches` | Unset | Up to 16 existing branches to [mount side by side](filesystem.md#several-branches-side-by-side), separated by colons. Omit `branch` and leave `depth` at zero. Available in source builds from `main` |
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
| `fallback_url` | Unset | [Alternate HTTPS or SSH URL](synchronization.md#use-a-fallback-url) for the same repository when a sync connection fails. Requires GitFS 3.1.0 or later. The macOS 3.0.0 package lacks this option |
| `username` | URL user | Username for HTTP authentication with a password |
| `password` | Empty | HTTP password or token. Prefer a Git credential helper to keep secrets out of process arguments |
| `ssh_user` | URL user or git | SSH login |
| `ssh_key` | `~/.ssh/id_rsa` | SSH private key. If the default file is absent and you omit this option, GitFS uses the SSH agent |

The legacy spellings `commiter_name`, `commiter_email`, `key` and `fetch_delay` are accepted. The polling and merge intervals accept positive fractional seconds.

## Mount permissions and logging

On Linux, [`mount -t fuse.gitfs`](mounts.md#linux-mount) also accepts `exec`, `noexec`, `atime`, `noatime`, `sync`, `async` and `dirsync`. It accepts and ignores `defaults`, `_netdev`, `dev`, `suid`, `nodev` and `nosuid`. GitFS keeps FUSE’s `nodev,nosuid` defaults even if the helper passes `dev,suid`. Bare `allow_other` and `allow_root` are equivalent to setting them to `true`.

| Option | Default | Meaning |
| --- | --- | --- |
| `user`, `group` | Effective user and group | Names used for the ownership displayed by GitFS. Process privileges stay unchanged |
| `foreground` | false | Keep the mount in this terminal |
| `progress` | auto | Show startup phases on stderr while the repository is cloned and mounted. `auto` enables them when stderr is a terminal. Use `true` or `false` to override |
| `allow_root` | true | Linux only. Allow the mounting user and root |
| `allow_other` | false | Linux only. Allow other users subject to kernel permissions. Takes precedence over allow_root |
| `debug` | false | Enable debug logging. On Linux, also enable FUSE diagnostics and run in the foreground |
| `log` | syslog | System log, a daily rotated file, or `-` for stdout in foreground mode |
| `log_level` | warning | error, warning, info or debug |
| `sentry_dsn` | `SENTRY_DSN` | Send fixed error categories and the GitFS version asynchronously. Detailed messages stay local. An empty value disables reporting |

### Startup progress

Since GitFS 3.1.0, when you start a mount from a terminal, GitFS shows the current startup phase on stderr:

```text
gitfs: Fetching objects 45% (5380/11956), 12.4 MiB
gitfs: Resolving deltas 100% (7741/7741)
gitfs: Checking out files 100% (1893/1893)
gitfs: Indexing history
gitfs: Starting the filesystem
gitfs: Mounted at /mnt/data
```

Counts appear when fetching objects, resolving deltas or checking out files reports a total. Other phases show only their name. A local path cloned without a transfer and a reused `repo_path` report phases without counts. `Mounted at` is printed only after the mount accepts requests. If startup fails, the error follows the last phase.

Progress lines contain fixed phase names, counters and the mount point. They never include the remote URL, credentials or messages from the server. Mounts started from scripts, `/etc/fstab` or a service stay quiet because stderr isn't a terminal. Set `-o progress=false` to silence an interactive mount, or `-o progress=true` to write progress to a pipe or file. There, rapid updates are combined into at most one line per second, plus the final count of each phase.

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

On Linux, GitFS invalidates changed paths, their parents and affected history dates as part of checkout. Writable mounts skip attribute caching for files with multiple hard links. A local commit also invalidates the affected history date.

On read-only mounts, [entry expiry](../benchmarks/memory/entries.md) requires FUSE protocol 7.38 or newer and libfuse notification support. Linux can cache existing names and, on little-endian systems, [file pages across opens](../benchmarks/memory/pages.md). Missing names stay uncached. A failed name expiry delays sync until the timeout.

With [zero-message opens](../benchmarks/memory/open.md), Linux skips per-file open and release requests after the first open. A first read can trigger a Git LFS download. A descriptor held across checkout may see newer data or a missing file. Read from `history/` to pin a version.

If a read returns `ESTALE`, reopen the file. A failed inode notification disables page reuse. With zero-message opens the mount must stop instead to prevent stale reads. Remount to resume.

## Agent search

To find a phrase in a folder of Markdown notes, use `grep`. For example, suppose the `main` branch of a local repository has notes in `memory/archive/`.

```sh
mkdir notes
mount -t fuse.gitfs -o ro,allow_root=false /srv/memory.git notes
grep -Fl -e 'escalate to payments' notes/current/memory/archive/*.md
umount notes
```

`-F` treats the phrase literally and `-l` prints each matching path once. The search is case-sensitive. Try the [shared notebook](examples.md#search-a-shared-notebook) to create and search your own notes.

### Optional index

`grep` reads the files directly. The optional GitFS index serves applications that use a separate query interface. There is no POSIX file operation for querying it.

In [GitFS 2.5.0](https://github.com/vtemian/gitfs/blob/v2.5.0/docs/arguments.md#agent-search) the index requires a read-only Linux mount. GitFS 3.0.0 also supports writable mounts and macOS. Set `search_index=memory/archive` at mount time to index files directly in that directory. The path is relative to `current/`. Use `.` for the working tree root.

An indexed query returns a sorted JSON array of matching filenames, or `[]`. Matches are literal and case-sensitive. A write or checkout can change a file between search and read. The next query sees writes that have reached GitFS, even while the file is open and before GitFS commits or pushes. To publish a complete note locally, write a temporary file outside the indexed directory on the same mount and rename it into place. See [what happens to a search after a write](https://gitfs.md/blog/search-agent-memory-after-a-write/).

On Linux, writable indexed mounts default to `ioctl` to [avoid repeated kernel requests on writes](https://gitfs.md/blog/fuse-security-capability/). If a large answer changes between pages, retry the query. Read-only mounts use `xattr`. For older clients or a sandbox that blocks directory ioctls, set `search_transport=xattr` on a writable mount. This makes the JSON available through a directory extended attribute, even through a bind mount.

- **macOS access** uses the mounting user’s private socket. The mounting user must also own the mounted files unless root started the mount.
- **Linux access** is limited to root and the UID that owns the mounted files. `allow_other` can expose ordinary files to other local users. Queries may appear in traces.
- **Files** must be regular, owner-readable UTF-8 text with UTF-8 names. Subdirectories, symlinks, NUL-containing files, GitFS metadata and active LFS pointers are excluded.
- **Limits** are 1–237 bytes per query, 64 KiB per answer, 4,096 directory entries including skipped items, and 8 MiB of file contents including binary data. Excess input or output fails the query.
- **Indexing** starts on the first query. GitFS keeps the index and up to four answers in memory. The next query after local edits or a Git checkout refreshes changed entries. Replacing the indexed directory triggers a rebuild. See [search latency after a write](../benchmarks/memory/writable-index.md).
- **`singlethread`** can help a dedicated Linux reader. On a shared mount, one slow read or LFS transfer would block other requests. See the [Linux search benchmarks](../benchmarks/memory/index.md).
