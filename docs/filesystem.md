---
title: Browse and restore Git snapshots
linktitle: Files and snapshots
description: Find an earlier version of a file by commit ID, compare it with your working copy and restore a deleted file without rewriting Git history.
---

## Working files

Edit the checked-out branch under `current/`. A file here may already have changed while the newest snapshot still shows the previous version. Use [sync status](synchronization.md#check-a-push) to check which changes are pending.

GitFS hides the checkout’s `.git/` directory and the `.keep` files it uses to preserve empty directories. Use `ro` if you only want to read the branch.

## Snapshots

Each reachable commit has a read-only tree under `history/DATE/TIME-ID/`. The clock uses the mounting machine’s time zone. The ID is the first ten characters of the Git commit hash. Use that suffix to find the same snapshot in another time zone, or distinguish two commits made in the same second.

A [shallow mount](mounts.md#shallow-clones-and-persistent-checkouts) can only show commits present in its checkout.

## Restore a deleted file

Run the [local example](mounts.md#local-example) in a fresh temporary directory. Leave the mount running. In the second terminal, save the ID of the commit that added `hello.txt`.

```sh
saved=$(git -C "$work/remote.git" rev-parse main | cut -c1-10)
cd "$work/mount"
cat history/*/*-"$saved"/hello.txt
```

You should see `hello`. Delete the example file from the working tree, sync the deletion, then restore the file from that snapshot.

```sh
rm current/hello.txt
gitfs sync --wait .
cp history/*/*-"$saved"/hello.txt current/
gitfs sync --wait .
git -C "$work/remote.git" log -3 --oneline -- hello.txt
cd "$work"
```

The log shows the original addition, the deletion and the restoration, newest first. Other files stay at their current versions.

## Permissions and limits

Git stores contents, executable bits and symlink targets. Ownership, timestamps and hard-link relationships can change across checkouts. Absolute symlinks can lead outside the mount. Review [mount permissions](mounts.md#permissions-and-limits) before sharing a folder.
