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

## Use a fallback URL

If SSH becomes unavailable after you mount a repository, GitFS can retry over HTTPS. This option requires GitFS 3.1.0 or later. The macOS 3.0.0 package lacks it. Use two trusted URLs for the **same writable repository**. A separate mirror can share history and still send your changes to the wrong place.

For example, on Linux, replace `owner/project` in both URLs and use an empty mount directory.

```sh
mount -t fuse.gitfs -o allow_root=false,branch=main,fallback_url=https://github.com/owner/project.git \
  git@github.com:owner/project.git /mnt/project
```

The initial clone needs the primary URL. Each sync starts there too. If the connection fails during fetch, GitFS fetches through the fallback and uses it for any push in that sync. If the connection drops during a push, GitFS checks the branch tip through the fallback before sending anything again. An accepted commit needs no second push. A competing update needs another sync first.

- Set up a Git credential helper for HTTPS or an SSH agent for an `ssh://git@host/owner/project.git` fallback. GitFS keeps the primary mount credentials separate. Leave passwords, tokens, query strings and fragments out of the URL.
- Authentication errors, certificate errors and rejected updates do not trigger failover. GitFS also refuses a fallback branch that lacks the last known upstream commit.
- Git LFS can retry uploads and on-demand downloads when its batch service is unreachable. GitFS uploads the objects before pushing the branch. An explicit `lfs.url` can direct both transports to the same LFS service.
- With `log_level=info`, the log identifies the successful transport. [Check the remote branch](#check-a-push) before discarding a checkout after an outage.

## Two writers

The development build merges independent changes even when two writers disagree on another part of the same text file. To try it, finish the [local example](mounts.md#local-example) with the mount still running. Give both writers the same starting file.

```sh
printf 'Owner pending\n\n## Tests\nPending\n' > "$work/mount/current/hello.txt"
git -C "$work/remote.git" show main:hello.txt
```

Repeat the second command until the remote shows `Owner pending`. Update the other clone, then keep descriptor 3 open while the clone changes the same first line and records a test result in a separate section.

```sh
git -C "$work/peer" pull --ff-only origin main
exec 3>"$work/mount/current/hello.txt"
printf 'Owner Alice\n\n## Tests\nPending\n' >&3
printf 'Owner Bob\n\n## Tests\nPassed\n' > "$work/peer/hello.txt"
git -C "$work/peer" commit -am 'Set owner and record test result'
git -C "$work/peer" push origin main
```

Close the writer so GitFS can commit the local edit and merge the two versions.

```sh
exec 3>&-
```

If you use the GitFS CLI, its first successful `sync --wait` after this conflict prints `Conflicts resolved: 1` and the merge ID. It exits successfully because the push succeeded. The count covers conflicting files across merges since the last notice on this mount, including background merges. Subsequent waits stay quiet about those conflicts. The `status` subcommand keeps the last conflicting merge ID until unmount.

Repeat this check until the latest remote commit has two parent IDs.

```sh
git -C "$work/remote.git" log -1 --format=%P main
```

Compare the merged file with each parent.

```sh
git -C "$work/remote.git" show main:hello.txt
git -C "$work/remote.git" show main^1:hello.txt
git -C "$work/remote.git" show main^2:hello.txt
```

The merged note contains `Owner Alice` and `Passed`. Its first parent shows Alice with tests pending. Its second parent shows Bob with tests passed. You can [retrieve either version](filesystem.md#restore-a-deleted-file) through its commit ID. Versions through 3.1.0 keep the whole local file in this conflict, leaving the tests pending.

This requires two divergent commits. On writable mounts, a background checkout can wait up to 25 ms after a fetch when a working file is open for reading or has just closed. This gives an editor a chance to reopen the file for writing before the checkout changes its contents. An explicit `sync --wait` skips that delay.

An application can still read a file, receive a newer version and then overwrite it from the old copy. Git sees that as one ordinary edit. Reopen shared notes before saving and check `history/` if a line disappears. For longer tasks, give each agent its own journal and reserve the shared note for short updates.

On macOS 27 and later, the development build asks FSKit to retire cached file identities **before** replacing working files. If another lookup brings an old identity back into the cache, GitFS reschedules the checkout internally. A new local write also takes priority. This requires an extension built with FSKit cache notifications and a matching CLI. Continuous lookups of the same changing file can delay the update.

GitFS still checks file identity when opening or truncating a file. A genuinely stale handle, for example after a separate rename, can return `ESTALE`. This prevents a read from combining the old length with the new contents. If that happens, reopen the path and check the current contents before editing.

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
