---
title: What happens to agent memory after a crash?
description: We stopped the agent, stopped the host sync process and disconnected the remote. Here’s where we found the last edit in each case.
date: 2026-12-20
topic: Recovery
weight: 3
---

A new session opens `next.md` and finds yesterday’s task. The previous session said it saved a new one. Before asking the agent to reconstruct the missing work, check three places. The writer may still have the file, its Git checkout may have a local commit, or the branch may already have the update while the reader is behind.

## Which process stopped?

We used a small program to replace a task file, close it and wait. A separate process on the host was responsible for publishing the change. Another checkout tried to read it. We ran the experiment with GitFS 2.2.0 and with a [Git polling script](/blog/gitfs-vs-git-script-for-agent-memory/).

| What stopped | Where the update ended up |
|---|---|
| Agent, after closing the note | The host published it. A fresh reader saw the new task in all ten measured runs with each setup. |
| Host sync process, before committing | Both checkouts kept the file on disk. Restarting the script published it. GitFS refused to remount the dirty checkout. We had to recover it manually. |
| Access to the remote, during the save | Both made a local commit and retried the push when the remote came back. |

The [handoff runs](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/results/handoff.csv) and [three repetitions of each failure test](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/results/probes.csv) used local bare Git repositories on Linux. We kept the disks intact. A power cut or a container that discards its working directory could produce a different outcome.

## The mount is still running

Stop editing and close the note. On the machine that wrote it, inspect the mount, then request a sync. Here the mount point is `memory`.

```sh
gitfs status memory
gitfs sync --wait memory
```

Check for open writers, pending paths and errors reaching the remote. If the sync fails, keep the checkout. If it succeeds, check the file on the branch. A reader on a different mount can now run its own sync and reopen the note.

## The mount is gone

Find the checkout path in the host log. **Copy the entire retained checkout, including its hidden Git directory, before trying to reuse it.** A temporary directory can disappear during cleanup.

Inspect the copy with these read-only commands.

```sh
checkout=/path/to/the/copy
git -C "$checkout" status --short
git -C "$checkout" diff HEAD
git -C "$checkout" log --oneline --branches --not --remotes
```

Look for `??` in the first command. A new, untracked note won't appear in the diff. The second command shows changes to tracked files since the last commit. The third lists commits absent from the **last known** remote branches. Check the actual remote before publishing anything.

If the branch moved, compare both notes in a separate clean checkout. Bring over the lines you still want, review the result and publish it as a new commit. Keep the backup until a fresh reader can quote the recovered decision.

## The branch has a different answer

We also let another writer change the same line during an outage. GitFS kept the local file in the merge. We found the other version in the merge’s second parent. The script’s push was rejected, leaving one version on the remote and one on the writer.

See [how to compare both parents](/docs/synchronization/#two-writers) and the [shutdown and recovery checklist](/docs/mounts/#shutdown-and-recovery). For a disposable job, budget time to confirm the push before discarding the disk.
