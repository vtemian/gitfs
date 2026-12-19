---
title: Filesystem
description: Read a file at a particular commit, compare versions and recover a deleted file.
---

## Working files

`current/` shows the checked-out branch, including edits that GitFS has yet to commit. Save, rename and delete files here. A read-only mount prevents all three operations.

GitFS hides `.git/`. It represents an empty directory with a hidden `.keep` file because Git tracks files. GitFS rejects writes to ignored paths and submodules.

## Snapshots

`history/` holds a read-only tree for each reachable commit in the checkout. The first directory is the date in the mounting machine's time zone. The next is the time and the first ten hexadecimal digits of the commit ID.

Two commits made in the same second have different IDs. Use the ID to find a particular snapshot, even if you mounted the branch in a different time zone. A [shallow clone](usage.md#shallow-clones-and-persistent-checkouts) only has the history it downloaded.

## Restore a deleted file

Finish the [local example](usage.md#local-example) first. In `gitfs-demo/`, mount the notebook again. Record the ID of the commit that added `plan.txt`.

```sh
gitfs "$PWD/origin.git" notes -o allow_root=false
tree notes
saved=$(git -C origin.git rev-parse main | cut -c1-10)
```

Change the meeting place and compare the file with its earlier version. The two wildcards match the date and time. `diff` exits with status 1 when the files differ.

```sh
printf 'Meet at the lake\n' > notes/current/plan.txt
gitfs sync --wait notes
diff -u notes/history/*/*-"$saved"/plan.txt notes/current/plan.txt
```

```diff
-Meet at the bridge
+Meet at the lake
```

Delete the file and let GitFS push the deletion. Then copy the original version back.

```sh
rm notes/current/plan.txt
gitfs sync --wait notes
cp notes/history/*/*-"$saved"/plan.txt notes/current/
gitfs sync --wait notes
git -C origin.git show main:plan.txt
fusermount3 -u notes
```

The remote contains `Meet at the bridge` again. Restoring the file creates a new commit. The change of location and the deletion both remain in the history.

## Permissions and limits

Git records file contents, executable bits and symbolic link targets. It does not preserve ownership, timestamps, hard-link relationships or extended attributes. GitFS accepts file modes `0644` and `0755`. Special device nodes are unsupported.

An absolute symbolic link can lead outside the mount, even in a snapshot. Only mount repositories you trust. To share files with other users on the same machine, review [FUSE permissions](arguments.md#fuse-and-logging) first.
