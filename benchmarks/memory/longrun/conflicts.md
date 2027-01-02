# When eight agents edit one Markdown file

**Linux kept all eight agents' final statuses in every run.** With GitFS 3.0.0, none of the ten Linux runs kept all eight. On macOS, seven runs finished with every status intact and three stopped on stale file handles. In a separate trial, agents that reopened the note and reapplied their own edit finished all ten runs.

## What changed

Previously a conflict on the shared `lead` line could replace the entire file with one writer's copy. The development build keeps that mount's version of the conflicting passage and merges independent changes elsewhere. Both original versions remain in the merge parents. The first successful `gitfs sync --wait` reports the number of conflicting files and the latest merge ID. `gitfs status` keeps the ID until unmount. See [the two-writer example](../../../docs/synchronization.md#two-writers).

## Eight agents, five runs per mode

Each agent had its own mount of a local bare remote. Each scheduled 24 saves, choosing between its journal (60%), its status in `memory.md` (25%) and the shared lead line (15%). The choices were seeded and scheduling varied. All eight agents updated their status in every completed run. The score counts each agent's **last** status once per completed run. Interrupted runs have no final score.

| System and build | Mode | Runs completed | Final statuses kept | Complete journals | Valid note structure |
|---|---|---:|---:|---:|---:|
| [Linux 3.0.0](results/linux-spark/results.csv) | Batched | 5/5 | 18/40 | 5/5 | 5/5 |
| Linux 3.0.0 | Sync on save | 5/5 | 24/40 | 5/5 | 5/5 |
| [Linux `dc5aceb`](results/conflicts-linux-eight/results.csv) | Batched | 5/5 | 40/40 | 5/5 | 5/5 |
| Linux `dc5aceb` | Sync on save | 5/5 | 40/40 | 5/5 | 5/5 |
| [macOS `371f962`](results/conflicts-macos-eight/results.csv) | Batched | 3/5 | 24/24 | 3/3 | 3/3 |
| macOS `371f962` | Sync on save | 4/5 | 32/32 | 4/4 | 4/4 |

Batched mounts commit after one second of quiet in this test. Both modes poll every two seconds. Sync on save also calls `gitfs sync --wait` after each write. These are [test settings](protocol.md). The Linux and macOS development builds share exactly the same Rust code. The macOS build includes the signed development FSKit extension. In the separate two-writer tests, each mode on each OS reported the same-line conflict and kept the losing version in history in 5/5 runs.

### What happens if an agent reopens a stale file?

We repeated the [macOS workload with client retries](results/conflicts-macos-reopen/results.csv), using the same signed binaries. On `ESTALE`, the agent waited, read the latest note and changed only its own field or the lead. **Five edits needed one retry each** across 1,920 saves. Three were batched and two synchronous. Both modes finished 5/5 runs with 40/40 final statuses, complete journals and well-formed notes. Scheduling varies between runs. This retry is an opt-in behavior in the agent script. GitFS itself still returns the error.

## How Git and plain files compared

We ran [all five stores on Linux](results/conflicts-linux-spark/results.csv) at `41def4e`, after the merge change and before the checkout delay. All 195 cases completed. Each cell below counts successful runs out of five. Each Git or GitFS agent worked in a separate checkout or mount. Plain Markdown agents shared one directory.

| Outcome | Plain Markdown | Git on save | Git watcher | GitFS batched | GitFS sync on save |
|---|---:|---:|---:|---:|---:|
| All eight final statuses survived | 5/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| All eight replicas agreed without help | 5/5 | 0/5 | 5/5 | 5/5 | 5/5 |
| Two writers editing different sections from the same starting copy kept both edits | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| Same-line conflict was reported to the writer | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| Losing value was in history | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| Unrelated edits survived a conflict after an outage | n/a | 5/5 | 5/5 | 5/5 | 5/5 |
| Offline saves reached the remote without help | n/a | 0/5 | 5/5 | 5/5 | 5/5 |

The plain files test has one shared copy, so convergence is immediate. Its two-writer test deliberately holds an old copy across another writer's save. The conflict notification test explicitly waits for sync even on batched mounts. A background save alone returns no conflict message.

## What can still go wrong

- **An old read can become a new edit.** After a mount has already integrated a peer's change, a full-file write based on an older read looks like an intentional revert. On writable mounts, background checkout can wait up to 25 ms from fetch completion for a reader to become a writer. This reduces the race. It gives no protection to a copy held for a long time. The stale-rewrite test deliberately removes a line and uses a separate history repair to restore it.
- **Two writers on one mount share a working file.** Independent Git commits are needed for a merge. Use one mount per writer or serialize edits. Re-read shared files before saving.
- **A replaced file can return `ESTALE` on macOS.** Reopen the path, read the current contents and reapply the edit. The default workload stops the case on this error.

## Intermediate measurements

- [Pre-fix build](results/conflicts-baseline/results.csv) at `8d992be` kept 6/8 batched and 7/8 synchronous final statuses in one Linux run. Neither sync reported the same-line conflict.
- [Linux check](results/conflicts-linux-check/results.csv) at `463d32a` missed one scripted history repair in batched mode. A [further run](results/conflicts-linux-final/results.csv) at `f29ab2c` passed all 16 cases. [Ten additional repetitions per mode](results/conflicts-linux-recovery/results.csv) at that revision restored the line in 20/20 attempts. The original miss remains unexplained.
- On macOS with the installed 3.0.0 extension, [the first run](results/conflicts-macos-initial/results.csv) completed 52/54 cases and produced two malformed notes. [Retrying rejected cache updates](results/conflicts-macos-retry/results.csv) completed 54/54 but left one malformed note and two missing final statuses.
- With [a development extension](results/conflicts-macos-dev/results.csv) at `f29ab2c`, two of 54 cases stopped on stale handles. The remaining 52 had no malformed notes. One status reverted in a single-parent commit. macOS also registered the installed app during this series. We checked the running extension path throughout the final series.
- [The initial checkout delay](results/conflicts-linux-window/results.csv) at `12c7c81` preserved 40/40 statuses in each Linux mode. The final code checks readers under the checkout lock and skips the delay for a local-only push.

## Reproduce

Run from the repository root with a matching GitFS build and permission to mount. On macOS use the matching signed app and CLI, enable the FSKit extension and add `--no-kill`. Use a new output directory each time.

```sh
suite=benchmarks/memory/longrun
python3 -B "$suite/run.py" --gitfs "$PWD/target/release/gitfs" \
  --revision "$(git rev-parse HEAD)" --out results-eight \
  --methods gitfs gitfs-sync --scenarios overlap concurrent --reps 5 --fleets 8
python3 -B "$suite/report.py" results-eight/results.csv --reps 5
```

For the macOS retry trial use the [suite](run.py) at `03af6b4` or later with `--scenarios concurrent --no-kill --retry-stale`. For the five-store comparison, use `--methods gitfs gitfs-sync git-save git-batch markdown --scenarios overlap syncfail concurrent --reps 5 --fleets 2 8`. Each CSV has an adjacent `environment.json` with the revision, settings and machine load. The development binaries print `3.1.0`, so use the recorded revisions to identify the builds. Spark ran other jobs during the trials. We use these measurements for correctness and avoid ranking speeds. This [scripted workload](scenarios.py) does not call Claude Code or Codex.
