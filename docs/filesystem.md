---
title: Browse and restore Git snapshots
linktitle: Files and snapshots
description: Find an earlier version of a file by commit ID and restore a deleted file without rewriting Git history.
---

## Working files

Edit the checked-out branch under `current/`. A file here may already have changed while the newest snapshot still shows the previous version. [Check the remote branch](synchronization.md#check-a-push) to see which edits have arrived.

GitFS hides the checkout’s `.git/` directory and the `.keep` files it uses to preserve empty directories. Use `ro` if you only want to read the branch.

## Snapshots

Each reachable commit has a read-only tree under `history/DATE/TIME-ID/`. The clock uses the mounting machine’s time zone. The ID is the first ten characters of the Git commit hash. Use that suffix to find the same snapshot in another time zone, or distinguish two commits made in the same second.

A [shallow mount](mounts.md#shallow-clones-and-persistent-checkouts) can only show commits present in its checkout.

If you already know the commit ID, use its first ten characters in a pattern like `history/*/*-b6758e0c38/hello.txt`.

## Restore a deleted file

Run the [local example](mounts.md#local-example) in a fresh temporary directory. Once the remote contains `hello.txt`, leave the mount running and find the one snapshot that contains the file.

```sh
cd "$work/mount"
saved=$(find history -name hello.txt -print)
cat "$saved"
```

You should see `hello`. Delete the example file from the working tree.

```sh
rm current/hello.txt
```

Check the remote log. Repeat this check until the newest entry marks `hello.txt` as deleted (`D`). Restoring too soon can put both edits in the same batch and leave no change to commit.

```sh
git -C "$work/remote.git" log -1 --name-status -- hello.txt
```

Copy the file back and give yourself write permission. A new copy can inherit the snapshot’s read-only mode.

```sh
cp "$saved" current/
chmod u+w current/hello.txt
cat current/hello.txt
cd "$work"
```

Check the remote log again as the restoration goes through.

```sh
git -C "$work/remote.git" log -3 --oneline --name-status -- hello.txt
```

Look for the restoration (`A`), deletion (`D`) and original addition (`A`), newest first. Other files stay at their current versions. Run `umount "$work/mount"` to finish.

## Permissions and limits

Git stores contents, executable bits and symlink targets. Ownership, timestamps and hard-link relationships can change across checkouts. Absolute symlinks can lead outside the mount. Review [mount permissions](mounts.md#permissions-and-limits) before sharing a folder.
