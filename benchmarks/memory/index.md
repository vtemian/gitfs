# Searching agent notes through GitFS

On Bastion, an unprivileged agent searched 1,000 separate notes in **1.50 ms** with the optional index. Scanning the same directory took **8.37 ms** through GitFS and **7.51 ms** on a plain Git checkout. The index won all 48 pairs against each scan. A [second run](results/index/index-repeat.csv) reproduced the gain.

This compares an indexed query with reading every file. A [follow-up with the same index on both readers](paired-index.md) measured 1.246 ms on a plain checkout and 1.278 ms through GitFS. Ordinary file access does not automatically use the index.

## What the agent does

Mount a read-only Linux branch with [`search_index=memory/archive`](../../docs/arguments.md#agent-search). An agent can run `gitfs search /memory/archive 'escalate to payments'` or read the directory's `user.gitfs.search.escalate to payments` extended attribute directly. Both return a JSON array of matching filenames. The agent can then open just the notes it needs. No index file enters the Git tree.

In a [separate strace run](results/index/calls.csv), the ordinary warm search opened and closed 1,000 archive files and made 2,000 reads, including EOF checks. The indexed agent made one `getxattr` call and opened zero archive files. Both agents still read their preferences first. The first indexed query reads the backing notes inside GitFS and builds a table of three-byte sequences. A final substring check removes false matches. Queries under three bytes scan the cached text.

## Results

[Raw measurements](results/index/index.csv) include a new unprivileged process for each query, its preference read, the search and output. Values are median / nearest-rank p95 in milliseconds. Queries per second are the reciprocal of the unrounded median, with a single reader. Speedups compare medians.

| Warm query, 48 rounds | Median / p95 | Queries/s | Indexed speedup |
|---|---:|---:|---:|
| GitFS index | 1.50 / 2.16 | 666 | 1.00× |
| GitFS scan, same binary | 8.37 / 11.35 | 120 | 5.57× |
| GitFS scan, previous binary | 8.56 / 10.67 | 117 | 5.70× |
| Plain checkout scan | 7.51 / 8.83 | 133 | 5.00× |
| GitFS, single TSV | 2.10 / 2.89 | 476 | 1.40× |
| Plain checkout, single TSV | 2.04 / 2.68 | 490 | 1.36× |

The second run measured 1.43 / 1.94 ms indexed, 8.40 / 10.73 ms scanning GitFS and 7.42 / 8.75 ms scanning the plain checkout. The index again won all 48 pairs against each scan. The full `gitfs search` CLI ran separately as the host owner in 1.65 / 1.87 ms over 24 rounds. The CLI timing includes startup and JSON validation but excludes the sandbox and preference read.

| State, 12 pairs | GitFS scan | GitFS index | Speedup |
|---|---:|---:|---:|
| First query, including index construction | 52.37 / 56.03 | 14.51 / 19.53 | 3.61× |
| First query after a same-size peer edit | 9.20 / 9.63 | 1.63 / 2.14 | 5.66× |
| Immediate repeat after that edit | 8.19 / 10.38 | 1.39 / 1.70 | 5.91× |

The index won every pair in all three states. Setup, Git transport, synchronization and unmount were outside the timed queries. The first query increased median daemon RSS by 1,536 KiB indexed and 512 KiB for a scan, measured as the difference between two process samples. This is a rough footprint estimate. It excludes kernel caches and can miss transient allocations.

The [initial implementation](results/index/index-full-rebuild.csv) discarded the entire index on a peer edit. It lost all 12 pairs after checkout, taking 12.15 ms against 9.09 ms for scanning. The final implementation marks known changed files and refreshes their text and lookup bits on demand. A new filename, a removed file, a changed type or a failed checkout can still require rebuilding the index. The single-edit result does not cover those cases.

| Other queries, 12 rounds each | Matches | Plain scan | GitFS scan | GitFS index |
|---|---:|---:|---:|---:|
| `case-0724` | 1 | 7.45 / 8.63 | 8.56 / 10.25 | 1.44 / 2.35 |
| `void payment` | 0 | 7.39 / 8.63 | 8.01 / 9.87 | 1.55 / 2.18 |
| `close after retry` | 990 | 7.59 / 9.15 | 8.47 / 10.46 | 1.53 / 2.31 |
| `17` | 20 | 7.39 / 8.54 | 8.31 / 10.59 | 1.66 / 2.26 |

## Controls with search disabled

We repeated the [previous benchmark suite](descriptors.md) on the same host. The unindexed build comparison was mixed. The six-reader default median rose 3.5% initially and 0.4% with reversed arguments. The separate profile and the 1.2-second pause test improved. No reliable improvement to ordinary file scans is claimed. In the reversed CSV the candidate occupies the `before` slot.

| Operation, median / p95 (ms) | Previous | New, index off |
|---|---:|---:|
| [Default, 24 pairs](results/index/compare.csv) | 8.33 / 10.07 | 8.62 / 10.53 |
| [Default, reversed, 24 pairs](results/index/compare-reverse.csv) | 8.30 / 11.37 | 8.34 / 9.49 |
| 10 ms metadata timeout, 24 pairs | 19.95 / 23.98 | 20.11 / 28.45 |
| 10 ms timeout, reversed, 24 pairs | 19.30 / 26.20 | 18.72 / 29.38 |
| [Profile search, 48 pairs](results/index/profile.csv) | 8.52 / 10.15 | 8.47 / 10.13 |
| [First scan, 12 pairs](results/index/fresh.csv) | 55.66 / 64.68 | 56.35 / 61.41 |
| [After 1.2 seconds, 12 pairs](results/index/reuse.csv) | 9.16 / 10.40 | 8.69 / 11.94 |
| [List names after 1.2 seconds, 12 pairs](results/index/listing.csv) | 2.32 / 3.51 | 2.39 / 3.60 |
| Immediate repeat listing, 12 pairs | 1.89 / 3.06 | 2.08 / 2.73 |

[Warm traces](results/index/trace.csv) show zero file OPEN, READ and FLUSH requests on repeat. [Checkout](results/index/checkout.csv) needed one READ for the edited note. The two-reader runs below use the candidate without search indexing and the periodic script, ten measured rounds per engine.

| Operation, median / p95 (ms) | GitFS | Git script |
|---|---:|---:|
| [Separate notes](results/index/search.csv) | 7.94 / 8.24 | 7.32 / 8.68 |
| Two named files | 1.23 / 1.60 | 1.18 / 2.54 |
| Single TSV | 1.95 / 3.07 | 2.10 / 3.13 |
| [Automatic handoff](results/index/handoff.csv) | 1,557.57 / 1,900.13 | 1,021.08 / 1,621.23 |
| [Explicit handoff](results/index/flush.csv) | 12.96 / 15.41 | 41.63 / 45.06 |

## Verification and method

Bastion ran Ubuntu 24.04.2 on an AMD Ryzen 5 3600 with 12 logical CPUs, ext4, Linux 6.8.0-60-generic, libfuse 3.14.0 and Git 2.43.0 on December 17, 2026. Release binaries used rustc 1.91.1. The [lab](index.rs) and [static agent](agent.rs) used rustc 1.75.0. The installed package used as an additional control in `compare` was 2.2.0-1~ppa81~ubuntu24.04. Search requires the development build.

Each agent ran as UID and GID 65534 in a chroot with a read-only bind mount, no Git executable, no control socket and no network. GitFS ran through the Linux kernel on real FUSE mounts. The plain reader had an independent clone maintained by the periodic script. Search tests used 60-second polling on local remotes, automatic handoff used one second and explicit handoff used 60 seconds. Round zero was excluded. The six readers rotated starting positions and reversed direction after each cycle. Fresh readers alternated order on new mounts with warm backing storage. Some runs overlapped independent control or recovery tests. This was a shared machine, so compare within each run.

The seed tree was `f41ba2727622914d0e74d49eff0a4f9f7327a06d`. Each of the 1,000 Markdown files contains a synthetic case ID and decision padded to 1,024 bytes. These short repetitive notes fit entirely in memory. Different file sizes, query distributions, checkout frequency and content can change the results. The index trades RAM and a synchronous first build for fewer per-file operations. The benchmark excludes model inference, GitHub latency and reading matching notes after discovery.

The runner checked exact ordered results for every query, including all ten original matching IDs and the eleventh ID after a same-size peer edit. It compared other queries with a reference calculated from the seed files. A separate `mount -t fuse.gitfs` test checked UID restrictions, two edits before the next query, a deletion and a rename containing a quote. All 93 Linux tests passed, including real mount tests. The final index runs and unindexed controls used 115 scan remotes including the reversed comparison. We verified their starting trees, peer edits where applicable and `git fsck --full`.

All 30 [failure probes](results/index/probes.csv) matched the previous outcomes and commit counts. We checked tips, committed contents, counts and integrity on all 74 handoff and probe remotes. One [15-second idle sample](results/index/idle.csv) measured 40 ms combined reader and writer CPU for GitFS and 270 ms for the script at 10 ms resolution. These controls ran with indexing disabled.

## Reproduction

Use the [Linux runner prerequisites](README.md#reproduction-and-limits) and the benchmark harness in this checkout. The runner leaves each disposable fixture in the temporary directory printed on stderr. The earlier full-rebuild prototype is `978e595`. For the complete comparisons run the following from the repository root.

```sh
set -eu
work=$(mktemp -d)
for rev in aad77c7 978e595 742abb8; do
    mkdir "$work/$rev"
    git archive "$rev" Cargo.toml Cargo.lock src | tar -xf - -C "$work/$rev"
    cargo build --locked --release --manifest-path "$work/$rev/Cargo.toml" --target-dir "$work/$rev/target"
done
before="$work/aad77c7/target/release/gitfs"
after="$work/742abb8/target/release/gitfs"
run=benchmarks/memory/run
sudo "$run" index "$before" "$work/978e595/target/release/gitfs" >"$work/index-full-rebuild.csv"
sudo "$run" index "$before" "$after" >"$work/index.csv"
sudo "$run" index "$before" "$after" >"$work/index-repeat.csv"
for mode in compare profile fresh trace checkout reuse listing; do
    sudo "$run" "$mode" "$before" "$after" >"$work/$mode.csv"
done
sudo "$run" compare "$after" "$before" >"$work/compare-reverse.csv"
for mode in search handoff flush probes idle; do
    sudo env PATH="$(dirname "$after"):$PATH" "$run" "$mode" >"$work/$mode.csv"
done
```

For syscall counts, warm the archive once for each mode and trace the agent with `strace -f -qq -yy -e trace=openat,read,close,getxattr` inside the mount namespace. Count only operations on `/memory/archive/case-*` and search attribute reads on `/memory/archive`. Traced runs are excluded from timings.
