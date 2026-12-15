---
title: How GitFS works
linktitle: GitFS internals
menu:
  global:
    weight: 1
---

## Request handling

`src/fuse.rs` loads the high-level FUSE runtime when mounting. The operation table uses the macFUSE 2.9 layout on macOS and the FUSE 3 layout on Linux. Callbacks translate OS errors into negative errno values and dispatch into `src/fs.rs`. Filesystem state is serialized by a mutex. Open handles hold the real working file or immutable snapshot data, so reads use the requested offset.

Paths are matched by directory component. The working view hides Git metadata, checks parent directories for symlinks and applies ignore rules before writes. An empty directory is represented by a hidden `.keep` file. Only modes 0644 and 0755 are accepted by chmod.

## Snapshots

`src/history.rs` walks reachable commits from HEAD and groups them by local calendar day. Each snapshot is identified by its time and ten hexadecimal digits of the commit ID. A bounded cache holds immutable tree lookups. When HEAD advances the walker excludes the previous ancestry. A history lookup never passes a user-supplied revision expression to Git.

## Synchronization

The worker in `src/worker.rs` starts after FUSE initialization. Filesystem changes accumulate until the configured quiet period and the last writable handle closes. One change keeps its descriptive commit message. A batch receives a summary of affected paths, additions and removals. An unchanged tree produces no commit.

The worker uses a separate repository handle for network I/O. It commits pending writes, releases the filesystem lock, fetches the configured branch and rechecks for pending edits. If a new writer appeared during the fetch, checkout waits for another quiet period.

A remote-only change fast-forwards the branch. For divergence, `src/repository.rs` uses libgit2 to merge the two tips in memory. Nonconflicting changes are combined. For conflicts the entire local version wins, including deletions. GitFS checks out the result and records both parents. It pushes without force. A rejected push triggers another fetch and integration attempt with exponential backoff capped at 32 seconds.

Conflicts produce a warning with both commit IDs. Debug logging also identifies each affected path. A file that wins a conflict excludes any incompatible incoming directory at the same path. Renaming a directory containing a protected submodule is rejected to keep the gitlink and `.gitmodules` paths aligned.

GitFS merges Git data without executing code from the repository. A clean merge can still break dependencies when one commit removes an API and another introduces a caller. Build and test the merged revision in CI. Both parent snapshots remain available under `history/` for recovery.

On shutdown the worker closes remaining handles, commits pending writes and attempts to send outstanding commits. A failure retains the checkout and reports its path. See [recovery](usage.md#shutdown-and-recovery).
