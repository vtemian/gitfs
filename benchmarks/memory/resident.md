# Long-lived agent search on Bastion

In the [earlier comparison](paired-index.md), a long-lived agent spent 39.6% more time per query with GitFS than with the same Rust index on a plain checkout. The new comparison reproduced a **40.3% gap**. Keeping the directory open and sizing the reply buffer from recent answers reduced it to **18.2%**. The client still asks GitFS for every answer.

## Main comparison

These are pooled results from the [first profile](results/resident/profile.csv) and [reverse-order profile](results/resident/profile-reverse.csv) on December 17, 2026. Each observation is the mean time per request in a batch of 100 queries from a running agent. The table shows median / nearest-rank p95 of those batch means in **microseconds per query**. Rates are the reciprocal of the unrounded median for one serial reader.

| Repeated ten-hit query, 72 pairs | Median / p95 (µs) | Queries/s | Over plain Git |
|---|---:|---:|---:|
| Plain checkout, connected Unix socket | 11.574 / 19.808 | 86,402 | — |
| Previous GitFS, path and 64 KiB | 16.238 / 22.172 | 61,583 | +40.3% |
| New GitFS, same path and 64 KiB | 16.681 / 23.186 | 59,948 | +44.1% |
| New GitFS, path and 4 KiB | 15.097 / 19.361 | 66,237 | +30.4% |
| New GitFS, open directory and 64 KiB | 15.771 / 21.101 | 63,409 | +36.3% |
| New GitFS, open directory and adaptive buffer | **13.684 / 19.430** | **73,076** | **+18.2%** |

The new reader took **15.7% less time** than the old reader and won 63 of 72 pairs. It removed about 55% of the previous absolute difference. Its median still exceeds the socket by 2.11 µs. The original path-based interface on the new binary was 2.7% slower than the previous binary in this test. Existing callers must adopt the new reader or use [`gitfs search --stdin`](../../docs/arguments.md#agent-search) to get the measured benefit.

## What changed

The previous agent asked the kernel for 65,536 bytes on each `getxattr` call. The ten-hit JSON answer is 151 bytes. An [initial size sweep](results/resident/sizes.csv) on the old binary measured 18.15 µs by path with a 64 KiB buffer, 15.50 µs by path with 4 KiB, 14.49 µs by descriptor with 4 KiB and 14.32 µs by descriptor with 256 bytes. This diagnostic checked lengths and used 36 batches per variant. The main comparison above checked the full answers.

The [reader](../../src/search/reader.rs) opens the directory once and calls `fgetxattr` on its descriptor. It starts at 4 KiB and retries an undersized response once at 64 KiB. It uses the largest rounded size needed over the last eight answers, with a 4 KiB minimum. The daemon also borrows the callback path instead of allocating a copy. Both transports use the same search algorithm. No result or query cache was added.

The [first prototype](results/resident/prototype.csv) shrank the buffer immediately after each small answer. Alternating ten and 990 matches caused a second request for every large reply. Median time rose from 33.00 to 53.32 µs. With the eight-answer window, a separate syscall trace on the final CLI found only two retries across 32 queries. One was for the first large answer and the other followed ten consecutive misses. All 32 JSON arrays matched the expected names.

| Other workloads | Pairs | Plain Git (µs) | Previous GitFS (µs) | Optimized GitFS (µs) | Faster than previous |
|---|---:|---:|---:|---:|---:|
| 100 distinct one-hit queries | 72 | 11.535 / 19.806 | 16.057 / 21.184 | 13.199 / 18.300 | 62/72 |
| 990 hits per query | 20 | 47.818 / 68.529 | 51.968 / 83.592 | 48.456 / 80.426 | 13/20 |
| Alternate ten and 990 hits | 20 | 28.818 / 34.913 | 33.744 / 43.125 | 31.965 / 44.069 | 10/20 |

The alternating workload had a slightly worse p95 and split its pairs evenly. Large replies can still require an extra request after a run of smaller ones. The fixed 4 KiB control was omitted for responses larger than 4 KiB. The remaining gap includes kernel and daemon dispatch, scheduling, copying and differences between socket and filesystem access. These tests do not isolate a single kernel operation.

## Using the CLI

The separate [CLI test](results/resident/stream.csv) ran against the same seed through `mount -t fuse.gitfs`. It alternated between a new process per query and one running `gitfs search --stdin` process. The parent sent a line, waited for the JSON answer and verified its contents before continuing. These numbers include CLI serialization, validation and pipe I/O. They are separate from the static agent's direct syscall measurements.

| CLI mode, 24 batches of 20 | Median / p95 per query (µs) |
|---|---:|
| Start a process for each query | 3,067.43 / 3,691.01 |
| Keep one process open | 45.12 / 239.07 |

## Broader rerun and limitations

The [unchanged baseline](results/resident/baseline.csv) initially measured 11.18 µs on plain Git and 16.78 µs on GitFS. In the later [paired](results/resident/paired.csv) and [reversed](results/resident/paired-reverse.csv) runs the shared machine was busier. Their pooled resident medians were 16.05 µs and 16.57 µs. GitFS won only 24/48 pairs and had a worse p95 (35.99 versus 24.64 µs). Use the main comparison for the effect of this change because it interleaved old and new readers with the socket control.

The remaining paired tests use fresh agents and the original path interface. Each row gives median / p95 in milliseconds. Explicit sync includes the local Git transport and index invalidation. The query after sync also includes refreshing the changed note or rebuilding after a rename.

| Operation | Pairs | Plain Git + index | GitFS + index |
|---|---:|---:|---:|
| Fresh index construction and search | 24 | 15.71 / 24.90 | 18.89 / 23.25 |
| Warm ten-hit query, new process | 96 | 2.01 / 3.72 | 2.10 / 3.64 |
| First search after edit | 24 | 1.89 / 3.60 | 2.31 / 4.06 |
| First search after rename | 24 | 13.54 / 16.94 | 16.02 / 21.92 |
| Explicit sync after edit + query | 24 | 51.38 / 67.52 | 21.54 / 31.46 |
| Explicit sync after rename + query | 24 | 55.24 / 67.46 | 31.67 / 40.33 |

The paired setup and Git sync procedures are described in the [same-index report](paired-index.md). The median RSS increase for building either index was 1,536 KiB. The fixture uses 1,000 padded 1 KiB Markdown notes, one reader, local bare remotes, and a 60-second polling interval. The tests exclude model inference and reading the matching notes. The profile measures sequential access on warm indexes. It cannot predict concurrent throughput or remote network latency.

## Verification and reproduction

Bastion ran Ubuntu 24.04.2, Linux 6.8.0-60-generic, libfuse 3.14.0, Git 2.43.0 and ext4 on an AMD Ryzen 5 3600 with 12 logical CPUs. GitFS and the index companion used rustc 1.91.1 release builds. The static agent and lab used rustc 1.75.0. The agent ran as UID/GID 65534 inside a chroot with a read-only bind mount. The control accessed the same index on a plain checkout through a persistent Unix socket. The GitFS mounts used kernel FUSE. We verified all 47 disposable bare repositories, including the seed tree, changed notes and renames where applicable. All 94 Linux tests passed, including repeated searches across peer edits and renames, oversize replies and CRLF input.

[The profile](index/paired.rs) rotates the starting reader and direction. Round zero is excluded. Each batch builds and primes its requests outside the timer. The agent checks every reply during measurement. The lab checks the primed answers against the expected filenames. The static agent compiles the production buffer and descriptor code directly. The second pass reverses the order of the reader list.

Use the [Linux lab prerequisites](README.md#reproduction-and-limits) and a checkout containing this harness. Keep the two build targets separate.

```sh
set -eu
work=$(mktemp -d)
mkdir "$work/old"
git archive e70e859 Cargo.toml Cargo.lock src | tar -xf - -C "$work/old"
cargo build --locked --release --manifest-path "$work/old/Cargo.toml" --target-dir "$work/old/target"
export CARGO_TARGET_DIR="$work/new"
cargo build --locked --release
benchmarks/memory/build-index-host
before="$work/old/target/release/gitfs"
after="$work/new/release/gitfs"
helper="$work/new/release/git-index-host"
run=benchmarks/memory/run
sudo "$run" resident "$before" "$after" "$helper" >"$work/profile.csv"
sudo env INDEX_REVERSE=1 "$run" resident "$before" "$after" "$helper" >"$work/profile-reverse.csv"
sudo "$run" paired-index "$after" "$helper" >"$work/paired.csv"
sudo env INDEX_REVERSE=1 "$run" paired-index "$after" "$helper" >"$work/paired-reverse.csv"
python3 benchmarks/memory/index/resident.py "$work/profile.csv" "$work/profile-reverse.csv"
python3 benchmarks/memory/index/summarize.py "$work/paired.csv" "$work/paired-reverse.csv"
```

The [resident summary](index/resident.py) also reads the archived profiles by default. To reproduce the CLI timings, compile [stream.rs](index/stream.rs) with `rustc -O --edition 2021` and pass the new GitFS binary and the indexed `current/memory/archive` directory of an unchanged lab seed. The exploratory baseline used the runner at `e70e859` before the resident measurement switched to the new reader.
