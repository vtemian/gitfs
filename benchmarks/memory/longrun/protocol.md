# Running the long-running memory suite

[run.py](run.py) runs every scenario for every store and writes one CSV row per measurement or check. [report.py](report.py) validates a CSV and prints every check and metric. [scenarios.py](scenarios.py) holds the tasks and the scoring, [stores.py](stores.py) the five stores, and [gitflow.py](gitflow.py) the Git workflow. Everything uses the Python standard library. No model is called and nothing leaves the machine.

## The five stores

Every store receives the same file operations from the same task code. An agent saves by rewriting a whole file in place, as a file write tool does.

By default a stale handle interrupts the case. In a separate experiment, `--retry-stale` lets concurrent agents reopen `memory.md` and reapply just their field after `ESTALE` on a read or write. They wait 25, 50 and 100 ms before up to three retries. Publication, journal appends and other errors never enter this loop. `shared_edits_retried` counts distinct edits and `stale_retries` counts extra attempts. The elapsed time includes the waits. Keep these results separate from the default runs.

| Store | What happens on a save | Resident process |
|---|---|---|
| `markdown` | The file changes. Agents on one machine share the directory | None |
| `git-save` | The save calls `gitflow.checkpoint`, which stages, commits and pushes before it returns | None |
| `git-batch` | `gitflow.py watch` commits and pushes after a quiet period, polls the remote when idle and flushes on SIGTERM | One per checkout |
| `gitfs` | A writable GitFS mount commits and pushes after the same quiet period | One per mount |
| `gitfs-sync` | The same mount, and the save also runs `gitfs sync --wait` before it returns | One per mount |

`git-save` and `gitfs-sync` are the synchronous pair. `git-batch` and `gitfs` are the batching pair. The batching stores use `--quiet` as their quiet period (one second, where GitFS defaults to five) and the resident stores poll the remote every `--fetch` seconds (two, where GitFS defaults to 30). GitFS normally slows to one poll every 30 minutes after ten quiet periods without filesystem requests or open writers. The suite sets `idle_fetch_timeout` to the same two seconds, because the watcher never slows down. Each Git or GitFS agent has its own checkout or mount of one local bare remote.

The checkpoint is the commit workflow under test. It holds a lock per checkout, removes an index lock left by a killed Git process, pushes first and fetches only after a rejected push. A synchronous save owns its checkout for the duration of the call, so it rebases local commits for a linear history. When the rebase conflicts it merges instead, keeps the local lines of the conflicting hunks, keeps the other side as the second parent and returns the affected files to the caller. The watcher shares its checkout with a live writer. It always merges, never stashes, and puts the merge off when Git refuses to overwrite a newer unsaved edit. A failed push leaves the commit for a later call.

## Timing boundaries

All stores share one clock per save. It starts immediately before the file is opened for writing.

- `ack_ms` ends when the save returns to the agent. For the synchronous stores this includes the commit and push.
- `commit_ms` ends when the local branch first moves. From then on an overwrite cannot destroy the saved version.
- `remote_ms` ends when the remote branch first moves, and counts only if the remote then holds the saved text. From then on losing the machine cannot destroy it.

A thread reads both loose ref files every 0.5 ms, so no store pays for a Git process to be observed. Plain files have no commit and no remote, and those cells stay empty. The remote is a local bare repository, which leaves out network latency and favours short operations.

## What the scenarios do

| Scenario | Cases | What is validated |
|---|---|---|
| `latency` | 15 spaced saves, then 12 saves 250 ms apart | Final note, one revision per spaced save, how many of the 12 burst versions stay recoverable |
| `overlap` | Two agents edit different sections, the same line, or rewrite the note from a stale read | Both edits present, one clean winner, the losing value reachable in history, whether the writer was told, restoring the reverted line |
| `overwrite` | After 40 or 400 dated saves a bad save changes a decision, deletes a section and adds a valid ticket. Four more saves follow and one deletes a topic file | The decision, section and file restored with later saves kept, byte for byte, locally and on a fresh clone. A question about a past value. A value saved 0.3 s before it was overwritten |
| `interrupted` | A writer killed mid-file, a writer killed before its rename, the sync component killed with an unpublished save | Whether the note is torn, restoring the last complete note, manual steps and time to restore service |
| `fresh` | The machine is lost and a new session starts from the remote. Eight saves, the last three 0.3 s apart, then a sudden loss | Recovered state, finding the last three changes, saves lost |
| `remount` | Five cycles of save, immediate clean stop, restart | The pending save is on the remote when the stop returns, the note survives, a second replica matches |
| `syncfail` | Five saves with the remote away, a competing push during the outage, a clean stop during the outage | Unaided publication within 45 s, the merged result, losing values reachable, manual steps |
| `concurrent` | 2 and 8 agents, 24 saves each, pauses of 0.4 to 2 s. 60% append to a private journal, 25% update the agent's own section of a shared note, 15% rewrite one shared line | Complete journals, every agent's last status present, replicas whose files equal the published tree, a well-formed note, `git fsck` |
| `upkeep` | 15 idle seconds at both history depths | CPU of the sync component, local bytes, resident processes, lines of workflow code to own |

History is seeded identically for every versioned store: the suite commits the revisions with dates ten minutes apart and pushes them before any endpoint starts. Plain files receive only the last revision. Later saves go through the store under test.

Recovery runs as a fixed sequence of shell commands, one per store family, through the interface an agent would have: `git log`, `git log -S` and `git show` in a checkout, `ls`, `grep` and `cp` under `history/` on a mount, and nothing for plain files. Edits replace one exact passage, as an edit tool does. The suite counts each command and edit as a call and adds the bytes sent to the bytes returned as `*_context_bytes`. These are bytes an agent must read and write. Tokens were not measured. Dividing by four gives a rough English-text estimate.

A check is 1, 0 or blank when it does not apply. A case that raises an error records `completed` as 0 with the message and the remaining cases still run. Counts such as `saves_lost` and `manual_steps` are metrics. A manual step is one command an operator runs that the store did not run for itself.

`writer-told-of-conflict` counts notices returned to a caller by a save or an explicit sync. `conflicts_reported` sums the file counts from those responses, including the first successful wait after a background merge. A batching mount can converge without a single explicit wait. In that case the caller receives no notice during the workload, even when the mount records a conflict in its status.

## What is not measured

- No model takes part. Whether an agent notices a bad note, or chooses these commands, is outside the suite. The [ten-session study](https://github.com/vtemian/gitfs/pull/26) measured that for one guided repair.
- The remote is local. GitHub latency, authentication failures and partial transfers are absent.
- A machine loss removes the checkout and kills the processes. The remote survives.
- The Git watcher sees files, where GitFS sees open file handles. A slow writer that keeps a file open is committed half-written by the watcher. The [earlier probes](../README.md#failure-and-concurrency-checks) measured that case and this suite does not repeat it.
- CPU and idle figures come from `/proc` on Linux at 10 ms resolution and are absent on macOS.

## Reproduce

On Linux with Git, Python 3.10 or later, FUSE 3 and a GitFS executable, run the tests and then the suite from this directory. The run below took 73 minutes on the DGX Spark.

```sh
TEST_GITFS=$(command -v gitfs) python3 -B -m unittest -v
python3 -B run.py --out results/new --gitfs "$(command -v gitfs)" --reps 5
python3 -B report.py results/new/results.csv --reps 5
```

`--methods markdown git-save git-batch` needs no mount. `--scenarios` selects scenarios. Each case builds new repositories under a temporary directory, unmounts what it mounted and deletes its files. A case that cannot unmount keeps its directory and prints the path.

On macOS, FSKit runs the two GitFS stores. `--no-kill` leaves out the `sync-component-killed` and `loss-window` cases and makes `machine-loss` stop its store cleanly before deleting it, so no dead FSKit volume is left on the machine.

```sh
python3 -B run.py --out results/new-macos --methods gitfs gitfs-sync --reps 3 --fleets 2 4 --no-kill
```
