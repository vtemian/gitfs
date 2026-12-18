---
title: WordPress benchmarks
description: Timings for writable Linux FUSE mounts of WordPress with a local Git remote.
---

GitFS 2.5.0 caches metadata for one second by default on supported writable Linux mounts. In ten paired trials with a local Git remote, the median time to check 1,024 WordPress files fell from **459.81 ms** in 2.4.0 to **75.94 ms** in the 2.5.0 pre-release build, a **6.06× speedup**.

<!--more-->

We tested [commit `351d1c5`](https://github.com/vtemian/gitfs/commit/351d1c56d210258eb4d4bb0d9e91f2305facbece). Its Rust source under `src/` matches [GitFS 2.5.0](https://github.com/vtemian/gitfs/releases/tag/v2.5.0). Both CSVs label this build `development`. Round 0 is the warmup. The tables use rounds 1–10.

Each table shows **median / p95** in milliseconds, except for peak memory. With ten trials per engine, p95 is the slowest observed run. Ratios divide unrounded medians. A ratio above 1 favors the pre-release build.

## GitFS 2.4.0 vs. 2.5.0 pre-release

| Workload | 2.4.0 | 2.5.0 pre-release | 2.4.0 / pre-release |
|---|---:|---:|---:|
| Mount | 2,998.62 / 3,102.37 | 3,021.31 / 3,127.53 | 0.99× |
| Read 12 historical versions | 10.34 / 12.87 | 5.76 / 8.87 | 1.80× |
| Read 32 MiB, warm cache | 75.65 / 96.98 | 57.55 / 75.54 | 1.31× |
| Check 1,024 files | 459.81 / 563.77 | 75.94 / 99.34 | 6.06× |
| Edit two files and push | 517.61 / 547.35 | 508.46 / 534.42 | 1.02× |
| Peak RSS (MiB) | 208.85 / 208.94 | 208.77 / 209.20 | 1.00× |
| Unmount | 393.05 / 400.51 | 393.17 / 403.39 | 1.00× |

The pre-release build completed the metadata test faster in all ten pairs. Median throughput rose from 2,227 to 13,485 checks per second. Mounting took 0.8% longer at the median. Mount, push, peak memory and unmount results were close enough that we would treat them as comparable.

[Download the 2.4.0 comparison (CSV)](stable.csv)

## Python 1.0.0 vs. 2.5.0 pre-release

| Workload | Python 1.0.0 | 2.5.0 pre-release | Python / pre-release |
|---|---:|---:|---:|
| Mount | 3,633.05 / 3,652.77 | 3,024.66 / 3,059.13 | 1.20× |
| Read 12 historical versions | 331.99 / 365.78 | 6.86 / 7.70 | 48.41× |
| Read 32 MiB, warm cache | 336.10 / 367.62 | 56.58 / 68.96 | 5.94× |
| Check 1,024 files | 226.98 / 272.66 | 80.07 / 109.28 | 2.83× |
| Edit two files and push | 2,809.53 / 2,882.51 | 509.74 / 542.14 | 5.51× |
| Peak RSS (MiB) | 259.35 / 260.01 | 208.62 / 209.20 | 1.24× |
| Unmount | 714.18 / 758.67 | 388.06 / 419.99 | 1.84× |

The pre-release build handled **12,789 metadata checks per second** and read **566 MiB/s** with a warm cache. This separate run used the same fixture and workload. The timing differences between the two pre-release columns reflect run-to-run variation.

[Download the Python comparison (CSV)](python.csv)

## Method

On December 18, 2026, we mounted [WordPress at aa85e664](https://github.com/vtemian/WordPress/tree/aa85e6640dfae24653c34d58bfa7a18a1ae28df7) with 55,162 commits and 5,359 files. Each comparison used a discarded warmup pair and ten measured pairs, alternating which engine ran first. Every trial started a new process and a real writable Linux FUSE mount against a fresh local bare clone. The harness warmed Git pack files before mounting. Neither comparison includes GitHub transfer time.

Both engines used a 300 ms quiet period, 60 s fetch intervals and `cache_size=800`. We left kernel caching at each build’s default. The timeout on this machine was one second for the pre-release build and zero for the Ubuntu 2.4.0 package. The pre-release build also fixes invalidation of history dates and hard-link attributes.

- Mount time ends at the first correct read of `current/index.php`. Unmount time includes process exit.
- The warm read reopens `block-editor.js` eight times after a primer. Each pass reads and verifies the first 4 MiB in 64 KiB chunks with readahead suppressed.
- Historical reads compare 12 versions of `wp-includes/version.php` with Git blobs. Metadata calls check type and length for every fifth tracked path up to 1,024 distinct files. Shared parent directories benefit from caching.
- Push time runs from the first edit through the remote ref update, including the quiet period. The harness creates `search.html` and edits `header.html` in Twenty Twenty-Five. It verifies one commit, its parent, the entire remote tree against an independent checkout and the final head after unmount.
- Peak RSS measures the GitFS process before unmount. It excludes the harness and the kernel page cache.

Bastion ran Ubuntu 24.04.2 on an AMD Ryzen 5 3600 with 62.7 GiB RAM, ext4 on RAID1, Linux 6.8.0-60-generic, libfuse 3.14.0 and Git 2.43.0. Other jobs shared the machine. The one-minute load average exceeded 17 during both comparisons on 12 hardware threads. We did not pin CPUs or drop global caches. Compare engines within each table. Small differences and the slowest sample are sensitive to scheduling.

## Reproduction

Use a fresh checkout of `351d1c5` and the [original Linux setup](https://github.com/vtemian/gitfs/blob/351d1c56d210258eb4d4bb0d9e91f2305facbece/BENCHMARKS.md#reproduction) to prepare the Python environment, pinned WordPress seed and Rust harness in `$out`. Skip the demo installer and use Ubuntu package `2.4.0-1~ppa83~ubuntu24.04` for `/usr/bin/gitfs`. The legacy checkout was `6c27079d` with Python 3.12.3, mfusepy 3.0.0, pygit2 1.21.0 and libgit2 1.9.7. We used rustc 1.75.0 for the [harness](https://github.com/vtemian/gitfs/blob/351d1c56d210258eb4d4bb0d9e91f2305facbece/benchmarks/wordpress.rs) and Rust 1.91.1 for the pre-release build.

Return to the repository root and run as a user with mount namespace and FUSE privileges. The harness names its first executable `python` and its second `rust` in both runs. The linked CSVs use descriptive engine names. All measurements and round numbers are unchanged.

```bash
set -euo pipefail
cargo build --release --locked
dev="$PWD/target/release/gitfs"
cd "$out"
export WORDPRESS_SEED=WordPress.git
for baseline in python stable; do
    base=./py/bin/gitfs
    if test "$baseline" = stable; then base=/usr/bin/gitfs; fi
    unshare --mount --propagation private ./bench "$base" "$dev" "$baseline-run" 10 > "$baseline.raw"
    ./report "$baseline.raw" 10
    sed -e "s/,python,/,$baseline,/" -e 's/,rust,/,development,/' "$baseline.raw" > "$baseline.csv"
done
```
