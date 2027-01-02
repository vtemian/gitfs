---
title: How GitFS works
description: See when an edit becomes a commit, how remote changes reach the mount and what happens when two edits conflict.
---

Saving `current/memory.md` changes the file immediately. A commit appears in `history/` once GitFS records the edit locally. The push to GitHub can finish later.

## From save to push

```text
Application
    └── FUSE or FSKit mount
        ├── current/ ─── working tree
        └── history/ ─── commits, trees and blobs

Private checkout                      Remote
    working tree
        │ commit
        ▼
    local branch ────── push ───────► branch
        ▲                                │
        │ fast-forward or merge          │ fetch
        └──────────── origin/main ◄──────┘
```

1. Your editor **writes** to a local checkout through `current/`. When it closes the file, GitFS records which path changed.
2. GitFS waits until every writer on the mount has closed and five seconds have passed since the last change. It groups those edits into **one commit**. If the file tree is unchanged, it skips the commit.
3. GitFS checks the remote for new commits, incorporates them and **pushes the result**. If the network is down, local commits stay in the checkout while GitFS retries.

To [check what reached GitHub](mounts.md#checking-and-requesting-sync), open the branch on GitHub and look for the edit in `memory.md` at the repository root.

## Snapshots

`history/` lists the commits reachable from your local branch. Open a snapshot to see the entire tree at that commit, including files you later deleted.

```
history/
└── 2026-01-15/
    └── 12-33-26-b6758e0c38/
        └── memory.md
```

The date and time use the mounting machine’s time zone. In this example the commit ID starts with `b6758e0c38`. Snapshots are read-only. To restore a file, copy it back into `current/`.

## Synchronization

GitFS checks the remote every 30 seconds while the mount is active and every 30 minutes when idle. You can [change these intervals](arguments.md#synchronization-and-identity).

GitFS can fetch while your editor has a file open for writing. It waits for all writers to close and pending edits to settle before updating the checkout. Until then, `current/` can still show the older version.

If only the remote changed, GitFS advances the local branch to match. If both sides changed, GitFS merges their work. It never force-pushes.

### Conflicting edits

In the development build, when two writers change the same passage in an existing text file, **the mount doing the merge keeps its local edit for that passage**. GitFS also incorporates changes Git can merge independently elsewhere in the file. The merge commit retains both parents. See [the two-writer example](synchronization.md#two-writers) for the notification and recovery steps.

GitFS keeps the local version for unresolved binary, symlink, file type and delete/edit conflicts, and for conflicting additions without a common file. A local deletion still wins. The text fallback also skips Git LFS pointers and paths with a non-text merge driver. Versions through 3.1.0 keep the whole local file for unresolved text conflicts too.

### Unmounting

GitFS attempts a final sync on shutdown. If it fails, GitFS retains the checkout and reports its path. [Recover pending changes](mounts.md#shutdown-and-recovery) before mounting it again.

## Request handling

Linux sends requests through [FUSE 3](../src/fuse.rs). On macOS, the helper bundled with GitFS.app creates a private session directory. The [FSKit extension](../macos/Extension/FileSystem.swift) reads the one-time connection details and sends file operations to the [Rust process](../src/fskit.rs) over loopback. Git credentials and the checkout stay with that process.

On both platforms, the [filesystem](../src/fs.rs) routes paths to the local checkout or the [snapshot reader](../src/history.rs). It hides Git metadata, applies ignore rules and represents each empty directory with a hidden `.keep` file.

The [sync worker](../src/worker.rs) controls commits, checkout and push. A separate worker fetches changes so local commits can continue during a slow download. Fetch and push run one at a time because both update the remote-tracking reference.

The [local control socket](../src/control.rs) lets the mounting user request status or trigger a sync. Reading status uses the last known state and makes no network request.

## Checkout and cache invalidation

On Linux, GitFS tells the kernel which paths changed during checkout, including parent directories and affected history dates. If it cannot expire a name, sync waits out the [metadata timeout](arguments.md#kernel-cache-behavior). A directory scan already in progress keeps its list of names. Start a new scan after sync to see additions and deletions.

## Indexed search

Both platforms use the same [Rust index](../src/search.rs) for [agent search](arguments.md#agent-search) on writable and read-only mounts. GitFS builds it on the first query and caches up to four answers. Writes, checkout and search share a lock.

GitFS tracks writes by file identity so an edit through a hard link updates every indexed name. It tracks creates, deletes and both sides of a rename by path. Git checkouts supply the changed paths from the tree diff. The next query combines repeated edits and updates the search data for the affected files. On macOS, GitFS also checks directory entries after name changes to resolve differences in case or Unicode spelling.

On Linux, writable mounts use a directory ioctl by default. This lets the kernel stop forwarding repeated `security.capability` requests after the first unsupported attribute read. Read-only mounts and writable mounts with [`search_transport=xattr`](arguments.md#agent-search) serve queries through a directory extended attribute.

macOS uses the private control socket and checks the caller’s user ID. The Swift extension holds no copy of the index.
