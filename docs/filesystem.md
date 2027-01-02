---
title: Browse and restore Git snapshots
linktitle: Files and snapshots
description: Find an earlier version of a file by commit ID and restore a deleted file without rewriting Git history.
---

## Working files

Edit the checked-out branch under `current/`. A file here may already have changed while the newest snapshot still shows the previous version. [Check the remote branch](synchronization.md#check-a-push) to see which edits have arrived.

GitFS hides the checkout’s `.git/` directory and the `.keep` files it uses to preserve empty directories. Use `ro` if you only want to read the branch.

## Several branches side by side

By default a mount shows one branch. To work on several branches at once, build from `main` and list the branch names in `branches`, separated by colons. Each branch gets its own directory at the top of the mount. The default layout puts `current/` and `history/` inside each directory.

```sh
mount -t fuse.gitfs -o allow_root=false,branches=main:feature/login \
  REPOSITORY mount
ls mount
```

You should see `feature%2Flogin` and `main`. A slash in a branch name appears as `%2F`, and a literal percent sign as `%25`, so a branch name is always a single directory and never looks like a path inside another branch.

- Editing `mount/main/current/app.py` leaves `mount/feature%2Flogin/current/app.py` untouched. GitFS commits and pushes each edit only to the branch whose directory contains it.
- Each branch fetches, merges and retries on its own schedule. A failed push on one branch does not hold back the others. [Check each remote branch](synchronization.md#check-a-push) separately.
- The branches share one Git object store and one Git LFS store. The first branch uses the checkout itself and each later branch is a linked worktree of it, so only the working files exist once per branch.
- You cannot rename or remove the branch directories or create files at the top of the mount. To move a file across branches, copy it. Renames and hard links across branches fail.
- `current_path`, `history_path` and `search_index` apply inside every branch directory. With `current_path=/`, working files appear directly under the branch name. On writable mounts, you can create files there alongside `history/`.
- A sync request covers every selected branch. A waiting client reports conflicts by branch. If the client times out after 120 seconds, the workers continue syncing. Check the status of each branch before retrying.

The branches must already exist on the remote. Choose up to 16 names and omit `branch`. The mount needs a full clone, so omit `depth` or set `depth=0`. Keep the same first branch when reusing a [persistent checkout](mounts.md#shallow-clones-and-persistent-checkouts). GitFS checks for unpublished work even on branches you omit.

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
