---
title: How GitFS works
description: How GitFS serves two views of a branch, collects edits and merges incoming changes.
---

A mount has one private Git checkout. `current/` reads and writes its working files. `history/` reads Git objects directly, so opening an old file leaves the working tree alone.

```text
Application
    │
    └── FUSE mount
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

## Request handling

When an editor opens `current/plan.txt`, the kernel sends a request through FUSE. [The FUSE adapter](../src/fuse.rs) passes the path to the [filesystem](../src/fs.rs). GitFS checks the parent directories, permissions and ignore rules before writing. It records the affected paths while the editor works.

A save can involve several writes, a rename and a deletion. GitFS waits until every writable handle is closed and the quiet period has passed. It commits the resulting tree once. If the tree matches the last commit, there is nothing to push.

## Snapshots

[The history walker](../src/history.rs) starts at `HEAD`. It groups reachable commits by local date and names each snapshot with the time and a short commit ID. When the branch advances, GitFS walks the new history without revisiting the previous ancestry.

Opening `plan.txt` in a snapshot resolves the path in that commit's tree. GitFS keeps a bounded cache of these lookups. For a Git LFS pointer, it checks the size and SHA-256 of the payload before returning the bytes.

## Synchronization

The [sync worker](../src/worker.rs) schedules a fetch on a separate Git handle. While a fetch is running, editors can write files and GitFS can make local commits. Fetch and push take turns because both update the remote-tracking branch.

Before changing the working tree, the worker checks again for writers and pending edits. This is why `gitfs status` can report an incoming commit before its files appear.

- If only the remote advanced, GitFS moves the local branch to that commit.
- If only the local branch advanced, GitFS pushes it.
- If both advanced, GitFS [merges the trees](../src/repository.rs) and records both parents. On a conflict, the local version wins. See [two writers](synchronization.md#two-writers).

If the remote rejects the push, GitFS fetches again before retrying. On unmount it makes one last attempt. A failed final sync leaves the checkout on disk for [recovery](synchronization.md#after-a-failed-unmount).

## Checkout and cache invalidation

On Linux, GitFS tells the kernel which paths changed during checkout. This includes parent directories, file data and affected history dates. With FUSE entry expiry (protocol 7.38 or newer), the next lookup also rechecks changed names. Negative lookups are never cached.

An open directory scan keeps its original list of names. Start a new scan to see added or removed files. On supported read-only mounts the kernel can skip repeated open requests, so a missing LFS object may produce an error on the first read.

If a name cannot be expired, the worker waits out the metadata timeout before reporting success. If file pages cannot be invalidated, GitFS disables page reuse or stops the mount when the kernel is skipping open requests. See [kernel cache behavior](arguments.md#kernel-cache-behavior) for defaults.
