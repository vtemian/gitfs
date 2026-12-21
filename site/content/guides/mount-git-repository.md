---
title: Mount a Git repository as a filesystem on Linux
linktitle: Mount a Git repository
description: Browse a public GitHub branch as a read-only folder, compare two versions of a file and switch to a private, writable mount.
weight: 40
---

Suppose you want to check the version in an old `Cargo.toml` while keeping the latest one open. GitFS puts the branch in `current/` and each commit in a separate folder under `history/`. Your shell and editor can read both files at the same time.

## Mount a public GitHub repository

[Install GitFS and FUSE 3](/docs/usage/#installation). In a fresh directory, mount the GitFS source tree as your normal user. This public repository needs no GitHub credentials.

```sh
mkdir source
gitfs https://github.com/vtemian/gitfs.git source \
  -o ro,branch=main,allow_root=false
ls source/
head source/current/Cargo.toml
```

Look for `current/` and `history/`. A read-only mount prevents edits even if you open a file in a writable editor. For a system mount using `mount -t fuse.gitfs`, see [Linux mount options](/docs/mounts/#linux-mount).

## Open an older version

Find the commit for [GitFS 2.0.0](https://github.com/vtemian/gitfs/releases/tag/v2.0.0) by its short ID. The wildcards match the local date and time of the snapshot.

```sh
grep '^version =' source/history/*/*-ec55f4e2e5/Cargo.toml
grep '^version =' source/current/Cargo.toml
```

The first command should print `version = "2.0.0"`. The second shows the version on the mounted branch. For large repositories you can use [a shallow checkout](/docs/mounts/#shallow-clones-and-persistent-checkouts) with `depth=1` when you only need the tip. That leaves older commits out of the mount.

Close the editor and leave the mounted directory before unmounting.

```sh
fusermount3 -u source
```

## Make a private branch writable

Choose a repository you can push to over SSH. Replace `OWNER/REPO` and `notes` with your repository and an existing branch. Omitting `ro` enables writes. The empty `source` directory from the previous step can be reused.

```sh
gitfs git@github.com:OWNER/REPO.git source \
  -o branch=notes,allow_root=false
```

Edit a file under `source/current/` and close it. The next command asks GitFS to fetch, integrate and push pending edits immediately.

```sh
gitfs sync --wait source
gitfs status source
```

Check the branch on GitHub before unmounting with `fusermount3 -u source`. If a push fails, [check for unpublished work](/docs/synchronization/#when-the-remote-is-unavailable). For a working example with a single Markdown file, [set up agent memory](/docs/agent-memory/).
