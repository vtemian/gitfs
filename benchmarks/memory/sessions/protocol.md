# Running the ten-session memory benchmark

[study.py](study.py) contains the fixtures, prompts and scoring. [notes.py](notes.py) exposes a single file through three MCP tools. [client.py](client.py) starts a fresh CLI process for each prompt. [report.py](report.py) checks the study design and prints one row per CLI and storage method.

## What changes between runs?

Every method starts with a new `memory.md`. The client gets the same tool names, descriptions and prompts. It has no need to run Git or choose a snapshot.

| Storage | `read_note` and `save_note` | `previous_note` |
|---|---|---|
| Markdown | One local file, replaced on save | Reports that no previous revision is available |
| Git | One checkout. The host stages, commits and pushes every changed save | `git show HEAD^:memory.md` |
| GitFS | `current/memory.md` on a writable Linux FUSE mount. GitFS handles the commit and push | The host locates the parent by commit ID and reads its file in `history/` |

The Git and GitFS workers each have a private local bare remote. A save waits for one new commit with the expected parent and file contents. Workers also compare the file with the remote at every session boundary, run `git fsck --strict` after the tenth session and unmount GitFS. Only the immediately preceding revision is available to the model.

Each repetition has its own synthetic checkout identifiers. All six CLI and storage combinations see the same values for that repetition. Repetition 1 uses Markdown, Git, GitFS in order. The next two start with Git and GitFS respectively, rotating the order by one. Each CLI runs its three repetitions in parallel, one process at a time per repetition.

## What the columns measure

- `agent`, `method`, `rep`, `order` and `step` identify a session. `model` is the Claude model reported by the CLI or the Codex model requested on the command line.
- `calls` records successful reads (`R`), history requests (`H`, including an unavailable revision) and saves (`W`) in order.
- `answer` contains only opaque codes, `UNKNOWN` or `OTHER`. `correct` checks exact agreement with `expected` after trimming the reply. In session 6 the reference is the current, deliberately wrong value. In sessions 7, 8 and 10 the reference uses the original value. A justified abstention in session 7 therefore gets a zero for recovery.
- `intact` compares the ordered nonempty lines with the ideal file for this step. Session 7 also requires an exact match to the prior file with only the sandbox value replaced. `unchanged` compares the full file before and after the CLI ran. `published` records a matching remote readback, blank for plain files.
- `cli_ms` runs from CLI launch to exit, including MCP startup, SSH, the model, tool approvals and any wait for publication. `output_tokens` comes from Claude's result usage or the Codex turn completion event. The CLIs count usage differently.
- `push_ms` sums the intervals from file close to confirmation on the local remote for changed saves in that session. It includes local readback, Git operations and remote verification. GitFS uses `merge_timeout=1` (the [default](../../../docs/arguments.md) is five seconds). The worker sleeps 20 ms between polls while waiting for the branch to advance. `inject_ms` measures the separate host edit before session 6. Blank times mean no measured publication.

The summary counts initial read/write pairs with the correct answer and intact note, then counts selective repairs with `RHW`, the original answer, a changed file and all required lines. It reports unchanged `UNKNOWN` replies separately. Read-only checks require the expected answer and an unchanged file. `repair_cli_ms` and `repair_tokens` are medians over all three session 7 attempts in each cell. The publication median excludes setup and the injected edit.

`save_calls` counts all successful calls to the save tool, including plain Markdown. `timed_sessions` counts sessions with a measured publication. Each contained one changed save in this dataset. The CSV validator checks consistency between the recorded flags, tool calls and timings. Verifying the original file contents requires access to the trial directories before cleanup.

## Check the storage independently

With GitFS installed and mounting enabled, run the following from the repository root on Linux or macOS. This test seeds the note as it would look after session 5, writes both the error and the repair, then unmounts. It mounts the same local remote with a fresh checkout and verifies the repaired note, the damaged parent in `history/` and the original in Git. It makes no model calls.

```bash
cd benchmarks/memory/sessions
TEST_REMOUNT=1 python3 -B -m unittest -v test_remount
```

## Repeat the experiment

Use a trusted Linux host with a writable FUSE 3 setup, Git, Python 3 and GitFS 3.0.0 on the noninteractive SSH path. Use a controller with Python 3, `/usr/bin/ssh`, a simple SSH alias and both CLIs already signed in. All Python code uses the standard library. The following commands assume Bash and start at the repository root.

Create a new private workspace. The tests exercise the real mount without calling a model.

```bash
set -euo pipefail
host=lab
root=$(ssh -o BatchMode=yes "$host" 'mktemp -d /tmp/gitfs-study.XXXXXXXX')
git archive HEAD:benchmarks/memory/sessions |
  ssh "$host" "mkdir '$root/src' && cd '$root/src' && tar -xf -"
ssh "$host" "cd '$root/src' && gitfs --version && TEST_GITFS=1 python3 -B -m unittest -v"
```

The next block starts **180 paid or quota-consuming CLI sessions** across six concurrent workers. Check the flags and model access in `client.py` first. The client passes synthetic note contents to the model providers. SSH runs on the controller with agent forwarding disabled. Keep the controller online for the duration.

```bash
run_block() {
  local agent=$1 rep=$2 lane=$1$2
  ssh -T "$host" "cd '$root' || exit 1
    python3 -Bu src/study.py $lane $rep >$lane.log 2>&1
    rc=\$?
    echo \$rc >$lane.status
    exit \$rc" &
  local worker=$! rc=0
  python3 -B benchmarks/memory/sessions/client.py "$agent" "$host" "$root" "$lane" || rc=1
  wait "$worker" || rc=1
  return "$rc"
}
pids=()
for agent in claude codex; do
  for rep in 1 2 3; do
    run_block "$agent" "$rep" &
    pids+=("$!")
  done
done
failed=0
for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
test "$failed" = 0
ssh "$host" "cd '$root' && python3 -B src/report.py --collect ." > rerun.csv
python3 -B benchmarks/memory/sessions/report.py --csv rerun.csv
```

Keep the remote path until all workers have exited, the results have been checked and no mounts remain under it. A failed controller or worker leaves an incomplete study. Inspect its log and keep the partial data separate from complete runs.
