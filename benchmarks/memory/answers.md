# Repeated and distinct searches on Bastion

The default Linux mount now answers a repeated 990-hit search in **18.35 µs**, down from **49.06 µs** on the same machine. A sequence of 100 distinct one-hit queries took **3.8% longer** at the median. See the [raw measurements](results/answers/) and [earlier dispatch study](dispatch.md).

## End-to-end results

We compared `5617fdb` and `4495b71` with the same production directory reader and disposable Git remote. The Git control ran the final Rust index behind a persistent Unix socket on a plain checkout. The single-thread column uses the final build with the optional `singlethread` flag. The other GitFS columns use the default worker pool.

Values are median / nearest-rank p95 of **100-query batch means**, in microseconds per request. Positive changes mean a slower median on the default mount. Round zero was excluded in each [forward](results/answers/final.csv) and [reverse](results/answers/final-reverse.csv) run.

| Workload | Pairs | Previous | New default | Change | Single thread | Git + socket |
|---|---:|---:|---:|---:|---:|---:|
| Repeated ten hits | 72 | 14.319 / 39.896 | 13.529 / 38.300 | −5.5% | 12.839 / 26.962 | 15.457 / 25.172 |
| Distinct one-hit queries | 72 | 13.439 / 27.908 | 13.944 / 25.278 | +3.8% | 13.165 / 28.082 | 15.631 / 22.032 |
| Repeated 990 hits | 20 | 49.060 / 81.766 | 18.353 / 42.902 | −62.6% | 16.846 / 38.425 | 21.214 / 27.606 |
| Alternate ten and 990 hits | 20 | 33.127 / 61.334 | 18.111 / 35.680 | −45.3% | 15.146 / 33.932 | 17.680 / 24.583 |

At the median, one reader handled 73,918 ten-hit queries/s and 54,487 large queries/s, up from 69,837 and 20,383. Large searches improved in 19 of 20 pairs. Distinct searches improved in only 30 of 72. Four simultaneous readers each repeated 500 ten-hit queries per round. Across 36 rounds, median aggregate throughput rose from 165,211 to 195,874 queries/s. Single-thread dispatch reached 239,293 queries/s but had a worse p95 batch time. The socket helper accepts only one connection at a time and was excluded from this concurrency test.

In the [independent](results/answers/paired-final.csv) [paired run](results/answers/paired-final-reverse.csv), resident ten-hit medians were 18.328 µs on GitFS and 19.759 µs on the socket. GitFS had a slower p95 of 50.234 versus 32.265 µs and won only 22 of 48 pairs. First search, including index construction, took 25.392 versus 22.375 ms. Explicit sync plus search took 26.302 versus 72.370 ms after editing a file and 43.780 versus 72.121 ms after renaming it. Server load varied considerably. The [CPU samples](results/answers/busy.csv) cover the tuning session at two-second intervals, including builds. These results do not establish that FUSE consistently beats a socket.

## Why the results changed

Each mount holds up to four exact query strings and their complete JSON answers in RAM. Hits still go through FUSE, ownership and path checks, and any pending refresh. Changes affecting the index discard both positive and negative answers under the checkout lock. Membership changes or a failed refresh discard the index. On a miss, the index reuses the oldest buffer when full, checks trigrams from the end of the string to narrow shared-prefix identifiers, verifies exact substrings, and writes names directly in sorted order. Filenames requiring JSON escaping are encoded at index build. Failed or oversized replies never enter the cache.

A separate [CPU benchmark](index/cpu.rs) measures thread CPU time inside one process with exact result checks against a full scan. In four alternating passes of 12 measured batches each, the median cost for 100 distinct identifiers fell from 207 to 139 ns/query. Broad queries cycling through 13 different prefixes of the same phrase exceeded the cache and fell from 27.8 to 18.8 µs. Short two-byte queries rose from 44.2 to 45.0 µs. A faster matcher for short text added cost for broad queries. Applying it to every query also hurt misses, so neither version shipped.

| Raw filename prefix | Change tested | Previous mount in that comparison |
|---|---|---|
| `encode` | Direct JSON construction, `bac3723` | Original branch tip |
| `cache` | Four validated replies, `159bcac` | Direct construction |
| `reuse` | Buffer reuse and reverse trigram order, `56e9775` | Four replies |
| `short` | Experimental memchr searcher for one and two bytes | Buffer reuse |
| `finder` | Experimental memchr searcher for all queries | Short-only searcher |
| `final` | Retained changes plus CLI validation | Original branch tip |

The standalone CPU files start with `cpu-`. The four alternating passes start with `group1-` through `group4-`. The final daemon index matches the `reuse` implementation. The static agent bypasses CLI parsing.

## CLI and correctness checks

The [CLI harness](index/stream.rs) ran both clients in both orders against **one final mount** created with `mount -t fuse.gitfs`. It checked every returned line. The final CLI validates compact JSON by borrowing filenames, avoiding thousands of allocations across large replies. It still validates and normalizes escaped and multiline input. Median / p95 times include pipe I/O and application validation across 48 batches of 20 requests per case.

| CLI mode | Previous client (µs) | New client (µs) |
|---|---:|---:|
| Stream, ten hits | 27.221 / 65.877 | 26.876 / 38.922 |
| Stream, 990 hits | 138.684 / 319.782 | 71.434 / 146.875 |
| New process, ten hits | 1,899 / 2,589 | 1,941 / 2,789 |
| New process, 990 hits | 2,435 / 3,857 | 2,078 / 2,866 |

All retained and experimental builds ran the Linux test suite including ignored FUSE tests. The final 101 tests include four readers holding descriptors across eight same-size peer changes. Each lookup must return a complete old or new generation, and all four must agree with the new commit after sync. Tests cover permissions, escaped names, positive and negative cache invalidation, the 65,536-byte boundary, large-reply retries and malformed responses. An independent audit verified the seed trees, remote edits, rename blobs, checkout tips and Git integrity across 41 search repositories.

The [failure simulations](results/answers/probes.csv) ran three times for each engine. GitFS kept incomplete writes private, batched bursts, retried offline writes and merged conflicts with the local contents while preserving both parents. Killing the daemon before commit required manual recovery from its retained checkout. The periodic script recovered automatically after a crash but published incomplete data in the open-file case and retained an unpushed commit after conflicts. We verified all 30 remote tips and commit counts and ran `git fsck --full`.

## Reproduce

December 17, 2026 on Bastion, Ubuntu 24.04.2, Linux 6.8.0-60-generic, libfuse 3.14, Ryzen 5 3600, six cores with SMT, 62 GiB usable RAM and ext4. Rust 1.91.1 built the release variants. Rust 1.75 built the lab and static agent. The [dispatch harness](dispatch.md#reproduction) uses independent checkouts, private mount and network namespaces, a read-only bind mount and an unprivileged chroot. Its synthetic archive has 1,000 1 KiB files. It primes and checks every query and rotates reader order. No system cache drops, CPU isolation, GitHub network time or inference costs are included.

```sh
set -eu
work=$(mktemp -d)
mkdir "$work/old"
git archive 5617fdb Cargo.toml Cargo.lock src | tar -xf - -C "$work/old"
cargo build --locked --release --manifest-path "$work/old/Cargo.toml" --target-dir "$work/old/target"
export CARGO_TARGET_DIR="$work/new"
cargo build --locked --release
lab=benchmarks/memory
"$lab/build-index-host"
"$lab/build-index-host" index-cpu
before="$work/old/target/release/gitfs"
after="$work/new/release/gitfs"
host="$work/new/release/git-index-host"
for order in 0 1
do
    sudo env INDEX_REVERSE="$order" "$lab/run" dispatch "$before" "$after" "$host" >"$work/final-$order.csv"
    sudo env INDEX_REVERSE="$order" "$lab/run" paired-index "$after" "$host" >"$work/paired-$order.csv"
done
sudo env PATH="$work/new/release:$PATH" "$lab/run" probes >"$work/probes.csv"
"$work/new/release/index-cpu" >"$work/cpu.csv"
python3 "$lab/index/resident.py" --dispatch "$work"/final-*.csv
python3 "$lab/index/summarize.py" "$work"/paired-*.csv
python3 "$lab/index/answers.py"
```

The last command checks and summarizes the archived CPU and CLI matrices. To repeat the CLI portion, compile `benchmarks/memory/index/stream.rs` with `rustc -O --edition 2021`. Mount a copy of the lab seed with `ro,branch=main,search_index=memory/archive`. Pass the client binary and mounted `current/memory/archive` to the harness. Append `many` for the large case. Run each case in the order old, new, new, old.
