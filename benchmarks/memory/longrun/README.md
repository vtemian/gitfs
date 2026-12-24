# Which store keeps a long-running agent's memory safe: plain files, Git or GitFS?

**No store won everywhere.** Plain Markdown failed every recovery check. Git with a commit on every save passed every recovery check and lost nothing, at the highest CPU cost and with no retry of its own after an outage. GitFS published a save in about half the time of that Git workflow and used a fifth to a seventh of its CPU. It also dropped other agents' edits when two of them conflicted in one file, never told a writer about a conflict, and needed four manual steps after its process was killed.

[5,995 Linux rows](results/linux-spark/results.csv) · [1,422 macOS FSKit rows](results/macos-fskit/results.csv) · [Tasks and scoring](scenarios.py) · [Git workflow](gitflow.py) · [Protocol and reproduction](protocol.md) · [Earlier runs](results/superseded/README.md)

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
| Eight agents, replicas converge without an explicit sync | 5/5 | 0/5 | 5/5 | 4/5 | 4/5 |

All 160 remote `git fsck --strict` checks passed, and every restored state also matched on a fresh clone.

**Where plain files held up.** Agents that share one directory on one machine and replace a single line at a time lost nothing in 240 concurrent saves per run. Plain files lost an edit only when an agent rewrote the whole note from an older read, and then nothing could bring it back.

**Where batching loses.** Both batching stores keep one revision per quiet period. Twelve saves 250 ms apart left 1 of 12 versions recoverable, against 12 of 12 for the synchronous stores. A machine lost right after three quick saves took those 3 of 8 saves with it.

**Where GitFS loses edits.** When Git cannot merge a file, GitFS keeps the entire local file. With eight agents, a conflict on one shared line reverted the status lines of a median of 5 of 8 agents (range 1 to 7) under `gitfs` and 2 of 8 (1 to 4) under `gitfs-sync`. The kept history of one run shows a merge taking one parent's whole note and returning another agent's status to its old value. The reverted values stay reachable in history, and nothing tells any agent to look. The Git checkpoint resolves only the conflicting lines and returns the file name to its caller. It kept all eight statuses in 5 of 5 runs and reported a median of 17 conflicted files per run. The watcher resolves conflicts the same way and has nobody to report to.

## How long a save takes

Linux, 75 spaced saves per store. Median and range in milliseconds, lower is better.

| Clock stops when | markdown | git-save | git-batch | gitfs | gitfs-sync |
|---|---:|---:|---:|---:|---:|
| The save returns to the agent | 0.19 (0.05–0.81) | 17.5 (13.4–44.6) | 0.19 (0.06–0.32) | 7.07 (3.57–10.8) | 9.3 (5.16–16.1) |
| The local branch holds it | | 4.11 (2.56–8.77) | 1,067 (1,008–1,075) | 1,009 (1,005–1,013) | 7.03 (5.19–1,059) |
| The remote branch holds it | | 15.6 (11.7–41.5) | 1,081 (1,019–1,103) | 1,011 (1,007–1,015) | 8.72 (6.33–1,060) |

**GitFS with an explicit sync reached the remote in 8.72 ms, against 15.6 ms for three Git commands.** One of its 75 saves took 1.06 s. **A plain write into a Git checkout returned in 0.19 ms, against 7.07 ms through the mount.** The batching rows mostly measure the one-second quiet period, which is configurable in both stores and defaults to five seconds in GitFS.

With eight agents working for about 32 seconds, the middle save reached the remote in 46.4 ms under `git-save`, 24.9 ms under `gitfs-sync`, 1,024 ms under `gitfs` and 1,111 ms under `git-batch`. The slowest took 95.5 ms, 2,081 ms, 4,993 ms and 4,401 ms. A batching store waits for a quiet second, so an agent that keeps saving keeps postponing its own commit.

## What recovery costs an agent

Each recovery is a fixed list of shell commands through the interface the store offers. Context is the bytes of commands and edits sent plus the bytes of output returned. Tokens were not measured. Divide by four for a rough estimate.

| Task | Measure | markdown | git-save | git-batch | gitfs | gitfs-sync |
|---|---|---:|---:|---:|---:|---:|
| Restore a decision, a section and a file, 40 saves | Calls | 3 | 8 | 8 | 8 | 8 |
| | Context bytes | 2,744 | 3,367 | 3,367 | 3,553 | 3,553 |
| | Time, ms | 5.68 | 70.6 | 13.0 | 46.8 | 58.1 |
| The same, 400 saves | Context bytes | 2,739 | 3,362 | 3,362 | 3,548 | 3,548 |
| | Time, ms | 5.09 | 78.0 | 27.8 | 125 | 137 |
| Answer a question about a past value, 400 saves | Context bytes | 26 | 143 | 143 | 198 | 198 |
| | Time, ms | 1.58 | 8.91 | 9.34 | 53.9 | 54.7 |
| Replace a torn note | Context bytes | 57 | 259 | 259 | 420 | 420 |
| Review the last three changes after a machine loss | Calls | | 2 | 2 | 5 | 5 |
| | Context bytes | | 5,101 | 5,101 | 3,742 | 3,742 |
| Standing instructions | Bytes | 208 | 442 | 442 | 373 | 373 |

The plain-file columns show the cost of looking and finding nothing. Every one of those recoveries failed.

**Git and GitFS cost an agent about the same context.** The selective repair took 5.5% more bytes on GitFS because snapshot paths are longer than commit IDs. Reviewing recent changes took 27% fewer, since `diff` between two snapshots prints less than `git log -p`. Neither grew with history depth, because both playbooks ask for one matching revision.

**Time did grow on GitFS.** `grep` over `history/` opens the file in every snapshot. With 400 saves the past-value question took 53.9 ms on GitFS and 8.91 ms with `git log -S`. Under `git-save` every edit in a repair also pays for a commit and push, which is why its repairs took longer than `git-batch`.

## Failures and upkeep

| | markdown | git-save | git-batch | gitfs | gitfs-sync |
|---|---:|---:|---:|---:|---:|
| Sync process killed with an unpublished save: manual steps | 0 | 0 | 1 | 4 | 4 |
| Time to restore service, ms | 0 | 18.2 | 2,081 | 62.9 | 76.1 |
| Stopped while the remote was away: manual steps | 0 | 0 | 0 | 2 | 2 |
| Remote returns after five offline saves: published after, ms | n/a | never | 711 | 1,948 | 30,807 |
| Clean stop with a pending save, ms | 0 | 0 | 31.4 | 7.11 | 6.96 |
| Start again on the same checkout, ms | 0.05 | 0.1 | 28.9 | 46.2 | 50.5 |
| New session from the remote alone, ready in ms | lost | 17.4 | 38.1 | 53.4 | 54.2 |
| Sync CPU for 192 saves by eight agents, ms | 0 | 12,237 | 8,980 | 1,730 | 2,220 |
| Idle CPU per minute, ms | 0 | 0 | 480–520 | 0 | 0 |
| Resident processes per agent | 0 | 0 | 1 | 1 | 1 |
| Workflow code to own, lines | 0 | 152 | 152 | 0 | 0 |
| Local bytes after 400 saves | 5,189 | 329,583 | 333,433 | 305,944 | 311,524 |

- **A killed GitFS process leaves a dead mount and a checkout it refuses to reuse.** The operator unmounts, commits the pending file in the retained checkout, pushes and mounts again. No save was lost in 10 of 10 kills. The Git checkpoint removed the stale index lock by itself, and the watcher only needed a restart.
- **`git-save` never retried.** It has no process to retry with, so offline commits waited for the next save. For the same reason its replicas never converged unaided. Every run needed one explicit round.
- **Failed explicit syncs lengthen the GitFS retry delay.** GitFS backs off up to 32 s after repeated failures. Five failed `gitfs sync --wait` calls left the mount waiting 30.8 s after the remote returned, against 1.9 s when the saves had not asked for a sync.
- **A torn note and a leftover temporary file were published by all four versioned stores.** History made the torn note repairable. None of the stores knows that a note is incomplete.
- **GitFS used the least CPU.** The Git stores start a process for each Git command. Idle figures have 10 ms resolution, and both resident stores polled the remote every two seconds.

## macOS and FSKit

The two GitFS stores ran three repetitions on FSKit with the released 3.0.0 app. The cases that kill the GitFS process were left out. Checks matched Linux except for the `cp` restore below.

**The Mac was overloaded by unrelated work for the whole run**, with a load average between 164 and 189 on 10 cores. The pass counts stand. The timings show what GitFS did on a saturated machine and say little about FSKit on an idle one.

| | gitfs | gitfs-sync |
|---|---:|---:|
| Deleted file restored with `cp` from `history/` | 0/6 | 0/6 |
| Decision and section restored, later saves kept | 6/6 | 6/6 |
| Pending save published by unmount | 3/3 | 3/3 |
| Offline saves published without help | 3/3 | 3/3 |
| Save returns, ms | 10.3 | 76.5 |
| Remote holds it, ms | 1,041 | 74.8 |
| Past-value question over 400 snapshots, ms | 1,725 | 1,099 |
| Unmount with a pending save, ms | 129 | 115 |
| Mount again, ms | 312 | 372 |

- **Restoring a deleted file with `cp` fails on FSKit.** `cp` creates the copy with the snapshot's read-only mode. On FSKit the create succeeds and the first write gets `Permission denied`, which leaves an empty read-only file that GitFS then commits. The same call works on APFS and on Linux FUSE. `cat SNAPSHOT > current/FILE` works, and so does `cp` over an existing file.
- **A mount can stop under concurrent agents.** With four agents on four mounts, 7 of 24 four-agent cases ended with `Socket is not connected`. Those 24 are the six in the current run, six in each of two earlier runs and six in a diagnostic run that kept its logs and is not stored here. Four of the seven happened while the disk was nearly full, and all of them on the overloaded machine. The GitFS log shows `FSKit cache invalidation failed: cache update rejected` followed by a deliberate stop with the checkout retained. The current run had no stop. One of its `gitfs-sync` cases published a malformed shared note, and six further attempts did not reproduce it.
- **History scans took over a second.** The same question took 54 ms on Linux. The load makes the size of that gap unreliable.

## Run details and limits

- December 24, 2026. Linux ran on a DGX Spark with Ubuntu 24.04, Linux 6.17.0-1029-nvidia on ARM64, 20 cores, ext4 on NVMe, Git 2.43.0, Python 3.12.3, fusermount3 3.14.0 and the [GitFS 3.0.0 Linux ARM64 release](https://github.com/vtemian/gitfs/releases/tag/v3.0.0), checked against its published SHA-256. macOS ran on a MacBook Pro with an M1 Max, macOS 27.0.1, Git 2.53.0, Python 3.11.0 and the [3.0.0 FSKit release](https://github.com/vtemian/gitfs/releases/tag/macos-v3.0.0).
- Both current runs used the [suite at `fb3f9b7`](https://github.com/vtemian/gitfs/tree/fb3f9b76cef378df2eae6546bc9682df11bf4e84/benchmarks/memory/longrun). The Linux run took 74 minutes. The order of the stores rotated with each repetition. The Spark was shared. Its load average was 2.4 at the start and 6.5 at the end, and rose to about 29 in between.
- [Earlier runs](results/superseded/README.md) are kept. They exposed a flawed convergence test in the suite and a Git watcher that lost a journal line in 2 of 10 runs because it rebased a checkout agents were writing to. The watcher now merges and lost none in 10 current runs and 10 further checks.
- The remote is a local bare repository. Network latency would add to every publication time and would probably narrow the gap between the two synchronous stores.
- Five repetitions support the pass counts. They are too few to rank timings that differ by less than their ranges.
- The suite scripts the agent. It measures what each store makes possible and what it costs, and leaves out whether a model would notice the problem or pick these commands.

Print every check and measurement from the stored data with the following commands.

```bash
python3 -B benchmarks/memory/longrun/report.py benchmarks/memory/longrun/results/linux-spark/results.csv --reps 5
python3 -B benchmarks/memory/longrun/report.py benchmarks/memory/longrun/results/macos-fskit/results.csv --reps 3
```
