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
| `depth` | 0 | Since 2.3.0. Initial Git history depth. Zero requests all available history. Later commits accumulate |
| `cache` | false | Since 2.3.0. Reuse a private checkout per remote, branch and depth. Mutually exclusive with `repo_path` |
| `cache_dir` | Unset | Since 2.3.0. Enables caching in a dedicated directory owned by the mounting user with mode 0700. Conflicts with `cache=false` and `repo_path` |
| `repo_path` | Temporary | Dedicated checkout. Initially empty or absent. Explicit paths persist and can be reused after a clean shutdown |
| `search_index` | Off | Since 2.4.0. [Index one directory for agent search](#agent-search) on read-only Linux mounts |
| `singlethread` | Off | Since 2.4.0. Linux flag to serve one FUSE request at a time for a dedicated reader |
| `current_path` | `current` | Writable directory name. Use `/` to put the working tree at the mount root |
| `history_path` | `history` | Read-only directory name. This name is reserved at the root, including in root mode |
| `max_size` | 10 | Maximum resulting write end or truncate length in MiB. Zero disables the limit |
| `max_offset` | 0 | Maximum write start in MiB. Zero disables the additional offset limit |
| `metadata_timeout` | 1 on writable Linux mounts in development builds, 30 on supported Linux `ro` mounts, 1 on other Linux `ro` mounts, 0 on macOS | Kernel metadata lifetime in seconds. Accepts fractional values from 0 to 30 on Linux `ro`, 0 to 1 elsewhere. See [kernel requirements](#kernel-cache-behavior). Zero also disables page reuse across opens. |
| `cache_size` | 800 | Number of cached snapshot path lookups. Zero disables caching |
| `ignore_file` | Empty | Extra Git ignore rules loaded at startup |
| `hard_ignore` | Empty | Additional glob patterns separated by a vertical bar, for example `*.bak&#124;cache` |
| `max_open_files` | -1 | Process soft file descriptor limit. -1 leaves it unchanged |

### Kernel cache behavior

The development build caches metadata for up to one second on writable Linux mounts. GitFS 2.4.0 defaults to zero on writable mounts. Use `-o metadata_timeout=0` to disable caching. The development build requires libfuse notifications and custom I/O for writable caching. It skips attribute caching for files with multiple hard links and invalidates affected history dates on local commits. Changes made directly in the backing checkout can remain invisible until expiry. Edit files through the mount.

Since 2.3.0, Linux invalidates cached attributes and file pages for changed paths and their parent directories after checkout, before `gitfs sync --wait` reports success. GitFS 2.3.0 caches attributes for one second by default on read-only Linux mounts and rechecks names on every lookup.

GitFS 2.4.0 also caches existing names when the kernel supports FUSE entry expiry (protocol 7.38 or newer) and libfuse provides the required notification and I/O functions. A checkout expires changed names so the next lookup rechecks them. Missing names stay uncached. This works for renamed and deleted entries and for changes in file type. Expiry preserves submounts.

On little-endian Linux, read-only mounts with entry expiry enabled also reuse file pages across opens. The kernel can keep pages past the metadata timeout until checkout invalidates them or memory pressure evicts them. Set `-o ro,metadata_timeout=0` to opt out. Writable mounts do not request page reuse, even with a positive timeout.

On these read-only mounts, GitFS also uses Linux's zero-message opens when the kernel supports them and libfuse can handle termination signals. After the first open, Linux skips per-file open and release requests. On a page miss GitFS reads by path, so a Git LFS download or a backing file error can occur on first read. A descriptor held across checkout can see the new version or return an error if its path disappears. Use `history/` to pin a specific version.

With zero-message opens, GitFS 2.4.0 keeps attributes and existing names for up to **30 seconds** by default. A checkout invalidates changed paths, their parents and affected `history/` dates, even for an empty commit. Unchanged files can stay warm. This setting does not change how often GitFS fetches. Use `-o ro,metadata_timeout=1` for a one-second limit. When zero-message opens are unavailable, GitFS caps the Linux timeout at one second.

On the same mounts, GitFS can include file attributes in Linux `READDIRPLUS` replies for working directories. GitFS reuses sorted working-directory names across scans for up to `metadata_timeout`. Checkout evicts affected listings before releasing the checkout lock. An enumeration already in progress keeps its original names. Each page still uses current attributes when requested.

The name cache holds up to 256 directories and budgets 4 MiB for paths, string headers and names per mount. Open handles and allocation overhead can use additional memory. Larger listings stay on their open handles only. A repeat scan within `metadata_timeout` can skip those extra checks. GitFS remembers up to 256 directory timestamps for that decision. The kernel still requests missing or expired entries, and a repeat scan does not extend the timeout. A names-only listing can cost more if Linux asks for attributes that the caller never uses.

On mounts with zero-message opens and Git LFS enabled, GitFS checks files of 120 to 1,024 bytes for LFS pointers when reporting their size. For an ordinary file, GitFS can reuse those bytes once before `metadata_timeout` expires. It rechecks the backing file’s device, inode, size and change timestamp before use. Later metadata requests can skip the pointer check if the same identity still matches. Actual pointers always go through normal LFS resolution. GitFS keeps at most 1,024 results per mount (up to 1 MiB of file contents plus paths and bookkeeping) and discards them before checkout.

GitFS drops its last read handle before changing the checkout. If Linux still sends open requests, GitFS pauses page reuse and retires affected readers during checkout. Reopen the path if a read or stat returns `ESTALE`. A failed inode notification disables reuse for the rest of that mount. With zero-message opens, Linux cannot resume sending open requests. An inode notification failure therefore fails sync and stops the read-only mount to prevent stale reads. Remount to resume.

If entry expiry is unavailable, Linux keeps checking names on every lookup. If inode notifications are unavailable too, Linux disables metadata caching. A failed name expiry is logged and the worker waits for the effective timeout (up to 30 seconds) before completing sync. Writable mounts still default to zero. Changes made directly to the backing checkout bypass GitFS and its notifications.

GitFS 2.2.0 and macOS default to zero and cache both names and attributes when given a positive timeout. Changes may remain stale until that timeout expires on those versions.

## Agent search

On Linux, GitFS 2.4.0 can index **one directory on a read-only mount**. Set `search_index` to a path relative to the working tree, or `.` for the working tree root. The default is off. A writer can use a separate writable mount of the same branch.

For a repository with text notes in `memory/archive`, mount the branch and query it as follows.

```sh
mkdir notes
sudo mount -t fuse.gitfs -o ro,branch=main,search_index=memory/archive \
  /srv/memory.git notes
sudo gitfs search notes/current/memory/archive "escalate to payments"
```

Search returns a JSON array of matching filenames in sorted order. No matches returns `[]`. Match text literally and case-sensitively anywhere in a file. Use `--` before the query if it begins with a dash. Read the selected files through the mount. A concurrent checkout may change a file between the search and the read.

For repeated searches, keep a single process open with `--stdin`. Send one literal UTF-8 query per line. GitFS flushes one JSON array per answer, so an agent can wait for a reply before sending its next question.

```sh
printf '%s\n' 'escalate to payments' 'close after retry' |
  sudo gitfs search --stdin notes/current/memory/archive
```

The client opens the indexed directory once. Every line reaches the mounted filesystem for a permission check and a lookup against the current index. LF and CRLF are accepted. EOF closes the client. A blank, invalid or oversized query or a failed lookup ends the process with a nonzero status and a diagnostic on stderr. Use a single command-line query for text that contains a newline. Close the process before unmounting and reopen it if you replace the indexed directory itself.

For a dedicated Linux mount where one agent waits for each reply, try `-o ro,search_index=memory/archive,singlethread`. This runs all FUSE callbacks on one thread. The sync and control workers remain separate. Keep the default worker pool on shared mounts or when reading LFS objects. A slow read or download in single-thread mode blocks other filesystem requests on that mount.

An agent only needs the indexed directory. For example, mount with `allow_other,user=agent` on a host with that account, then expose just `notes/current/memory/archive` at `/memory/archive` with a read-only bind mount. Search is restricted to root and the UID that owns the mounted files. `allow_other` also permits other host users to access ordinary files subject to their permissions. Keep the parent mount private if necessary.

Without a GitFS executable in the agent, read the same JSON through a Linux extended attribute.

```python
import json
import os

query = "escalate to payments"
names = json.loads(os.getxattr("/memory/archive", "user.gitfs.search." + query))
```

* Only direct, owner-readable regular files with UTF-8 names and UTF-8 contents are indexed. Subdirectories, symlinks, NUL-containing files, GitFS metadata, and LFS pointers with LFS enabled are excluded. Search never downloads LFS objects.
* Queries take 1–237 UTF-8 bytes without NUL. The JSON result is limited to 64 KiB. Narrow the query if it overflows. Queries are visible in attribute names and may appear in tracing or debug logs.
* The directory can contain up to 4,096 entries, including skipped entries. The index build can read up to 8 MiB of file contents, including binary files. Exceeding either limit fails the query. Results are never silently truncated.
* The first query builds a private in-memory index under the filesystem lock. A large build can delay other requests. The text, names and lookup tables live until invalidation or unmount. No index file enters the checkout or Git history.
* The mount keeps up to four successful queries and their JSON answers in RAM, including empty results. A repeated query can reuse an answer after the usual path and ownership checks. At most 256 KiB of answer data is retained per index. A checkout affecting the indexed directory clears these answers before the next lookup.
* The next query refreshes edited notes after a checkout. Membership changes, failed checkouts and unavailable change tracking can trigger a full rebuild. An ordinary poll without changes retains the index when change tracking is available. Use `gitfs sync --wait` on the host for an immediate refresh from upstream. Direct edits to the private backing tree bypass checkout notifications.

## Git LFS

See [Git LFS setup and recovery](usage.md#git-lfs). Transfer operations require the Git LFS client on PATH. These options are available starting in GitFS 2.1.0.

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
