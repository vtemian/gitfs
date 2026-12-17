# Kernel page reuse on Bastion

A read-only GitFS scan of 1,000 small notes took **122.80 ms** at the median, down from **146.77 ms** with directory entry expiry alone. An immediate second scan saved **40.6%** in a separate test. The main scan still took **12.0×** as long as a plain checkout.

## Paired searches

December 17, 2026. Each of six readers ran one excluded warmup and 24 measured rounds. The [Rust runner](lab.rs) rotated the starting reader, reversed direction every six rounds and alternated the order of the separate-file and TSV searches. The [raw data](results/pages/compare.csv) includes warmups. The p95 is the 23rd sorted sample. Throughput uses the unrounded median. The final two columns show median times for retrieving two named files and searching the same records in a single TSV.

| Reader | Scan median (ms) | Scan p95 (ms) | Notes/s | Named pair (ms) | TSV (ms) |
|---|---:|---:|---:|---:|---:|
| Plain checkout | 10.23 | 12.94 | 97,752 | 2.23 | 3.26 |
| Installed GitFS 2.2.0 | 595.81 | 662.70 | 1,678 | 4.45 | 6.29 |
| Before, default | 146.77 | 195.72 | 6,813 | 2.81 | 4.70 |
| Page reuse, default | 122.80 | 138.59 | 8,143 | 2.98 | 3.79 |
| Before, 10 ms | 169.66 | 205.05 | 5,894 | 2.84 | 4.70 |
| Page reuse, 10 ms | 128.22 | 141.69 | 7,799 | 2.71 | 5.08 |

The default saved 16.3% at the median and won 20 of 24 paired scans. With a 10 ms metadata timeout it saved 24.4% and won all 24. Smaller queries had mixed results. The named pair regressed by 0.17 ms at the default and the TSV by 0.38 ms at 10 ms. Host load varied. Compare within each series, since the time between scans affects name and attribute reuse.

## What the kernel reused

The [back-to-back test](results/pages/reuse.csv) waited 1.2 seconds before each pair, ran two consecutive scans per build and reversed build order each round. Each row has 12 measurements after a warmup. The p95 is the maximum. The new build won all 12 pairs for both scans.

| Scan | Before median / p95 (ms) | Page reuse median / p95 (ms) | Median saved |
|---|---:|---:|---:|
| After metadata expiry | 162.26 / 194.64 | 127.12 / 154.14 | 21.7% |
| Immediate repeat | 108.91 / 125.69 | 64.75 / 77.33 | 40.6% |

A separate [FUSE debug trace](results/pages/trace.csv) counted kernel requests. Both builds handled 1,001 OPEN requests per scan, including the preference file. Both needed 1,001 READ requests on the first scan. With page reuse, READ fell to **zero** on both subsequent scans. The previous build needed 1,001 each time. LOOKUP stayed the same across builds at 1,003 on the first scan, one on the repeat and 1,003 after expiry. Each scan verified the byte count (1,024,000) and all ten matching IDs.

Linux can retain pages across opens when GitFS sets [keep_cache](https://github.com/libfuse/libfuse/blob/fuse-3.14.0/include/fuse_common.h#L59-L64). This removes data requests on cache hits. GitFS still opens the backing file and checks for Git LFS pointers. The experiment used warm OS caches and a small working set. Memory pressure can evict pages. The [mount options](../../docs/arguments.md#kernel-cache-behavior) describe support checks and how to opt out.

## Checkout checks

- The [live tests](../../tests/mount.rs) replace same-size, multi-page files on a peer and read through a pre-checkout descriptor before reopening. GitFS retires affected readers before notifying the kernel so a stale descriptor cannot refill the cache. A read through that descriptor can return `ESTALE`. Reopen the path to get the current file.
- In a control build with only the `retire_readers` call removed, the ordinary file passed but a new open of the Git LFS asset returned the wrong bytes after sync. Restoring the call fixed the LFS case. All 65 unit tests and 16 CLI and mount tests passed on Linux.
- A daemon started with `mount -t fuse.gitfs` synchronized an external commit. Through a bind mount, 1,000 warmed names matched immediately after `sync --wait` across 250 renames, 250 deletions, 250 file-to-directory replacements and 250 same-size edits.
- Repeating the trace with `ro,metadata_timeout=0` and `rw,metadata_timeout=1` produced 1,001 READ requests on all three scans in both cases. A [worker test](../../src/tests.rs) simulates a failed notification and checks that reuse stays off.

## Agent memory suite

These [two-reader runs](results/pages/search.csv) used ten measured rounds after one warmup. Fewer intervening queries give metadata more opportunity to remain cached. All values are median / nearest-rank p95 in milliseconds. Handoff ends when the second checkout sees the new note.

| Operation | GitFS with page reuse | Git script |
|---|---:|---:|
| [Automatic handoff](results/pages/handoff.csv) | 1,545.70 / 1,825.72 | 1,124.62 / 1,640.33 |
| [Explicit handoff](results/pages/flush.csv) | 19.20 / 21.40 | 75.54 / 96.05 |
| Separate notes | 58.65 / 71.22 | 10.35 / 11.33 |
| Single TSV | 3.90 / 6.03 | 3.44 / 4.64 |

All 30 [failure probes](results/pages/probes.csv) matched the previous outcomes and commit counts. Direct checks of all 74 handoff and probe remotes, including warmups, verified branch tips, commit counts, note contents, preferences and `git fsck --full`. A single [idle sample](results/pages/idle.csv) recorded 40 ms of combined reader and writer CPU for GitFS and 270 ms for the script over 15 seconds per pair, at 10 ms resolution.

## Reproduce

Bastion ran Ubuntu 24.04 on an AMD Ryzen 5 3600 with Linux 6.8.0-60-generic, libfuse 3.14.0, Git 2.43.0 and GitFS `2.2.0-1~ppa81~ubuntu24.04` installed. The [memory fixture](README.md#reproduction-and-limits) uses private namespaces, kernel FUSE mounts, local bare remotes and a fresh unprivileged process for each query. The timings exclude GitHub and model inference. GitFS used rustc 1.91.1 and the runner used rustc 1.75.0.

From the repo root on a disposable Linux host with the runner prerequisites and the 2.2.0 package at `/usr/bin/gitfs`, use the same release profile for both revisions.

```sh
set -eu
work=$(mktemp -d)
for rev in 55701f9 6ebd53e; do
    mkdir "$work/$rev"
    git archive "$rev" Cargo.toml Cargo.lock src | tar -xf - -C "$work/$rev"
    cargo build --locked --release --manifest-path "$work/$rev/Cargo.toml" --target-dir "$work/$rev/target"
done
before="$work/55701f9/target/release/gitfs"
after="$work/6ebd53e/target/release/gitfs"
for mode in compare reuse trace; do
    sudo benchmarks/memory/run "$mode" "$before" "$after" > "$work/$mode.csv"
done
for mode in search handoff flush probes idle; do
    sudo env PATH="$(dirname "$after"):$PATH" benchmarks/memory/run "$mode" > "$work/$mode.csv"
done
```
