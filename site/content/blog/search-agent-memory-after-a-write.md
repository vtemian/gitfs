---
title: How fast can an agent search 1,000 Markdown notes after a write?
description: The first local search took 86 microseconds with a warm index. Starting a new CLI took nearly 3 milliseconds. Here’s what each timer includes.
date: 2026-12-20
topic: Performance
weight: 2
---

We changed a note from “close after retry” to “escalate to payments” and immediately searched for the new phrase. The first direct query took a median **86.41 µs**. That includes refreshing the changed note. The other 999 files were already indexed.

This was a Linux development build of GitFS (`ba1d0d7`) on ext4. The [2.5.0 release](https://github.com/vtemian/gitfs/blob/v2.5.0/docs/arguments.md#agent-search) supports indexing on read-only Linux mounts. The writable index in this test lets an agent edit and search the **same mount**.

## When can another session see the edit?

1. **Local search.** GitFS tracks edits as writes arrive. A query refreshes the changed entries, even if a writer still has the file open. We started the search timer immediately after close.
2. **Local commit.** After writers close and the sync delay passes, the host can commit the change. It can do this while offline.
3. **Remote branch.** A successful push puts the commit on the remote. A separate reader must still fetch it. For an explicit handoff, run `gitfs sync --wait` on the writer and then on the reader.

Only the first step is in the search timings. We [measured the full handoff separately](/blog/gitfs-vs-git-script-for-agent-memory/#which-would-we-use).

## What the agent pays per query

The first query on a new mount took **14.81 ms** across four cold starts. That built the index. We then rewrote one 1 KiB note at a time and compared three ways of asking the same question.

| First query after a save | Median | 95th percentile |
|---|---:|---:|
| Open directory handle | 86.41 µs | 129.58 µs |
| Running CLI via stdin | 143.27 µs | 177.51 µs |
| New CLI process | 2.93 ms | 3.45 ms |

Repeating the direct query without another edit took 27.48 µs. A shell script that asks one question can just run `gitfs search`. For a tool that asks a lot of questions, keep the process open and send one phrase per line.

```sh
printf 'escalate to payments\nclose after retry\n' |
  gitfs search --stdin notes/current/memory/archive
```

This assumes [search is enabled for that directory](/docs/arguments/#agent-search). Each answer is one JSON array of matching filenames. The timings stop when the answer comes back. Reading the matching files takes additional time.

## Ten saves can mean one changed file

The index records which paths need attention. Rewrite the same note ten times between searches and GitFS only needs the final version. Change ten different notes and it needs all ten.

| Edits before the next direct query | Median |
|---|---:|
| Rewrite one note ten times | 94.61 µs |
| Replace one note via rename | 102.04 µs |
| Rewrite ten different notes | 351.01 µs |
| Rewrite 100 different notes | 2.90 ms |

The write itself has a separate cost. Across 240 paired single saves, enabling the index added a median **27.71 µs** to an operation that took about 8.31 ms without it. That includes opening, truncating, writing and closing the file. Disk timing varied considerably. We also [traced which requests Linux sent on each save](/blog/fuse-security-capability/).

## Inspect the measurements

We used 1,000 synthetic Markdown files of 1 KiB each on Bastion, an Ubuntu machine running Linux 6.8. Each of four pairs of mounts ran one warmup and 20 measured rounds of seven workloads. The query alternated between ten and eleven matches. A stale answer would fail the check. The runner also checked a unique revision string in the touched files.

In the [raw ext4 data (CSV)](/data/writable-ioctl/ioctl-ext4.csv), exclude round zero for warm timings. Filter for `rewrite` and take the median of `first_ns`, then divide by 1,000 to get microseconds. The local Git remotes received the final commits after the timed work.
