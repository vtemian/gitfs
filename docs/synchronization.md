---
title: Check GitFS sync and resolve conflicting edits
linktitle: Synchronization
description: Check whether a push finished, reproduce a conflict between two writers, and find pending changes after an interrupted sync.
---

## When does GitFS push?

An edit appears in `current/` before it reaches the remote. By default GitFS commits after five seconds without edits and once every writer has closed. One editor holding a file open can delay the entire batch. [Polling and batching](arguments.md#synchronization-and-identity) have separate timers.

## Check a push

Close all files open for writing. Open the mounted branch on your Git host and check the commit and the changed lines. For example, an edit to `memory/current/memory.md` should appear in `memory.md` at the root of that branch.

For the [local example](mounts.md#local-example), read the remote directly.

```sh
git -C "$work/remote.git" show main:hello.txt
```

If you see the old text or a missing file, check again after GitFS has had a chance to push. Neither a snapshot in `history/` nor the end of the quiet period confirms delivery. Another mount still needs to fetch and apply the change before its readers see it.

## Two writers

To reproduce a conflict, finish the [local example](mounts.md#local-example) with the mount still running. Keep a file open for writing on descriptor 3 while the other clone changes the same line.

```sh
git -C "$work/peer" pull --ff-only origin main
exec 3>"$work/mount/current/hello.txt"
printf 'Local edit\n' >&3
printf 'Remote edit\n' > "$work/peer/hello.txt"
git -C "$work/peer" commit -am 'Change the greeting'
git -C "$work/peer" push origin main
```

Close the writer so GitFS can commit the local edit and merge the two versions.

```sh
exec 3>&-
```

Repeat the following check until the latest remote commit has two parent IDs.

```sh
git -C "$work/remote.git" log -1 --format=%P main
```

Compare the merged file with each parent.

```sh
git -C "$work/remote.git" show main:hello.txt
git -C "$work/remote.git" show main^1:hello.txt
git -C "$work/remote.git" show main^2:hello.txt
```

The merge and its first parent contain `Local edit`. The second parent still contains `Remote edit`. When Git cannot merge cleanly, **the entire local file wins**, including a local deletion. You can [retrieve the other version](filesystem.md#restore-a-deleted-file) through its commit ID.

## When the remote is unavailable

Keep the mount running. GitFS can commit locally and retry the push after reconnection. Check the remote branch before retiring the machine or asking another checkout to fetch the result.

To try this on the disposable [local mount](mounts.md#local-example), temporarily rename its bare remote and add a new file.

```sh
mv "$work/remote.git" "$work/offline.git"
printf 'Bring a map\n' > "$work/mount/current/packing.txt"
```

Repeat this search until a snapshot contains the new file. The [log](arguments.md#fuse-and-logging) should report a failed connection and a scheduled retry.

```sh
find "$work/mount/history" -name packing.txt -print
```

Restore the remote.

```sh
mv "$work/offline.git" "$work/remote.git"
```

Check the branch again until the remote prints `Bring a map`.

```sh
git -C "$work/remote.git" show main:packing.txt
```

## After a failed unmount

Copy the retained checkout from the location in the error message before trying to reuse it. Follow the [recovery steps](mounts.md#shutdown-and-recovery) to inspect unpublished files and commits.
