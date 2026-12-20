---
title: Check GitFS sync and resolve conflicting edits
linktitle: Synchronization
description: Check whether a push finished, reproduce a conflict between two writers, and find pending changes after an interrupted sync.
---

## When does GitFS push?

An edit appears in `current/` before it reaches the remote. By default GitFS commits after five seconds without edits and once every writer has closed. One editor holding a file open can delay the entire batch. [Polling and batching](arguments.md#synchronization-and-identity) have separate timers.

## Check a push

Run these commands as the mounting user. Replace `memory` with your mount point.

- `gitfs status memory` shows local state and the last fetched remote state. Check **Open writers**, **Pending paths** and **Origin**.
- `gitfs sync memory` queues a sync and returns.
- `gitfs sync --wait memory` waits for a fetch, integration and any required push. Close writers first. After a 120-second timeout the client exits with an error while the worker keeps running.

## Two writers

To reproduce a conflict, finish the [local example](mounts.md#local-example) with the mount still running. In the second terminal, use Bash to keep a write open while the other clone changes the same line.

```sh
git -C "$work/peer" pull --ff-only origin main
exec 3>"$work/mount/current/hello.txt"
printf 'Local edit\n' >&3
printf 'Remote edit\n' > "$work/peer/hello.txt"
git -C "$work/peer" commit -am 'Change the greeting'
git -C "$work/peer" push origin main
gitfs status "$work/mount"
```

Look for one open writer. Close it and inspect the merge.

```sh
exec 3>&-
gitfs sync --wait "$work/mount"
git -C "$work/remote.git" show main:hello.txt
git -C "$work/remote.git" show main^2:hello.txt
```

The merged file contains `Local edit`. Its second parent still contains `Remote edit`. When Git cannot merge cleanly, **the entire local file wins**, including a local deletion. You can [retrieve the other version](filesystem.md#restore-a-deleted-file) through its commit ID.

## When the remote is unavailable

Keep the mount running. GitFS can commit locally and retry the push after reconnection. Run a fresh `sync --wait` before retiring the machine or asking another checkout to fetch the result.

## After a failed unmount

Copy the retained checkout from the location in the error message before trying to reuse it. Follow the [recovery steps](mounts.md#shutdown-and-recovery) to inspect unpublished files and commits.
