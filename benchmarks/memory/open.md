# Skipping FUSE OPEN requests on Linux

On Bastion, the median time to search 1,000 small files fell from **39.22 to 9.85 ms** compared with the [page reuse build](pages.md). Plain Git took **7.41 ms**. The first search on a fresh mount took **72.37 ms**, so the warm result is a poor estimate for a process that mounts once for a single search.

## Separate first reads from repeat reads

The [fresh-mount test](results/open/fresh.csv) used a new kernel FUSE mount for each scan. It excluded setup and teardown. The underlying OS file cache stayed warm. The [reuse test](results/open/reuse.csv) kept both mounts alive, waited 1.2 seconds to expire metadata, then ran two scans per build. Both tests alternated build order, excluded one warmup per reader and measured 12 rounds. The new build won all 12 pairs in each row. At this sample size nearest-rank p95 is the maximum.

| Scan | Previous median / p95 (ms) | New median / p95 (ms) | Median saved |
|---|---:|---:|---:|
| First on fresh mount | 91.15 / 108.56 | 72.37 / 86.45 | 20.6% |
| After metadata expiry | 73.62 / 93.96 | 44.25 / 63.67 | 39.9% |
| Immediate repeat | 35.70 / 40.76 | 9.58 / 17.75 | 73.2% |

### Kernel requests

A [separate debug run](results/open/trace.csv) counted requests on actual mounts. Each scan opens a preference file and 1,000 notes. The agent still calls the same filesystem APIs.

| Scan | OPEN before → after | READ before → after | LOOKUP both | FLUSH before → after |
|---|---:|---:|---:|---:|
| First | 1,001 → 1 | 1,001 → 1,001 | 1,003 | 0 → 1 |
| Immediate repeat | 1,001 → 0 | 0 → 0 | 1 | 0 → 0 |
| After metadata expiry | 1,001 → 0 | 0 → 0 | 1,003 | 0 → 0 |

Across the three scans, [request totals](results/open/requests.csv) fell from 3,003 OPEN and 3,003 RELEASE to one OPEN and zero RELEASE. The totals count exact opcode names in each reader's debug log after unmount so delayed RELEASE requests are included.

Linux supports [zero-message opens](https://github.com/libfuse/libfuse/blob/fuse-3.14.0/include/fuse_common.h#L290-L301). GitFS answers the first OPEN with `ENOSYS` when the mount qualifies. Linux then [keeps pages and skips subsequent OPEN and RELEASE requests](https://github.com/torvalds/linux/blob/v6.8/fs/fuse/file.c#L101-L151). The first FLUSH separately disables future flush calls on this read-only mount. GitFS now opens the backing file or loads a snapshot when a page is missing. It retains at most one reader across requests to avoid decoding a large historical blob for every chunk. Checkout drops that reader before modifying the working tree.

## Six-reader comparison

The [main run](results/open/compare.csv) included the installed Ubuntu package and a plain checkout. The runner rotated the starting reader, reversed direction every six rounds and alternated the order of the separate-file and TSV searches. Each reader had one excluded warmup and 24 measured rounds. Nearest-rank p95 is the 23rd sorted value. Throughput uses unrounded medians. The last two columns show median times for retrieving two named files and searching one TSV containing the same records.

| Reader | Scan median (ms) | Scan p95 (ms) | Notes/s | Named pair (ms) | TSV (ms) |
|---|---:|---:|---:|---:|---:|
| Plain checkout | 7.41 | 9.04 | 134,998 | 1.48 | 2.19 |
| Installed GitFS 2.2.0 | 315.08 | 368.66 | 3,174 | 1.88 | 3.10 |
| Previous, default | 39.22 | 75.78 | 25,497 | 1.61 | 2.56 |
| Zero-message opens, default | 9.85 | 52.07 | 101,523 | 1.43 | 2.23 |
| Previous, 10 ms | 68.61 | 87.67 | 14,576 | 1.71 | 2.33 |
| Zero-message opens, 10 ms | 42.35 | 56.52 | 23,614 | 1.70 | 2.40 |

The default won 20 of 24 pairs and saved 74.9% at the median. The 10 ms setting won all 24 and saved 38.3%. The 10 ms TSV median regressed by 0.07 ms. The default TSV p95 increased from 3.58 to 3.72 ms.

The default's large spread matters. Fourteen scans finished in 8–11 ms and ten took 34–59 ms. Other readers can consume the one-second metadata lifetime between scans. The separate expiry and repeat tests above control that interval. Bastion is shared and the unchanged package and plain Git both ran faster than in the previous session. Compare revisions within a run.

## Correctness and recovery

Each scan checked 1,024,000 bytes and all ten matching IDs. The [live tests](../../tests/mount.rs) exercised unaligned and multi-request reads, read-only fsync, a descriptor held across checkout, same-size replacements and historical reads of both regular and Git LFS files.

One parallel test run hit a busy mount during LFS teardown after the content checks passed. Both replacement tests passed five isolated reruns. All 65 unit tests and 16 CLI and mount tests passed in a serial run and three subsequent parallel runs.

The daemon mounted via `mount -t fuse.gitfs` synchronized an external commit. Through a bind mount, all 1,000 warmed paths matched immediately after `sync --wait` across 250 renames, 250 deletions, 250 file-to-directory replacements and 250 same-size edits. Traces with `ro,metadata_timeout=0`, `rw,metadata_timeout=1` and an ignored SIGTERM each retained 1,001 OPEN calls per scan.

A disposable build injected an I/O failure into inode notification handling. The worker failed `sync --wait` with a remount message and stopped the read-only mount. Linux cannot resume per-file OPEN after the handshake, so metadata expiry alone would leave cached bytes at risk. See [mount behavior and opt-out](../../docs/arguments.md#kernel-cache-behavior).

## Agent memory suite

These two-reader runs used ten measured rounds after one warmup. Each row shows median / p95 in milliseconds. Handoff ends when the reader sees the new note.

| Operation | New GitFS | Git script |
|---|---:|---:|
| [Automatic handoff](results/open/handoff.csv) | 1,568.92 / 1,892.82 | 1,018.37 / 1,636.05 |
| [Explicit handoff](results/open/flush.csv) | 12.80 / 13.32 | 40.85 / 42.29 |
| [Separate notes](results/open/search.csv) | 9.13 / 10.19 | 7.32 / 7.87 |
| [Single TSV](results/open/search.csv) | 2.09 / 2.48 | 2.05 / 2.60 |

All 30 [failure probes](results/open/probes.csv) matched the previous outcomes and commit counts. Direct checks of all 74 handoff and probe remotes, including warmups, verified branch tips, commit counts, note contents, preferences and `git fsck --full`. A single [idle sample](results/open/idle.csv) recorded 30 ms of combined reader and writer CPU for GitFS and 290 ms for the script over 15 seconds per pair at 10 ms resolution.

## Reproduce

December 17, 2026 on Bastion, Ubuntu 24.04, AMD Ryzen 5 3600, Linux 6.8.0-60-generic, libfuse 3.14.0, Git 2.43.0. The installed package was `2.2.0-1~ppa81~ubuntu24.04`. Both release builds used rustc 1.91.1 and the same lockfile. The [Rust lab](lab.rs) used rustc 1.75.0. Each query ran in a fresh unprivileged process. The [fixture](README.md#reproduction-and-limits) uses private namespaces and local bare Git remotes. Timings exclude GitHub and model inference.

Run from the repo root with the runner from `d769955` or later on a disposable Linux host with the runner prerequisites and the 2.2.0 package installed at `/usr/bin/gitfs`.

```sh
set -eu
work=$(mktemp -d)
for rev in 4030047 370db49; do
    mkdir "$work/$rev"
    git archive "$rev" Cargo.toml Cargo.lock src | tar -xf - -C "$work/$rev"
    cargo build --locked --release --manifest-path "$work/$rev/Cargo.toml" --target-dir "$work/$rev/target"
done
before="$work/4030047/target/release/gitfs"
after="$work/370db49/target/release/gitfs"
for mode in compare reuse trace fresh; do
    sudo benchmarks/memory/run "$mode" "$before" "$after" > "$work/$mode.csv"
done
for mode in search handoff flush probes idle; do
    sudo env PATH="$(dirname "$after"):$PATH" benchmarks/memory/run "$mode" > "$work/$mode.csv"
done
```
