# Which store keeps a long-running agent's memory safe: plain files, Git or GitFS?

**[Follow-up with eight agents editing the same note](conflicts.md)** · The development build kept all 40 final statuses per mode on Linux. On macOS three of ten runs stopped on stale handles. The follow-up also measures what happens when agents reopen the note.

## Original study with GitFS 3.0.0

**No store won everywhere.** Plain Markdown failed every recovery check. Git with a commit on every save passed every recovery check and lost nothing, at the highest CPU cost and with no retry of its own after an outage. GitFS published a save in about half the time of that Git workflow and used 15% to 23% of its CPU. It also dropped other agents' edits when two of them conflicted in one file, never told a writer about a conflict, and needed four manual steps after its process was killed.

[5,995 Linux rows](results/linux-spark/results.csv) · [1,399 macOS FSKit rows](results/macos-fskit/results.csv) · [Tasks and scoring](scenarios.py) · [Git workflow](gitflow.py) · [Protocol and reproduction](protocol.md) · [Earlier runs](results/superseded/README.md)

The suite gives five stores the same file operations and validates every recovered state byte for byte. No model takes part. The [ten-session study](https://github.com/vtemian/gitfs/pull/26) covers what Claude Code and Codex do with one guided repair. This suite covers what the storage does over a long history, with several writers and when something breaks.

| Store | On each save |
|---|---|
| `markdown` | The file changes. Nothing else |
| `git-save` | A [checkpoint](gitflow.py) commits and pushes before the save returns |
| `git-batch` | A watcher commits and pushes after one quiet second |
| `gitfs` | A GitFS 3.0.0 mount commits and pushes after one quiet second |
| `gitfs-sync` | The same mount, and the save runs `gitfs sync --wait` before it returns |

## What passed

Linux, five repetitions per cell. A cell counts repetitions in which the validated outcome held.

| Outcome | markdown | git-save | git-batch | gitfs | gitfs-sync |
|---|---:|---:|---:|---:|---:|
| Two agents edit different sections, both edits kept | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| A line reverted by a stale rewrite is restored | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| Decision, section and deleted file restored exactly after 40 saves | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| The same after 400 saves | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| A past value answered from history | 0/10 | 10/10 | 10/10 | 10/10 | 10/10 |
| A value overwritten 0.3 s after it was saved is recoverable | 0/5 | 5/5 | 0/5 | 0/5 | 5/5 |
| A torn note is replaced by the last complete one | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| State recovered after losing the machine | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| The newest save survives a sudden loss | 0/5 | 5/5 | 0/5 | 0/5 | 5/5 |
| A pending save is published by a clean stop | n/a | 5/5 | 5/5 | 5/5 | 5/5 |
| Saves made during an outage are published without help | n/a | 0/5 | 5/5 | 5/5 | 5/5 |
| A conflict in one file keeps the other writer's separate edits | n/a | 5/5 | 5/5 | 0/5 | 0/5 |
| The sync call reports the conflict | 0/5 | 5/5 | 5/5 | 0/5 | 0/5 |
| Eight agents, every private journal complete | 5/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| Eight agents, every agent's last status still in the shared note | 5/5 | 5/5 | 5/5 | 0/5 | 0/5 |
| Eight agents, replicas converge without an explicit sync | 5/5 | 0/5 | 5/5 | 5/5 | 5/5 |

All 160 remote `git fsck --strict` checks passed, and every restored state also matched on a fresh clone.

**Where plain files held up.** Agents that share one directory on one machine and replace a single line at a time lost nothing in 240 concurrent saves per run. Plain files lost an edit only when an agent rewrote the whole note from an older read, and then nothing could bring it back.

**Where batching loses.** Both batching stores keep one revision per quiet period. Twelve saves 250 ms apart left 1 of 12 versions recoverable, against 12 of 12 for the synchronous stores. A machine lost right after three quick saves took those 3 of 8 saves with it.

**Where GitFS 3.0.0 lost edits.** When Git could not merge a file, that version kept the entire local file. With eight agents, a conflict on one shared line reverted the status lines of a median of 5 of 8 agents (range 1 to 7) under `gitfs` and 4 of 8 (1 to 5) under `gitfs-sync`. The kept history of one run shows a merge taking one parent's whole note and returning another agent's status to its old value. The reverted values stay reachable in history, and nothing tells any agent to look. The Git checkpoint resolves only the conflicting lines and returns the file name to its caller. It kept all eight statuses in 5 of 5 runs and reported a median of 16 conflicted files per run. The watcher resolves conflicts the same way and has nobody to report to.

## How long a save takes

Linux, 75 spaced saves per store. Median and range in milliseconds, lower is better.

| Clock stops when | markdown | git-save | git-batch | gitfs | gitfs-sync |
|---|---:|---:|---:|---:|---:|
| The save returns to the agent | 0.19 (0.04–0.67) | 16.6 (13.7–20.1) | 0.2 (0.09–0.29) | 8.05 (4.56–13.9) | 8.54 (5.74–11.8) |
| The local branch holds it | | 3.62 (2.37–5.28) | 1,067 (1,014–1,075) | 1,010 (1,007–1,015) | 6.38 (4.6–9.76) |
| The remote branch holds it | | 14.9 (11.8–18.2) | 1,080 (1,025–1,095) | 1,011 (1,008–1,016) | 8.07 (5.49–11.4) |

**GitFS with an explicit sync reached the remote in 8.07 ms, against 14.9 ms for three Git commands.** **A plain write returned in about 0.2 ms with or without the Git watcher behind it, against 8.05 ms through the mount.** The batching rows mostly measure the one-second quiet period, which is configurable in both stores and defaults to five seconds in GitFS.

With eight agents working for about 32 seconds, the middle save reached the remote in 48.7 ms under `git-save`, 24.8 ms under `gitfs-sync`, 1,025 ms under `gitfs` and 1,111 ms under `git-batch`. The slowest took 108 ms, 1,664 ms, 6,172 ms and 5,063 ms. A batching store waits for a quiet second, so an agent that keeps saving keeps postponing its own commit.

## What recovery costs an agent

Each recovery is a fixed list of shell commands through the interface the store offers. Context is the bytes of commands and edits sent plus the bytes of output returned. Tokens were not measured. Divide by four for a rough estimate.

| Task | Measure | markdown | git-save | git-batch | gitfs | gitfs-sync |
|---|---|---:|---:|---:|---:|---:|
| Restore a decision, a section and a file, 40 saves | Calls | 3 | 8 | 8 | 8 | 8 |
| | Context bytes | 2,744 | 3,367 | 3,367 | 3,553 | 3,553 |
| | Time, ms | 4.53 | 68.3 | 12.2 | 45.7 | 60.4 |
| The same, 400 saves | Context bytes | 2,739 | 3,362 | 3,362 | 3,548 | 3,548 |
| | Time, ms | 4.69 | 74.6 | 17.4 | 110 | 112 |
| Answer a question about a past value, 400 saves | Context bytes | 26 | 143 | 143 | 198 | 198 |
| | Time, ms | 1.05 | 7.71 | 7.65 | 79.4 | 63.2 |
| Replace a torn note | Context bytes | 57 | 259 | 259 | 420 | 420 |
| Review the last three changes after a machine loss | Calls | | 2 | 2 | 5 | 5 |
| | Context bytes | | 5,101 | 5,101 | 3,742 | 3,742 |
| Standing instructions | Bytes | 208 | 442 | 442 | 373 | 373 |

The plain-file columns show the cost of looking and finding nothing. Every one of those recoveries failed.

**Git and GitFS cost an agent about the same context.** The selective repair took 5.5% more bytes on GitFS because snapshot paths are longer than commit IDs. Reviewing recent changes took 27% fewer, since `diff` between two snapshots prints less than `git log -p`. Neither grew with history depth, because both playbooks ask for one matching revision.

**Time did grow on GitFS.** `grep` over `history/` opens the file in every snapshot. With 400 saves the past-value question took 63 to 79 ms on GitFS and 7.71 ms with `git log -S`. Under `git-save` every edit in a repair also pays for a commit and push, which is why its repairs took longer than `git-batch`.

## Failures and upkeep

| | markdown | git-save | git-batch | gitfs | gitfs-sync |
|---|---:|---:|---:|---:|---:|
| Sync process killed with an unpublished save: manual steps | 0 | 0 | 1 | 4 | 4 |
| Time to restore service, ms | 0 | 16.9 | 2,066 | 64.3 | 67.2 |
| Stopped while the remote was away: manual steps | 0 | 0 | 0 | 2 | 2 |
| Remote returns after five offline saves: published after, ms | n/a | never | 699 | 1,943 | 30,805 |
| Clean stop with a pending save, ms | 0 | 0 | 31.4 | 7.1 | 6.69 |
| Start again on the same checkout, ms | 0.05 | 0.05 | 28.0 | 43.0 | 41.3 |
| New session from the remote alone, ready in ms | lost | 17.1 | 25.1 | 53.7 | 52.1 |
| Sync CPU for 192 saves by eight agents, ms | 0 | 10,217 | 9,650 | 1,570 | 2,370 |
| Idle CPU per minute, ms | 0 | 0 | 520 | 0 | 0 |
| Resident processes per agent | 0 | 0 | 1 | 1 | 1 |
| Workflow code to own, lines | 0 | 152 | 152 | 0 | 0 |
| Local bytes after 400 saves | 5,189 | 334,041 | 330,429 | 302,796 | 307,205 |

- **A killed GitFS process leaves a dead mount and a checkout it refuses to reuse.** The operator unmounts, commits the pending file in the retained checkout, pushes and mounts again. No save was lost in 10 of 10 kills. The Git checkpoint removed the stale index lock by itself, and the watcher only needed a restart.
- **`git-save` never retried.** It has no process to retry with, so offline commits waited for the next save. For the same reason its replicas never converged unaided. Every run needed one explicit round.
- **Failed explicit syncs lengthen the GitFS retry delay.** GitFS backs off up to 32 s after repeated failures. Five failed `gitfs sync --wait` calls left the mount waiting 30.8 s after the remote returned, against 1.9 s when the saves had not asked for a sync.
- **A torn note and a leftover temporary file were published by all four versioned stores.** History made the torn note repairable. None of the stores knows that a note is incomplete.
- **GitFS used the least CPU.** The Git stores start a process for each Git command. Idle figures have 10 ms resolution, and both resident stores polled the remote every two seconds. By default GitFS slows to one poll every 30 minutes on an idle mount.

## macOS and FSKit

The two GitFS stores ran three repetitions on FSKit with the released 3.0.0 app. The cases that kill the GitFS process were left out. Single-agent checks matched Linux except for the `cp` restore below. With four agents `gitfs` reverted a status line in 3 of 3 runs, as it did on Linux.

**The Mac was overloaded by unrelated work for the whole run**, with a load average of 82 at the start and 140 at the end on 10 cores. The pass counts stand. The timings show what GitFS did on a saturated machine and say little about FSKit on an idle one.

| | gitfs | gitfs-sync |
|---|---:|---:|
| Deleted file restored with `cp` from `history/` | 0/6 | 0/6 |
| Decision and section restored, later saves kept | 6/6 | 6/6 |
| Pending save published by unmount | 3/3 | 3/3 |
| Offline saves published without help | 3/3 | 3/3 |
| Save returns, ms | 6.7 | 54.3 |
| Remote holds it, ms | 1,028 | 51.8 |
| Past-value question over 400 snapshots, ms | 1,223 | 656 |
| Unmount with a pending save, ms | 152 | 101 |
| Mount again, ms | 266 | 270 |

- **Restoring a deleted file with `cp` fails on FSKit.** `cp` creates the copy with the snapshot's read-only mode. On FSKit the create succeeds and the first write gets `Permission denied`, which leaves an empty read-only file that GitFS then commits. The same call works on APFS and on Linux FUSE. `cat SNAPSHOT > current/FILE` works, and so does `cp` over an existing file.
- **A mount can stop under concurrent agents.** With four agents on four mounts, 8 of 30 four-agent cases ended with `Socket is not connected`. Those 30 are the six in the current run, six in each of three earlier runs and six in a diagnostic run that kept its logs and is not stored here. Four of the eight happened while the disk was nearly full, and all of them on the overloaded machine. The GitFS log shows `FSKit cache invalidation failed: cache update rejected` followed by a deliberate stop with the checkout retained. The current run had one stop. In the previous run one `gitfs-sync` case published a malformed shared note, and no later run reproduced it.
- **History scans took 0.7 to 1.2 s.** The same question took 63 to 79 ms on Linux. The load makes the size of that gap unreliable.

## Run details and limits

- December 24, 2026. Linux ran on a DGX Spark with Ubuntu 24.04, Linux 6.17.0-1029-nvidia on ARM64, 20 cores, ext4 on NVMe, Git 2.43.0, Python 3.12.3, fusermount3 3.14.0 and the [GitFS 3.0.0 Linux ARM64 release](https://github.com/vtemian/gitfs/releases/tag/v3.0.0), checked against its published SHA-256. macOS ran on a MacBook Pro with an M1 Max, macOS 27.0.1, Git 2.53.0, Python 3.11.0 and the [3.0.0 FSKit release](https://github.com/vtemian/gitfs/releases/tag/macos-v3.0.0).
- Both current runs used the [suite at `df8dc80`](https://github.com/vtemian/gitfs/tree/df8dc806c709f901fedabacc94bd5f5997ba3465/benchmarks/memory/longrun). The Linux run took 73 minutes. The order of the stores rotated with each repetition. The Spark was shared. Its load average was 3.5 at the start and 9.7 at the end.
- [Earlier runs](results/superseded/README.md) are kept. They exposed a flawed convergence test in the suite and a Git watcher that lost a journal line in 2 of 10 runs because it rebased a checkout agents were writing to. The watcher now merges and lost none in 20 later runs and 10 further checks. The previous run also overstated the CPU of concurrent `git-save` agents and let GitFS poll an idle remote less often than the watcher.
- The remote is a local bare repository. Network latency would add to every publication time and would probably narrow the gap between the two synchronous stores.
- Five repetitions support the pass counts. They are too few to rank timings that differ by less than their ranges.
- The suite scripts the agent. It measures what each store makes possible and what it costs, and leaves out whether a model would notice the problem or pick these commands.

Print every check and measurement from the stored data with the following commands.

```bash
python3 -B benchmarks/memory/longrun/report.py benchmarks/memory/longrun/results/linux-spark/results.csv --reps 5
python3 -B benchmarks/memory/longrun/report.py benchmarks/memory/longrun/results/macos-fskit/results.csv --reps 3
```
