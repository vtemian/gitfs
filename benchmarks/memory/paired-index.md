# GitFS and plain Git with the same search index

**The index explains the earlier 5× search gain.** With identical indexing, a warm query across 1,000 notes took **1.246 ms on plain Git and 1.278 ms on GitFS**. That is a 32 µs difference, or 2.6% more time through GitFS. The plain checkout required a separate persistent index process. GitFS provided the query interface through the mounted directory.

GitFS was faster when the task included an explicit sync. After a peer edit, the median time for sync plus the first correct query was **15.37 ms with GitFS versus 39.13 ms with the Git script**. These measurements used a local remote. The choice of Git client and synchronization procedure matters here.

The [long-lived reader follow-up](resident.md) measures the newer descriptor-based client. The results here used path-based requests and the runner at `e70e859`.

## Query latency

The [first run](results/paired-index/paired.csv) and [reverse-order run](results/paired-index/reverse.csv) alternated the reader that went first. Values below pool the measured rounds from both. Times are median / nearest-rank p95 in milliseconds. Each query started a fresh sandboxed agent. The last column counts pairs with a lower GitFS time.

| Query | Matches | Plain Git + index | GitFS + index | GitFS wins |
|---|---:|---:|---:|---:|
| `escalate to payments` | 10 | 1.246 / 1.583 | 1.278 / 1.537 | 34/96 |
| `case-0724` | 1 | 1.234 / 1.523 | 1.263 / 1.655 | 29/96 |
| `void payment` | 0 | 1.246 / 1.614 | 1.264 / 1.907 | 34/96 |
| `17` | 20 | 1.338 / 1.680 | 1.377 / 1.806 | 31/96 |
| `close after retry` | 990 | 1.319 / 1.703 | 1.341 / 1.765 | 40/96 |

The ten-hit query had median times of 1.232 and 1.246 ms in the first run, then 1.258 and 1.289 ms in the second, plain Git first in both comparisons. The pooled medians correspond to 803 and 782 sequential queries/s. GitFS had a slightly lower p95 on that query and a higher p95 on the other four.

### Keeping the agent alive

Each agent queried once to prime the connection, then issued 100 identical ten-hit requests and checked every response byte for byte. The timer covered those 100 requests, excluding process startup, the initial preference read, socket connection and printing. Each observation is a batch mean per query. The percentiles describe 48 batch means for each engine.

| Interface | Median / p95 per query (µs) | Approx. queries/s |
|---|---:|---:|
| Plain checkout, connected Unix socket | 11.454 / 14.818 | 87,300 |
| GitFS, directory extended attribute | 15.990 / 19.546 | 62,500 |

The GitFS query took 4.54 µs more at the median (+39.6%) and won 2/48 pairs. This measures the complete request paths including serialization, scheduling, pathname handling and result checks. It does not isolate a kernel cost. An index embedded directly in the agent could avoid interprocess communication altogether. We did not time that design.

## Building and updating the index

Each pair used new independent readers of a shared bare repository. The first query included building the index with warm backing storage. Next, a peer changed one file without changing its size, adding an eleventh hit. It then renamed that file, forcing both readers to rebuild their indexes. The first two columns exclude synchronization. Each row has 24 pairs.

| Query state | Plain Git + index (ms) | GitFS + index (ms) | GitFS wins |
|---|---:|---:|---:|
| First query | 14.154 / 19.531 | 14.814 / 20.433 | 5/24 |
| First after one edit | 1.460 / 1.994 | 1.652 / 1.921 | 5/24 |
| Immediate repeat | 1.355 / 2.384 | 1.351 / 2.040 | 13/24 |
| First after rename | 11.122 / 12.949 | 11.952 / 20.697 | 4/24 |
| Immediate repeat | 1.456 / 1.898 | 1.600 / 2.521 | 7/24 |

The median RSS increase across the first query was 1,536 KiB for each index process. This difference between two process samples excludes the periodic shell loop, baseline process memory, kernel caches and transient peaks.

### Explicit sync and search

The plain host ran the [periodic script](periodic.sh) once for an immediate `git pull --ff-only`, then notified the index process and waited for it to diff the trees and mark affected entries. GitFS ran `gitfs sync --wait`, including its own change tracking. The combined values sum sync and first query **within each round** before computing the median and p95. The timing excludes the peer's commit and push, reader setup, background polling delay and verification.

| Stage | Plain Git + index (ms) | GitFS + index (ms) | GitFS wins |
|---|---:|---:|---:|
| Sync edit | 37.734 / 42.749 | 13.625 / 20.683 | 24/24 |
| Sync edit + search | 39.134 / 44.216 | 15.372 / 22.473 | 24/24 |
| Sync rename | 34.165 / 38.845 | 11.746 / 16.606 | 24/24 |
| Sync rename + search | 45.379 / 49.820 | 24.017 / 32.612 | 23/24 |

The sync result applies to this shell script and local Git transport. A host that embeds a Git library or a repository reached over a network can have different costs.

## Scan controls

We repeated the [previous six-reader benchmark](index.md) with both the [original harness](results/paired-index/control.csv) and [updated agent](results/paired-index/updated.csv). These are separate runs with 48 measured rounds each. The new agent uses the same response buffer handling for both indexed transports. Only the paired runs above give the plain checkout a persistent index.

| Warm ten-hit query, median / p95 (ms) | Original harness | Updated harness |
|---|---:|---:|
| Plain checkout scan | 7.541 / 9.094 | 7.373 / 8.975 |
| GitFS scan | 8.256 / 10.973 | 8.472 / 10.567 |
| GitFS indexed query | 1.399 / 2.376 | 1.409 / 2.339 |
| Plain checkout, single TSV | 2.038 / 3.140 | 2.040 / 3.324 |
| GitFS, single TSV | 2.079 / 3.177 | 2.103 / 3.104 |

## Method and verification

Bastion ran Ubuntu 24.04.2, Linux 6.8.0-60-generic, ext4, libfuse 3.14.0 and Git 2.43.0 on an AMD Ryzen 5 3600 with 12 logical CPUs on December 17, 2026. GitFS and the [benchmark companion](index_host.rs) were release builds with rustc 1.91.1, the same Cargo.lock and the same [Rust index](../../src/search.rs), including the LFS checks, incremental refresh and JSON encoder. The static [agent](agent.rs) and [lab](index/paired.rs) used rustc 1.75.0. No production code changed for this comparison.

Each reader had its own checkout of the same commit, a read-only bind mount and a separate chroot. The agent ran as UID and GID 65534 without Git, credentials, repository metadata or network access. The GitFS reader used a real kernel FUSE mount and one `getxattr` per query. The companion served the plain checkout through a query-only Unix socket. It accepted pull notifications over a separate pipe from the lab. Queries and updates were serialized. The companion is a single-reader benchmark fixture and depends on the lab to announce completed pulls. It does not implement a general filesystem watcher or a production service.

The seed tree `f41ba2727622914d0e74d49eff0a4f9f7327a06d` holds 1,000 synthetic Markdown notes padded to 1,024 bytes each. Both indexes fit in memory. Every fresh agent read its preferences, searched and returned the exact expected ordered filenames. The timer included process startup, socket connection where applicable and capturing the output. The host verified the output after timing. Round zero was excluded. Warm queries rotated among five workloads. Each edit and rename trial finished within the 60-second polling interval.

Across both paired runs and both controls, we verified the tip and clean state of each reader checkout, the changed contents and rename where applicable, the starting tree and `git fsck --full` on all 92 bare remotes. All 93 Linux tests passed. The host was shared. These results cover one reader at a time, short synthetic notes and local repositories. They exclude model inference and retrieving the matching notes after discovery.

## Reproduce

Use the [Linux lab prerequisites](README.md#reproduction-and-limits) with a checkout containing the paired harness. The helper builds against the same source tree as GitFS. The control comparison additionally needs a binary built from `aad77c7`, the last revision before indexing. Keep that binary in a separate target directory.

```sh
set -eu
work=$(mktemp -d)
export CARGO_TARGET_DIR="$work/target"
cargo build --release --locked
benchmarks/memory/build-index-host
runner=benchmarks/memory/run
gitfs="$CARGO_TARGET_DIR/release/gitfs"
helper="$CARGO_TARGET_DIR/release/git-index-host"
sudo "$runner" paired-index "$gitfs" "$helper" >"$work/paired.csv"
sudo env INDEX_REVERSE=1 "$runner" paired-index "$gitfs" "$helper" >"$work/reverse.csv"
python3 benchmarks/memory/index/summarize.py "$work/paired.csv" "$work/reverse.csv"

mkdir "$work/old"
git archive aad77c7 Cargo.toml Cargo.lock src | tar -xf - -C "$work/old"
cargo build --locked --release --manifest-path "$work/old/Cargo.toml" --target-dir "$work/old/target"
sudo "$runner" index "$work/old/target/release/gitfs" "$gitfs" >"$work/updated.csv"
```

Running the [summary script](index/summarize.py) without arguments checks the two archived paired CSVs. The original control used the runner at `4126280` with the same two GitFS binaries.
