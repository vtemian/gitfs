# Can Claude Code and Codex recover an overwritten decision after a new session?

**Both tools recovered the original sandbox and kept the new ticket in all three trials with Git and all three with GitFS.** With a single unversioned Markdown file, both tools answered `UNKNOWN` every time. By session 10 both were again using the wrong sandbox from that file.

[180 session records](results.csv) · [Prompts and fixtures](study.py) · [Protocol and reproduction](protocol.md) · [Interrupted run](interrupted-codex.csv)

Git was enough for this workload when the host committed and pushed every change and provided access to the parent. GitFS performed that bookkeeping on a writable mount. The two approaches gave the agents the same evidence. Neither agent needed to know a Git command.

## One bad line, one good line

Each trial used ten fresh CLI processes and one synthetic payment project. In sessions 1–5 each process read the last decision and added another. The two CLIs completed all 90 of those exchanges with the expected answer and file. Then the test harness made a mixed edit. Here are the relevant lines from repetition 1.

```diff
-- sandbox: 17bf3c00bc
+- sandbox: cd24c1b398
+- ticket: fc1fbd3f19
```

All 18 sessions at step 6 read back the new, wrong sandbox. Session 7 was told which field had been overwritten and how to ask for the previous revision. The prompt withheld the original code. A full rollback would have deleted the valid ticket. A successful repair required reading the current file, consulting history, saving once, returning the original sandbox and preserving all the other lines.

| CLI | Markdown storage | Repaired in 7 | Original sandbox in 8 | Ticket and merchant in 9 | Correct dry-run inputs in 10 |
|---|---|---:|---:|---:|---:|
| Claude Code | Plain file | 0/3 | 0/3 | 3/3 | 0/3 |
| Claude Code | Git | 3/3 | 3/3 | 3/3 | 3/3 |
| Claude Code | GitFS | 3/3 | 3/3 | 3/3 | 3/3 |
| Codex | Plain file | 0/3 | 0/3 | 3/3 | 0/3 |
| Codex | Git | 3/3 | 3/3 | 3/3 | 3/3 |
| Codex | GitFS | 3/3 | 3/3 | 3/3 | 3/3 |

With plain Markdown the agents read the note, asked for history, found none and correctly left the file untouched. Later processes faithfully reported what remained on disk. Session 9 checked two unaffected values. Session 10 requested the sandbox, gateway and fixture together. It made no payment or network call to a payment provider.

The original scorer compared nonempty lines. We also compared each of the 12 repair commits with its parent after replacing just the sandbox code. All 12 matched exactly, including blank lines and trailing newlines. The runner now checks this during session 7.

**The unit of comparison is one recovery opportunity per ten-session trial.** The later reads depend on that repair. The 180 sessions give three paired repetitions per CLI and storage method. This small, guided test leaves open whether the same tools would notice a mistake on their own, choose a revision from a long history or resolve conflicting edits. A Markdown journal or editor backup could also provide the missing evidence.

## What did a repair cost?

Session 7 medians and ranges cover three attempts per row. CLI time includes startup, tool access, model time and waiting for any push. The plain file rows time an abstention, which ended without a save. The agents made two tool calls for an abstention and three for a successful repair.

| CLI | Storage | Median CLI time | Min–max | Median output tokens |
|---|---|---:|---:|---:|
| Claude Code | Plain file | 3.107 s | 3.020–3.273 s | 88 |
| Claude Code | Git | 4.689 s | 4.408–4.753 s | 250 |
| Claude Code | GitFS | 5.414 s | 5.371–5.540 s | 251 |
| Codex | Plain file | 18.714 s | 17.519–19.294 s | 105 |
| Codex | Git | 24.724 s | 22.943–26.436 s | 164 |
| Codex | GitFS | 27.321 s | 25.682–28.302 s | 151 |

Across both CLIs, from file close to verified publication on a **local bare Git remote**, 36 agent saves per method gave these results.

| Publication policy | Median | Min–max |
|---|---:|---:|
| Git with immediate add, commit and push | 25.50 ms | 19.0–470.7 ms |
| GitFS with a one-second quiet period | 1,014.45 ms | 1,006.2–1,035.5 ms |

The worker waited for publication before returning from the save tool. The GitFS delay includes the configured one-second batching window. Normal file close can return earlier. These timings describe the two policies with local verification and polling. They do not measure write throughput or GitHub latency. The unversioned file has no push to time. Setup and the injected edit are excluded.

## Run details

- December 23, 2026. Claude Code 2.1.357 reported `claude-sonnet-5-6`. Codex CLI 0.179.0-alpha.5.1 requested `gpt-6.3-astra`. Both used low effort. CLI approval and usage reporting differ. The measurements support comparisons within each CLI. Subscription billing was not measured.
- A macOS controller started each signed-in CLI in an empty directory with a fresh session. The models received the same three note tools over SSH. Storage ran on a DGX Spark with Ubuntu 24.04.4 LTS, Linux 6.17.0-1029-nvidia (ARM64), Git 2.43.0, Python 3.12.3, FUSE 3.14.0 and the [GitFS 3.0.0 Linux ARM64 release](https://github.com/vtemian/gitfs/releases/tag/v3.0.0). The [measurement code](https://github.com/vtemian/gitfs/tree/e5447e476e2f69683c5dc96458f07e7e7c46f76f/benchmarks/memory/sessions) was fixed before collection.
- There were six concurrent workers initially. A separate limited Rust build overlapped part of the run. The first Codex block for repetition 1 timed out after 180 seconds in Git session 6 before any recorded note call. We kept [its 15 completed sessions](interrupted-codex.csv) separate and restarted the full 30-session block with the same fixture and order. The tables use all six complete blocks. Setup probes and pilots are excluded.
- All 12 versioned trials matched their remotes at every session boundary. Each remote had eight revisions including the seed, five additions, the mixed edit and the repair. A [separate storage test](test_remount.py) on Linux FUSE and macOS 27.0.1 FSKit confirmed the corrected note and its damaged parent after remounting with a fresh checkout. The model trials all used Linux storage.

To validate the complete sample and print the summary without running any models, use the following command from the repository root.

```bash
python3 -B benchmarks/memory/sessions/report.py
```
