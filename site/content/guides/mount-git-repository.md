---
title: Mount a Git repository as a filesystem on Linux
linktitle: Mount a Git repository
description: Browse a public GitHub branch as a read-only folder, compare two versions of a file and switch to a private, writable mount.
weight: 40
---

Suppose you want to check the version in an old `Cargo.toml` while keeping the latest one open. GitFS puts the branch in `current/` and each commit in a separate folder under `history/`. Your shell and editor can read both files at the same time.

## Mount a public GitHub repository

[Install GitFS and FUSE 3](/docs/usage/#installation). In a fresh directory, mount the GitFS source tree read-only. This public repository needs no GitHub credentials. The `allow_other` option lets other local users read the files too.

```sh
mkdir source
sudo mount -t fuse.gitfs -o ro,allow_other,branch=main \
  https://github.com/vtemian/gitfs.git source
ls source/
head source/current/Cargo.toml
```

Look for `current/` and `history/`. A read-only mount prevents edits even if you open a file in a writable editor. See [Linux mount options](/docs/mounts/#linux-mount) for more about permissions.

## Open an older version

Find the commit for [GitFS 2.0.0](https://github.com/vtemian/gitfs/releases/tag/v2.0.0) by its short ID. The wildcards match the local date and time of the snapshot.

```sh
grep '^version =' source/history/*/*-ec55f4e2e5/Cargo.toml
grep '^version =' source/current/Cargo.toml
```

The first command should print `version = "2.0.0"`. The second shows the version on the mounted branch. For large repositories you can use [a shallow checkout](/docs/mounts/#shallow-clones-and-persistent-checkouts) with `depth=1` when you only need the tip. That leaves older commits out of the mount.

Close the editor and leave the mounted directory before unmounting.

```sh
sudo umount source
```

## Make a private branch writable

Choose a trusted repository you can push to over SSH. Replace `OWNER/REPO` and `notes` with your repository and an existing branch. Reuse the empty `source` directory. This time run `mount` as your own user to use your SSH credentials. Omitting `ro` enables writes and `allow_root=false` restricts the mount to your account.

```sh
mount -t fuse.gitfs -o branch=notes,allow_root=false \
  git@github.com:OWNER/REPO.git source
ls source/current/
```

Edit a file under `source/current/` and close it. By default, GitFS waits for all writers to close and five seconds without edits before committing. The push can take longer. Refresh the file on the selected branch on GitHub until you see your change. If the old version persists, [check for unpublished work](/docs/synchronization/#when-the-remote-is-unavailable).

Once you’ve confirmed the change, close open files and unmount from the parent directory.

```sh
umount source
```

For a working example with a single Markdown file, [set up agent memory](/docs/agent-memory/).
