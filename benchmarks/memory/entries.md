# Directory entry expiry on Linux

On December 17, 2026, the new GitFS build took **134.10 ms** to search 1,000 small files on Bastion, down from **176.53 ms** for the 2.3.0 source build. That saved **24.0%** at the median. An immediate second scan saved **42.9%** in a separate test. The ordinary checkout still completed the main scan 13.5× faster.

## Paired search

| Reader | Median (ms) | p95 (ms) | Notes/s at median | Named pair (ms) | Single TSV (ms) |
|---|---:|---:|---:|---:|---:|
| Plain checkout | 9.95 | 11.55 | 100,533 | 2.05 | 3.08 |
| Installed GitFS 2.2.0 | 487.85 | 642.18 | 2,050 | 2.98 | 5.19 |
| 2.3.0 source, default | 176.53 | 212.82 | 5,665 | 2.76 | 4.10 |
| New default | 134.10 | 171.01 | 7,457 | 2.73 | 4.38 |
| 2.3.0 source, 10 ms | 178.83 | 248.61 | 5,592 | 3.47 | 4.62 |
| New build, 10 ms | 140.90 | 173.62 | 7,097 | 2.50 | 4.33 |

The [six-reader run](results/entries/compare.csv) alternated the starting position, reversed direction every six rounds and varied search layout order. Each reader had one excluded warmup and 24 measured rounds. The nearest-rank p95 is the 23rd sorted value. The last two columns are medians. At both settings the new build won 23 of 24 paired scans. The 10 ms setting saved 21.2%. The default single-TSV median regressed from 4.10 to 4.38 ms.

This was a shared host. The [preliminary run](results/entries/preliminary.csv) measured 109.99 and 60.31 ms before a refinement to skip notifications for uncached children. Load increased during the final run, including for plain Git and the unchanged package. Compare builds within each series. The delay between scans can also exceed the one-second cache lifetime as other readers run.

## What survives between scans

The [reuse test](results/entries/reuse.csv) waits 1.2 seconds, runs two scans per build back-to-back, then reverses build order for the next pair. It uses 12 rounds after one warmup, with warm OS file caches. This isolates name reuse from the timing of the other four readers. The [debug trace](results/entries/trace.csv) ran separately with no timing claims.

| Scan | 2.3.0 median | New median | 2.3.0 LOOKUP | New LOOKUP |
|---|---:|---:|---:|---:|
| After the timeout | 178.26 ms | 137.41 ms | 2,003 | 1,003 |
| Immediate repeat | 171.58 ms | 98.06 ms | 2,003 | 1 |

On the repeat scan, the only lookup was the agent checking that `/memory/.git` was absent. Missing names stay uncached. Both builds still handled 1,001 OPEN and READ requests per scan, including the preference file. Every scan checked 1,024,000 bytes and all ten matching IDs.

## Correctness

GitFS uses the existing checkout diff to invalidate file attributes and pages. During those calls it reads the session's actual node IDs from libfuse's outgoing inode notifications. It then asks Linux to [expire cached names](https://github.com/libfuse/libfuse/blob/fuse-3.14.0/include/fuse_lowlevel.h#L1624-L1653) under their parents before sync completes. IDs are discarded after the batch. The [mount options](../../docs/arguments.md#kernel-cache-behavior) describe support checks and fallback behavior.

- With name caching enabled and just entry expiry disabled, changing a file to a directory returned `ENOTDIR` when reading its child immediately after sync. The same [live test](../../tests/mount.rs) passed with expiry enabled, including the subsequent directory-to-symlink replacement.
- Another live test renamed a directory containing a non-UTF-8 filename and replaced that file with a directory. The Linux suite passed 64 unit tests and 14 CLI and mount tests.
- A daemon mounted with `mount -t fuse.gitfs` in a private namespace synchronized an external commit. A separate checkout changed 1,000 warmed names through 250 renames, 250 deletions, 250 file-to-directory replacements and 250 edits. All results matched through a bind mount immediately after `sync --wait`. The refined build avoided the preliminary version's redundant notifications for children of former files.

## Memory suite rerun

The original two-reader suite ran ten rounds after a warmup. Its different time between scans affects cache reuse. Values are median / p95 in milliseconds. With ten samples p95 is the maximum.

| Operation | New GitFS | Git script |
|---|---:|---:|
| [Automatic handoff](results/entries/handoff.csv) | 1,557.38 / 2,004.95 | 1,019.09 / 1,633.77 |
| [Explicit handoff](results/entries/flush.csv) | 24.45 / 30.41 | 76.39 / 93.71 |
| [Separate notes](results/entries/search.csv) | 91.66 / 141.10 | 10.21 / 15.97 |
| [Single TSV](results/entries/search.csv) | 4.18 / 8.65 | 2.89 / 3.41 |

All 30 [failure probes](results/entries/probes.csv) matched the previous outcomes and commit counts. I verified the tips, saved notes, preferences, commit counts and Git object integrity of all 74 handoff and probe repositories, including warmups. The [idle sample](results/entries/idle.csv) measured 20 ms of CPU for GitFS and 380 ms for the script over 15 seconds per pair at 10 ms resolution.

## Reproduce

Use the [same Bastion setup](README.md#reproduction-and-limits) and [build procedure](reads.md#reproduce) with `df3e244` and `c6b4e1c`. Both binaries used rustc 1.91.1, Cargo release builds and the same lockfile. The runner used rustc 1.75.0. The installed package stayed at `2.2.0-1~ppa81~ubuntu24.04`. Readers used actual read-only kernel mounts with local bare Git remotes. Each query started a fresh unprivileged process. No GitHub or inference time is included.

```sh
before="$work/df3e244/target/release/gitfs"
after="$work/c6b4e1c/target/release/gitfs"
for mode in compare reuse trace; do
    sudo benchmarks/memory/run "$mode" "$before" "$after" > "$work/$mode.csv"
done
for mode in search handoff flush probes idle; do
    sudo env PATH="$(dirname "$after"):$PATH" benchmarks/memory/run "$mode" > "$work/$mode.csv"
done
```
