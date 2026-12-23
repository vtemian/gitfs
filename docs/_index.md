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

On **macOS 26 or later (Apple silicon)**, use Homebrew or [download the signed installer (.pkg)](https://github.com/vtemian/gitfs/releases/download/macos-v3.0.0/GitFS-3.0.0-macos-arm64.pkg).

```sh
brew install --cask vtemian/tap/gitfs
```

Follow the [macOS guide](usage.md#macos) to enable the GitFS extension and mount your repository.

On Linux, [install GitFS](usage.md#installation) and replace `REPOSITORY` with a local path, an SSH address or an HTTPS URL. Mount an existing `main` branch in an empty directory you own.

```sh
mkdir memory
mount -t fuse.gitfs -o allow_root=false REPOSITORY memory
ls memory/
```

Try it with [your own GitHub repository](agent-memory.md), a [read-only public repository](mounts.md#linux-mount) or a [local test repository](mounts.md#local-example).

## Save changes to Git

Suppose you switch from npm to pnpm. Open `memory/current/memory.md` in your editor and update the project notes.

```diff
- Use npm for this repo
+ Use pnpm for this repo
```

By default GitFS groups nearby edits into one commit. Once all writers have closed and five seconds have passed since the last change, GitFS commits locally and tries to push. If the remote is offline, GitFS retries while the mount stays open. [Check the remote branch](mounts.md#checking-and-requesting-sync) before relying on the change elsewhere.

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

To bring back an old note, copy it into `current/`. GitFS records the change as a new commit. The earlier versions stay in `history/`. When finished, close open files, return to the parent directory with `cd ..` and run `umount memory`.

## Chapters

- [Restore a deleted file](filesystem.md#restore-a-deleted-file) using a commit ID.
- [Check a push](synchronization.md#check-a-push) and try two conflicting edits.
- [Run an example](examples.md) with WordPress, Linux, Git LFS or a notebook.
