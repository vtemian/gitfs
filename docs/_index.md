---
title: What is GitFS?
linktitle: Overview
description: Edit a Git branch through a folder. GitFS commits and pushes your changes and lets you browse every commit as a read-only directory.
---

GitFS mounts a Git branch as a folder. Save a file in `current/` and GitFS commits and pushes the change. Open `history/` to read an earlier version.

For example, an AI agent can keep project notes in one file, `memory.md`. After two commits, the folder looks like this.

```
memory/
├── current/
│   └── memory.md
└── history/
    └── 2026-01-15/
        ├── 12-33-26-b6758e0c38/
        │   └── memory.md
        └── 13-26-10-a6e2fc7db1/
            └── memory.md
```

## Mount

[Install GitFS](usage.md#installation) and choose an empty directory for the mount. The repository can be a local path, an SSH address or an HTTPS URL.

```sh
gitfs REPOSITORY DIRECTORY
```

Try it with [your own GitHub repository](agent-memory.md), a [read-only public repository](mounts.md#linux-mount) or a [local test repository](mounts.md#local-example).

## Save changes to Git

Suppose you switch from npm to pnpm. Open `memory/current/memory.md` in your editor and update the project notes.

```diff
- Use npm for this repo
+ Use pnpm for this repo
```

By default GitFS groups nearby edits into one commit. Once all writers have closed and five seconds have passed since the last change, GitFS commits locally and tries to push. If the remote is offline, GitFS retries while the mount stays open. Run [`gitfs sync --wait memory`](mounts.md#checking-and-requesting-sync) to request a sync and check whether it succeeded.

## Browse snapshots

Each reachable commit in the local checkout has a read-only folder named after its local time and the first ten characters of its Git ID.

```sh
cd memory
ls history/
ls history/2026-01-15/
```

Compare an old note with the one your agent reads today. Substitute a date and commit from your mount.

```sh
old=history/2026-01-15/12-33-26-b6758e0c38
diff -u "$old/memory.md" current/memory.md
```

To bring back an old note, copy it into `current/`. GitFS records the change as a new commit. The earlier versions stay in `history/`.

## Chapters

- [Restore a deleted file](filesystem.md#restore-a-deleted-file) using a commit ID.
- [Check a push](synchronization.md#check-a-push) and try two conflicting edits.
- [Run an example](examples.md) with WordPress, Linux, Git LFS or a notebook.
