# Read-only metadata retention on Bastion

After a 1.2-second pause, a search across 1,000 separate notes took **10.08 ms** at the median, down from **32.01 ms** (3.18×). The main benefit was avoiding a metadata refresh between searches. With six readers taking turns, median latency changed little, but p95 fell from **33.04 to 10.98 ms**. Reading a fresh mount was slightly slower.

This compares the [previous directory scan implementation](lookup.md) at `bce23d4` with `953b68b` on December 17, 2026. Both builds already invalidate changed files and names during checkout. The development build raises the default metadata lifetime from one to 30 seconds on [eligible Linux read-only mounts](../../docs/arguments.md#kernel-cache-behavior). It also invalidates affected history date directories. Fetch intervals are unchanged.

## Paired measurements

Times are median / nearest-rank p95 in milliseconds. Each row used 12 alternating pairs after one excluded warmup, except the 30.5-second test with four pairs. The first timed search followed the indicated idle period. The repeat ran immediately afterward on the same mount. The Rust lab verified every search against 1,024,000 bytes and ten exact matching IDs. The listing test checked all 1,000 sorted names.

| Workload | Previous | New | New wins |
|---|---:|---:|---:|
| [Fresh FUSE mount](results/retention/fresh.csv) | 56.77 / 67.20 | 57.73 / 74.58 | 6/12 |
| [After 1.2 s](results/retention/reuse.csv) | 32.01 / 42.01 | 10.08 / 13.60 | 12/12 |
| Immediate repeat | 9.87 / 16.45 | 8.96 / 12.73 | 10/12 |
| [List names after 1.2 s](results/retention/listing.csv) | 2.93 / 3.88 | 2.99 / 3.94 | 6/12 |
| Repeat listing | 2.60 / 3.34 | 2.61 / 3.21 | 6/12 |
| [After 30.5 s](results/retention/long-reuse.csv) | 34.14 / 40.95 | 37.62 / 42.43 | 2/4 |
| Immediate repeat after the long wait | 10.60 / 12.20 | 9.44 / 10.18 | 4/4 |

Throughput after 1.2 seconds rose from 31,239 to 99,177 notes/s, computed from unrounded medians. Setup and teardown were outside the timer. The backing filesystem stayed warm. With 12 or fewer rounds the p95 is the slowest sample. After 30.5 seconds, the new median was 10.2% slower. Each build won two pairs and issued the same requests. Four pairs give a limited estimate of the cost of refreshing expired metadata.

## What Linux requested

Separate debug runs counted FUSE requests for one scan at each delay. Each cell shows previous → new. Both builds read 1,001 files on the first scan, including the preference file. Neither needed a data read for any unchanged repeat.

| Scan | LOOKUP | GETATTR | READDIR | READDIRPLUS |
|---|---:|---:|---:|---:|
| First | 3 → 3 | 0 → 0 | 0 → 0 | 44 → 44 |
| Immediate repeat | 1 → 1 | 0 → 0 | 11 → 11 | 1 → 1 |
| [After 1.2 s](results/retention/trace.csv) | 3 → 1 | 1 → 0 | 0 → 11 | 44 → 1 |
| [After 29 s](results/retention/near-trace.csv) | 3 → 1 | 1 → 0 | 0 → 11 | 44 → 1 |
| [After 30.5 s](results/retention/long-trace.csv) | 3 → 3 | 1 → 1 | 0 → 0 | 44 → 44 |

The remaining LOOKUP checks for a missing `.git`. Negative names stay uncached. The larger saving comes from skipping the attributes for 1,000 directory children. Once the new timeout expires, both builds refresh those attributes in 44 READDIRPLUS calls.

In a [separate checkout trace](results/retention/checkout.csv), a peer changed one 1,024-byte note without changing its size and pushed it. Immediately after `sync --wait`, both builds found the eleventh matching ID. There was **one READ** and three LOOKUP requests for `.git`, the archive directory and `case-0000.md`. The other 999 notes stayed warm.

## Six readers taking turns

The [comparison](results/retention/compare.csv) rotated the starting reader, reversed direction every six rounds and alternated the order of the file and TSV scans. Each reader had one warmup and 24 measured rounds. The p95 is the 23rd sorted value. The last two columns are medians for retrieving two named files and searching the same records in one TSV.

| Reader | Scan median / p95 (ms) | Notes/s | Named pair (ms) | TSV (ms) |
|---|---:|---:|---:|---:|
| Plain checkout | 7.38 / 8.91 | 135,547 | 1.44 | 2.08 |
| Installed GitFS 2.2.0 | 303.67 / 393.89 | 3,293 | 1.79 | 3.30 |
| Previous default | 9.41 / 33.04 | 106,321 | 1.40 | 2.09 |
| New default | 9.04 / 10.98 | 110,589 | 1.46 | 2.15 |
| Previous, 10 ms | 27.63 / 39.45 | 36,189 | 1.57 | 2.41 |
| New, 10 ms | 25.93 / 33.08 | 38,565 | 1.51 | 2.31 |

The new default won 15 of 24 pairs. Seven scans previously exceeded 20 ms, compared with zero here. The plain checkout was still faster. Named reads and TSV searches each regressed by 0.06 ms at the median. With both builds limited to 10 ms, the new build won 14 of 24 pairs. Small differences are hard to separate from load on this shared host.

## Agent memory and synchronization

The [two-reader search](results/retention/search.csv) and handoffs each used ten measured rounds after a warmup. These compare the new build with the periodic Git script. Handoff ends when the reader sees the new note. Times are median / p95 in milliseconds.

| Operation | GitFS | Git script |
|---|---:|---:|
| [Automatic handoff](results/retention/handoff.csv) | 1,565.90 / 1,875.20 | 1,025.36 / 1,630.20 |
| [Explicit handoff](results/retention/flush.csv) | 11.72 / 15.74 | 40.33 / 42.10 |
| Separate notes | 8.80 / 9.26 | 7.27 / 8.78 |
| Single TSV | 2.01 / 2.20 | 1.95 / 3.49 |

The automatic handoff was still slower with GitFS. Explicit sync was faster. All 30 [failure probes](results/retention/probes.csv) matched the previous outcomes and commit counts. Checks of all 74 handoff and probe remotes, including warmups, verified tips, commit counts, note contents, preferences and `git fsck --full`. The [idle check](results/retention/idle.csv) recorded 30 ms of combined reader and writer CPU for GitFS and 290 ms for the script over 15 seconds each. This is one sample at 10 ms resolution.

## Checkout and fallback checks

- The [mounted history test](../../tests/mount.rs) held a date directory open across a same-day empty commit. With history invalidation removed in a test build, the descriptor still reported the old modification time after sync. With the fix, the descriptor and a fresh stat both returned the new time, and both snapshots were visible.
- A daemon started with `mount -t fuse.gitfs` fetched a peer commit. Through a bind mount, all 1,000 previously cached paths matched immediately after sync across 250 renames, 250 deletions, 250 file-to-directory replacements and 250 same-size edits.
- A mount with `metadata_timeout=2.5,ro` read the same file at 0, 0.5, 1.2, 1.8, 2.2 and 2.7 seconds. Only the first and last reads required a lookup. Repeated reads did not slide the deadline.
- In the [fallback trace](results/retention/fallback.csv), `before` is read-only with caching disabled and `after` is writable with a one-second timeout. Both issued 1,001 READs per scan. In the [signal trace](results/retention/signal.csv), ignoring SIGTERM before launch (`before`) prevented zero-message opens and kept the timeout at one second. Normal launch (`after`) negotiated 30 seconds.
- Injecting a name expiry error into an isolated build delayed sync for **30.016 seconds** before the new directory was readable. A hard inode notification error rejected sync and stopped the read-only mount. Restoring the source produced a byte-identical binary.

## Reproduction and limits

Bastion ran Ubuntu 24.04.2, Linux 6.8.0-60-generic, libfuse 3.14.0, Git 2.43.0 and ext4 on an AMD Ryzen 5 3600 with 12 logical CPUs and 62 GiB visible RAM. Both release builds used rustc 1.91.1 and the same lockfile. The [Rust lab](lab.rs) used rustc 1.75.0. It verified kernel mounts in private namespaces and launched a fresh unprivileged process for each query. The 48 search, listing and trace remotes all started with tree `f41ba2727622914d0e74d49eff0a4f9f7327a06d`. Only the two checkout traces modified it.

These are local bare remotes. The timings exclude GitHub and model inference. The six-reader comparison ran for less than 30 seconds. On longer workloads, refreshes will still occur. Diagnostic runs used separate mounts and some overlapped handoff and recovery tests on the shared machine. Directory entries and file pages can be evicted early under pressure. Direct changes to the backing directory bypass checkout invalidation.

Use the [runner prerequisites](README.md#reproduction-and-limits) and runner revision `c695d7a` with `2.2.0-1~ppa81~ubuntu24.04` installed at `/usr/bin/gitfs`. Run from the repository root on disposable Linux. Omit round zero from timing summaries.

```sh
set -eu
work=$(mktemp -d)
for rev in bce23d4 953b68b; do
    mkdir "$work/$rev"
    git archive "$rev" Cargo.toml Cargo.lock src | tar -xf - -C "$work/$rev"
    cargo build --locked --release --manifest-path "$work/$rev/Cargo.toml" --target-dir "$work/$rev/target"
done
before="$work/bce23d4/target/release/gitfs"
after="$work/953b68b/target/release/gitfs"
for mode in compare reuse trace fresh listing checkout; do
    sudo benchmarks/memory/run "$mode" "$before" "$after" > "$work/$mode.csv"
done
sudo env DELAY_MS=29000 benchmarks/memory/run trace "$before" "$after" > "$work/near-trace.csv"
for mode in trace reuse; do
    sudo env DELAY_MS=30500 benchmarks/memory/run "$mode" "$before" "$after" > "$work/long-$mode.csv"
done
for mode in search handoff flush probes idle; do
    sudo env PATH="$(dirname "$after"):$PATH" benchmarks/memory/run "$mode" > "$work/$mode.csv"
done
```
