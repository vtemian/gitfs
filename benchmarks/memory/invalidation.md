# Linux checkout invalidation on Bastion

These measurements cover the inode changes included in GitFS 2.3.0. The next [directory entry experiment](entries.md) measures caching names as well.

The new Linux read-only default cut the median time to search 1,000 Markdown files by **53.6%** compared with the previous development build. It won all 24 paired scans. The ordinary checkout was still **15.8× faster**. The writer keeps a zero attribute timeout by default.

## Search results

| Reader | Median (ms) | p95 (ms) | Notes/s at median | Named pair (ms) | Single TSV (ms) |
|---|---:|---:|---:|---:|---:|
| Plain checkout | 7.30 | 8.59 | 136,977 | 1.54 | 2.13 |
| Installed GitFS 2.2.0 | 308.42 | 381.90 | 3,242 | 1.89 | 3.15 |
| Previous default | 247.76 | 289.75 | 4,036 | 1.90 | 3.13 |
| New default | 114.99 | 138.56 | 8,697 | 1.66 | 2.86 |
| Previous 10 ms setting | 85.02 | 106.69 | 11,762 | 1.74 | 2.97 |
| New 10 ms setting | 105.23 | 116.39 | 9,503 | 1.54 | 2.82 |

The last two columns are medians. Each scan verifies all ten matching IDs and 1,024,000 bytes. [Raw paired results](results/invalidation/compare.csv) include a warmup at round zero, excluded from the summary. The six readers rotate through every starting position and reverse direction every six rounds. The nearest-rank p95 is the 23rd sorted sample. Measurements include a fresh unprivileged process for every query.

**The 10 ms setting regressed by 23.8%.** Previously a positive `metadata_timeout` let Linux cache both file attributes and names. The new implementation rechecks names on every lookup, which costs more but makes remote deletes, renames and type changes visible. The 10 ms run was faster than the one-second default in this series. The [earlier run](results/invalidation/smoke.csv) with identical binaries put the two within 3 ms of each other. Host load varied, so these results do not establish an optimal timeout.

## Why it works

The worker compares the local Git tree with the actual fast-forward or merge target. It collects changed paths and their ancestors before checkout. After checkout it releases the filesystem lock and asks libfuse to invalidate those inodes before completing `sync --wait`. It also sends notifications if checkout returns an error after touching files. Idle polls skip this work.

Linux read-only mounts can now reuse attributes for up to one second. Name caching stays off because [libfuse’s path API](https://github.com/libfuse/libfuse/blob/fuse-3.14.0/lib/fuse.c#L4363-L4371) invalidates inode data and attributes. An explicit `metadata_timeout=0` disables the attribute cache. See [mount options](../../docs/arguments.md#kernel-cache-behavior) for fallback behavior.

The [FUSE debug counts](results/invalidation/trace.csv) cover startup, readiness and a separate first scan including the preference file. GETATTR requests fell from 6,020 to 1 with the new default. LOOKUP stayed at 2,011. Both builds still did 1,001 opens, reads and releases. At 10 ms, LOOKUP rose from 1,017 to 2,011. Logging was off during timings.

## Correctness

The [live regression test](../../tests/mount.rs) warms a directory descriptor, pushes remote edits, waits for sync and immediately checks attributes, equal-size replacements, truncation, executable permissions, rename, delete and transitions from file to directory to symlink. It covers a read-only custom view and a writable root view with a one-second timeout. With the notification callback disabled as a control, the open parent still reported two links when the backing checkout had three. Both views passed with notifications enabled.

The test suite also checks which paths change after a merge. A separate daemon run through `mount -t fuse.gitfs` verified `status`, an external push, `sync --wait`, the changed bytes and clean unmount. The development executable was bound over the package binary inside a private mount namespace for that test. The installed package remained unchanged.

## Memory suite rerun

The original two-reader suite used ten measured rounds with one warmup, independently of the six-reader comparison. Values are median / p95 in milliseconds. At ten samples p95 is the maximum.

| Operation | New GitFS | Git script |
|---|---:|---:|
| [Automatic handoff](results/invalidation/handoff.csv) | 1,565.50 / 2,038.33 | 1,016.05 / 1,624.86 |
| [Explicit handoff](results/invalidation/flush.csv) | 12.44 / 13.37 | 40.65 / 42.94 |
| [Separate notes](results/invalidation/search.csv) | 109.23 / 122.15 | 7.18 / 8.47 |
| [Single TSV](results/invalidation/search.csv) | 2.84 / 3.76 | 1.93 / 3.01 |

All 30 [failure probes](results/invalidation/probes.csv) matched the previous outcomes and commit counts. I checked the tips, saved notes, preferences, commit counts and Git object integrity of all 74 handoff and probe repositories, including warmups. The [idle sample](results/invalidation/idle.csv) measured 30 ms of CPU for GitFS and 290 ms for the script over 15 seconds per pair at 10 ms resolution.

## Reproduction

December 16, 2026 on the [same Bastion machine and memory fixture](README.md#reproduction-and-limits). The [existing comparison procedure](reads.md#reproduce) applies with `8dbe389` as the before revision and `7430dfe` as the after revision. Both used locked release builds with rustc 1.91.1. The memory runner used rustc 1.75.0. All repositories were disposable local Git remotes. The search series used warm OS caches and measured steady-state reads. Notification costs for checkouts changing thousands of paths were outside this test.
