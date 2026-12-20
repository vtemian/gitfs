---
title: GitFS vs a Git script for agent memory
description: A polling script caught our agent mid-sentence. Later, the script recovered from a crash more easily than GitFS did.
date: 2026-12-20
topic: Experiments
weight: 1
change:
  file: next.md
  before: Review the
  after: Review the checkout flow
---

The next task in our Git repository was two words long.

> Review the

That was the whole task. The writer was still working on the rest of the sentence when a script ran `git add`, committed the file and pushed it.

We were testing two ways to keep a coding agent’s notes in Git. One used a normal checkout and a [short shell script](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/periodic.sh) that looked for changes once a second. The other gave the agent a writable GitFS folder. Both eventually published “Review the checkout flow”. What a reader could see in the meantime depended on which one we used.

## A file can be open longer than a timer

Our test agent was a small program. It wrote the first two words into a file, kept the file open for 2.25 seconds, and waited for the test runner to let it finish. During the pause, we read the file directly from the remote Git branch.

| What reached the branch | Git loop | GitFS |
|---|---|---|
| While the writer paused | “Review the” | The previous complete note |
| After the writer finished and synced | “Review the checkout flow” | “Review the checkout flow” |
| New commits | 2 | 1 |

We repeated the test three times per implementation. The [observations](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/results/probes.csv) matched in all three runs.

The loop sees a changed file when its timer fires. GitFS sees the writer open and close the file. It waits for writers to close before committing. An agent reading the **live working file** can still see an unfinished edit. The table describes what reached the **Git branch**.

If you control the writer, you can often solve this more simply. Prepare the complete note in a temporary location outside the directory the script stages, then rename it into place on the same filesystem. The next scan sees the old note or the new one. Closing a file halfway through a thought can still leave you with a bad note.

## The script won a different test

We stopped the agent just after it closed a complete note, leaving synchronization running. Both approaches delivered the update in all ten measured runs.

Then we changed which process stopped. We killed the host sync process **before it committed**, keeping the checkout on disk. Restarting the shell loop picked up the edit and pushed it. GitFS 2.2.0 refused to remount the checkout with unpublished changes. We recovered the note with a manual commit and push. The data survived, but someone had to intervene.

These tests kept the disk intact. If your job discards its storage on exit, confirm the push before tearing it down. If an edit seems to be missing, here’s [where to look after a crash](/blog/agent-memory-after-a-crash/).

## Which would we use?

For one agent that replaces complete notes and can wait for a polling interval, we’d start with the script. It also made recovery easier in our test.

For an editor that keeps files open, or a workflow that needs to know when another checkout has the new note, we’d use GitFS. In the latter case we close the file, run `gitfs sync --wait` on the writer and then sync the reader before asking it to continue.

We measured both approaches from file close until another checkout could read the update.

| Median over ten runs | Git loop | GitFS |
|---|---:|---:|
| [Background sync](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/results/handoff.csv) | 1,018.31 ms | 1,531.68 ms |
| [Explicit sync](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/results/flush.csv) | 40.24 ms | 11.78 ms |

For background sync, we configured GitFS to wait one second after the last edit. The script slept for one second between attempts. A write just before the script woke up could reach the branch almost immediately. For explicit sync, the host requested an immediate update on each side.

These were local Git remotes on Linux with GitFS 2.2.0 and deterministic file operations. The timing excludes GitHub network latency and model inference. The [full experiment](https://github.com/vtemian/gitfs/tree/main/benchmarks/memory) includes the runner, the other failure cases and the raw data.

To try the file layout yourself, [give a coding agent a versioned Markdown note](/docs/agent-memory/).
