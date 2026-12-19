---
title: GitFS manual
description: Mount a Git branch, save files and recover older versions from the same directory.
---

GitFS is a FUSE filesystem for Git repositories. It lets you work on a branch with a file manager, an editor or a shell.

## Mount

Choose a repository, an existing branch and an empty directory. GitFS mounts `main` by default. Edit files in `current/` and GitFS groups your changes into commits and pushes them to the remote.

[Install GitFS and make your first commit](usage.md#installation)

## Browse snapshots

Here is the mount after saving one file in the [local example](usage.md#local-example). The first commit was empty. The next one added `plan.txt`.

```text
notes
├── current
│   └── plan.txt
└── history
    └── 2026-12-19
        ├── 19-15-27-9a40048197
        └── 19-15-28-8f3ba3dc00
            └── plan.txt
```

Open the copy under `history/` to read it as it was at that commit. You can compare the two files or copy the old one back without switching branches.

[Compare two versions and restore a deleted file](filesystem.md#restore-a-deleted-file)

## Chapters

- [Getting started](usage.md) — install GitFS, mount a branch and check the remote.
- [Filesystem](filesystem.md) — read snapshots, restore files and understand permissions.
- [Synchronization](synchronization.md) — check a push, handle conflicts and recover after an outage.
- [Mount options](arguments.md) — look up an option and its default.
- [How it works](how-it-works.md) — follow a write from FUSE to Git.
- [Examples](examples.md) — compare WordPress templates, trace Linux drivers, store binary files and search notes.
