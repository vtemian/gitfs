# Where the small-file search time goes

The [previous run](retention.md) showed a 22.5% gap between GitFS and a plain checkout. On the same shared Bastion host on December 17, 2026, the gap reproduced at **19.5%** with the same code. Reusing sorted directory names reduced it to **10.0%** in the [same six-reader benchmark](results/names/compare.csv). A separate profiling run showed a smaller improvement.

## Searching 1,000 separate notes

The six readers took turns for 24 measured rounds. Each reader searched 1,024,000 bytes for the same ten IDs. Median latency fell **8.0%**, and the new build won 19 of 24 pairs. Throughput uses unrounded medians. The last two columns show median time to retrieve two named files and search one TSV with the same records.

| Reader | Scan median / p95 (ms) | Notes/s | Named pair (ms) | TSV (ms) |
|---|---:|---:|---:|---:|
| Plain checkout | 7.58 / 9.35 | 131,883 | 1.45 | 2.07 |
| GitFS 2.2.0 | 265.33 / 317.61 | 3,769 | 1.72 | 3.11 |
| Previous default | 9.06 / 10.85 | 110,333 | 1.51 | 2.21 |
| New default | 8.34 / 10.66 | 119,933 | 1.47 | 2.19 |
| Previous, 10 ms | 26.48 / 37.66 | 37,771 | 1.61 | 2.33 |
| New, 10 ms | 25.30 / 35.10 | 39,532 | 1.50 | 2.22 |

## Separating directory work from file access

The [profile](results/names/profile.csv) used three readers and 48 measured rounds. Each round ran the original search in one process and a diagnostic in another, alternating their order. The original search interleaves directory iteration with reads. The diagnostic collects paths first, then reads them in enumeration order. Its internal timers exclude process startup, the preference read and filename validation.

| Median per 1,000 notes (ms) | Plain checkout | Previous | New |
|---|---:|---:|---:|
| Original end-to-end search | 7.55 | 9.15 | 8.84 |
| Enumerate paths | 0.51 | 1.17 | 0.49 |
| Read and search collected paths | 5.34 | 6.37 | 6.40 |

Directory enumeration was **57.8% faster** and won all 48 pairs. The end-to-end median fell 3.4% in this run and won 31 pairs, leaving a 17.0% gap to the plain checkout. Its p95 went from 12.92 to 11.02 ms. The two workloads have different scheduling and cache conditions. The 10.0% figure applies specifically to the six-reader run.

The diagnostic then used a separate pass in identical sorted order. It timed four operations per file, checked each size and compared every byte with the fixture. The read used one fixed 1 KiB buffer. These medians of per-pass totals include clock overhead. They cannot be added to reconstruct the original search.

| Operation across 1,000 files (ms) | Plain checkout | Previous | New |
|---|---:|---:|---:|
| Open | 2.22 | 2.52 | 2.58 |
| Stat the open descriptor | 1.15 | 1.18 | 1.19 |
| Read exactly 1 KiB | 0.81 | 0.74 | 0.75 |
| Close | 0.62 | 1.18 | 1.20 |

Opening and closing the descriptors accounted for most of the remaining difference in this pass. The [FUSE trace](results/names/trace.csv) recorded zero OPEN, READ and FLUSH requests on warm scans. Linux still [allocates and frees per-open FUSE state](https://github.com/torvalds/linux/blob/v6.8/fs/fuse/file.c#L53-L156) with zero-message opens. The measurements locate the cost at the system call boundary. They do not isolate the cost of each kernel function.

## What changed

Previously GitFS walked the backing directory, filtered and sorted names, and prepared them for libfuse again on each warm scan. The [new cache](../../src/fs/directory.rs) shares sorted, NUL-terminated names between read-only working-directory scans and serves explicit offsets even on warm pages. The [cache limits](../../docs/arguments.md#kernel-cache-behavior) are 256 directories and a 4 MiB budget for path and name storage. Metadata refresh still uses the original deadline. Already open enumerations keep their own references. Checkout evicts affected listings even if integration fails after changing the working tree.

- The number of directory requests stayed at one READDIRPLUS and 11 READDIR calls per warm scan. A prototype setting only the libfuse cache flag also left those counts unchanged. In [libfuse 3.14's high-level open-directory path](https://github.com/libfuse/libfuse/blob/fuse-3.14.0/lib/fuse.c#L3134-L3170), the callback receives a separate file-info structure.
- A [daemon syscall trace](results/names/syscalls.csv) counted `getdents64` calls against the backing archive. Both builds needed two on the first scan. The previous build needed two on each repeat, and the new build needed zero. With [a one-second override](results/names/syscalls-ttl.csv), the new build needed two again after 1.2 seconds and zero immediately afterward.
- The [checkout trace](results/names/checkout.csv) found the eleventh matching ID immediately after a same-size peer edit and `sync --wait`. Both versions issued exactly one READ. The [mounted test](../../tests/mount.rs) checked an active enumeration across checkout, a fresh listing and changes to a file on a later page.

## Cache timing controls

Times are median / p95 in milliseconds. Fresh scans used a new kernel mount each time, excluding setup and teardown. Paired trials alternated build order. The listing checked all 1,000 names including their sort order in the agent.

| Workload | Previous | New | New wins |
|---|---:|---:|---:|
| [Fresh FUSE mount](results/names/fresh.csv) | 57.93 / 69.68 | 57.12 / 60.69 | 8/12 |
| [After 1.2 s](results/names/reuse.csv) | 10.68 / 13.93 | 9.16 / 11.95 | 8/12 |
| Immediate repeat | 10.08 / 13.33 | 8.38 / 11.95 | 8/12 |
| [List names after 1.2 s](results/names/listing.csv) | 3.44 / 4.57 | 2.72 / 3.93 | 9/12 |
| Repeat listing | 2.51 / 4.34 | 2.37 / 3.21 | 10/12 |
| [After 30.5 s](results/names/long-reuse.csv) | 32.71 / 48.92 | 31.68 / 47.87 | 3/4 |
| Immediate repeat after the long wait | 12.03 / 39.86 | 14.14 / 19.04 | 3/4 |

The repeat median after the long wait regressed by 17.5% despite winning three pairs. This small sample had a large spread while host load rose and other checks ran. Both builds refreshed metadata in [44 READDIRPLUS requests](results/names/long-trace.csv) after 30.5 seconds.

## Agent memory and correctness

These are ten measured rounds per engine after one warmup, with median / p95 times in milliseconds. The two-reader run compares the candidate with the periodic Git script. Handoff ends when the reader sees the new note.

| Operation | GitFS | Git script |
|---|---:|---:|
| [Automatic handoff](results/names/handoff.csv) | 1,553.25 / 1,838.92 | 1,028.01 / 1,646.82 |
| [Explicit handoff](results/names/flush.csv) | 18.37 / 22.19 | 71.32 / 107.60 |
| [Separate notes](results/names/search.csv) | 7.90 / 8.84 | 7.48 / 8.17 |
| Single TSV | 2.08 / 3.19 | 2.25 / 3.18 |

A daemon mounted via `mount -t fuse.gitfs` synchronized a peer edit. A bind-mounted reader then saw all 1,000 previously cached entries correctly after 250 renames, 250 deletions, 250 file-to-directory changes and 250 same-size edits. All 86 Linux tests passed in one serial and five parallel runs. The [disabled-cache and writable controls](results/names/fallback.csv) each issued 1,001 READs per search. The [signal-handler control](results/names/signal.csv) kept the one-second fallback and issued 1,001 OPENs per scan.

All 30 [failure probes](results/names/probes.csv) matched the previous outcomes and commit counts. Direct checks of all 74 handoff and probe remotes verified tips, commit counts, note contents, preferences and `git fsck --full`. A single [idle sample](results/names/idle.csv) recorded 20 ms of combined reader and writer CPU for GitFS and 290 ms for the script over 15 seconds per pair at 10 ms resolution.

In isolated fault builds, a hard inode notification error rejected sync and stopped the read-only mount. A failed name expiry delayed sync for 30.028 seconds before a file-to-directory replacement was readable. Restoring the original source produced a byte-identical candidate binary.

## Reproduction and limits

Bastion ran Ubuntu 24.04.2, Linux 6.8.0-60-generic, libfuse 3.14.0, Git 2.43.0 and ext4 on an AMD Ryzen 5 3600 with 12 logical CPUs. Both release builds used rustc 1.91.1. The [Rust lab](lab.rs) and [agent](agent.rs) used rustc 1.75.0. All 49 scan, listing and trace repositories started with the same tree, `f41ba2727622914d0e74d49eff0a4f9f7327a06d`, verified against their local bare remotes. The experiment excludes GitHub and model inference. A fresh unprivileged process ran each query in a private mount and network namespace with warm backing storage.

Round zero was excluded. The profile also primed each reader once before round zero. The six-reader and three-reader runs rotated the starting reader and reversed direction after each full cycle. Nearest-rank p95 is the slowest sample when there are fewer than 20 rounds. Compare rows within each run. The 30.5-second trials overlapped handoff, diagnostic and recovery checks. Timings are subject to scheduling and cache pressure on this shared host.

Use the [runner prerequisites](README.md#reproduction-and-limits) with the harness at `e72afbb` and package `2.2.0-1~ppa81~ubuntu24.04` installed at `/usr/bin/gitfs`. From the repository root on disposable Linux, run the following.

```sh
set -eu
work=$(mktemp -d)
for rev in 033faf7 e72afbb; do
    mkdir "$work/$rev"
    git archive "$rev" Cargo.toml Cargo.lock src | tar -xf - -C "$work/$rev"
    cargo build --locked --release --manifest-path "$work/$rev/Cargo.toml" --target-dir "$work/$rev/target"
done
before="$work/033faf7/target/release/gitfs"
after="$work/e72afbb/target/release/gitfs"
for mode in compare profile reuse trace fresh listing checkout; do
    sudo benchmarks/memory/run "$mode" "$before" "$after" > "$work/$mode.csv"
done
for mode in trace reuse; do
    sudo env DELAY_MS=30500 benchmarks/memory/run "$mode" "$before" "$after" > "$work/long-$mode.csv"
done
for mode in search handoff flush probes idle; do
    sudo env PATH="$(dirname "$after"):$PATH" benchmarks/memory/run "$mode" > "$work/$mode.csv"
done
```

For the separate syscall check, run the daemon under `strace -f -qq -yy -e trace=getdents64` and count calls whose descriptor points to the backing `memory/archive` directory. Run the same verified search three times. For the one-second control, set `metadata_timeout=1`, wait 1.2 seconds between the second and third scans and run a fourth immediately afterward. Traced timings were excluded.
