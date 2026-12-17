# Refreshing file metadata during directory scans

On Bastion, searching 1,000 notes after the one-second metadata timeout took **30.47 ms** at the median, down from **44.89 ms**. Linux sent **3 LOOKUP requests instead of 1,003**. The timeout stayed at one second. A workload mixing warm and expired scans had a slightly slower median and a faster p95.

## Scans with controlled cache state

The [fresh test](results/lookup/fresh.csv) used a new kernel FUSE mount per search, with setup and teardown outside the timer. The [reuse test](results/lookup/reuse.csv) kept both mounts alive, waited 1.2 seconds, then ran two searches in succession on each. Both tests alternated build order and measured 12 rounds after one excluded warmup. The nearest-rank p95 is the slowest sample. Each search checked 1,024,000 bytes and all ten matching IDs.

| Search | Previous median / p95 (ms) | New median / p95 (ms) | Median saved | Pairs won |
|---|---:|---:|---:|---:|
| Fresh mount | 71.48 / 82.58 | 58.35 / 78.63 | 18.4% | 11/12 |
| After metadata expiry | 44.89 / 53.07 | 30.47 / 43.07 | 32.1% | 10/12 |
| Immediate repeat | 10.04 / 17.29 | 9.23 / 12.35 | 8.0% | 8/12 |

### Kernel requests

The [debug trace](results/lookup/trace.csv) ran separately from timings. Each query also checks for an absent `.git` and reads a preference file. After expiry, the three remaining lookups were for that missing name, `preferences.md` and the archive directory itself.

| Scan | LOOKUP before → after | READDIR before → after | READDIRPLUS before → after | GETATTR both | READ both |
|---|---:|---:|---:|---:|---:|
| First | 1,003 → 3 | 0 → 0 | 43 → 44 | 0 | 1,001 |
| Immediate repeat | 1 → 1 | 11 → 11 | 1 → 1 | 0 | 0 |
| After expiry | 1,003 → 3 | 11 → 0 | 1 → 44 | 1 | 0 |

After expiry, 32 additional directory requests saved 1,000 individual lookups. The [zero-message open behavior](open.md) was unchanged. Each build saw one OPEN on the first scan and zero on subsequent scans.

On eligible read-only mounts, GitFS returns attributes with the names Linux requests through [READDIRPLUS](https://github.com/libfuse/libfuse/blob/fuse-3.14.0/include/fuse.h#L40-L63). The daemon keeps a sorted list of names on the open directory handle. [Explicit offsets](https://github.com/libfuse/libfuse/blob/fuse-3.14.0/lib/fuse.c#L3308-L3373) let libfuse include node IDs so Linux can use those attributes. GitFS looks up attributes as each page is served, including the logical size of Git LFS objects. Missing or unreadable children fall back to a normal lookup.

## Costs and refinements

The [first prototype](results/lookup/always-plus.csv) collected metadata on every request for it. Immediate repeat scans regressed from 9.20 to 28.25 ms. GitFS now remembers the start time of up to 256 completed directory scans. A repeat within the timeout can skip speculative work. This hint never extends a deadline or bypasses kernel invalidation. The [mount documentation](../../docs/arguments.md#kernel-cache-behavior) covers eligibility and opt-out.

A [second experiment](results/lookup/first-listing.csv) found a cost for clients listing names without reading files. The median after expiry rose from 3.40 to 4.04 ms. [Linux can switch between READDIRPLUS and READDIR](https://github.com/torvalds/linux/blob/v6.8/fs/fuse/readdir.c#L13-L26) as the caller uses entries. For large directories GitFS now initially supplies two children plus the dot entries so Linux can switch sooner.

The final [names-only run](results/lookup/listing.csv) checked all 1,000 sorted filenames. It used the same preference read, process startup and paired timing as the reuse test. A [diagnostic trace of this workload](results/lookup/listing-trace.csv) recorded one READDIRPLUS and 11 READDIR requests per listing on each build. Some overhead remains.

| Listing | Previous median / p95 (ms) | New median / p95 (ms) |
|---|---:|---:|
| After metadata expiry | 3.21 / 4.26 | 3.49 / 4.40 |
| Immediate repeat | 2.70 / 4.06 | 2.77 / 3.52 |

## Mixed cache state

The [six-reader run](results/lookup/compare.csv) rotated the starting position, reversed direction every six rounds and alternated the order of separate-file and TSV searches. Each reader had one excluded warmup and 24 measured rounds. The p95 is the 23rd sorted value. Throughput uses the unrounded median. The final two columns show median times for retrieving two named files and searching one TSV containing the same records.

| Reader | Scan median (ms) | Scan p95 (ms) | Notes/s | Named pair (ms) | TSV (ms) |
|---|---:|---:|---:|---:|---:|
| Plain checkout | 7.43 | 8.58 | 132,776 | 1.51 | 2.12 |
| Installed GitFS 2.2.0 | 300.71 | 391.73 | 3,325 | 1.82 | 3.35 |
| Previous, default | 9.47 | 55.89 | 105,613 | 1.49 | 2.18 |
| New, default | 9.67 | 35.67 | 103,413 | 1.50 | 2.19 |
| Previous, 10 ms | 43.92 | 58.08 | 22,768 | 1.73 | 2.35 |
| New, 10 ms | 27.54 | 36.55 | 36,311 | 1.50 | 2.41 |

The new default won 16 of 24 pairs. Its scan median was 2.1% slower, while p95 fell 36.2%. Both builds had 15 scans below 11 ms and nine above 25 ms. Other readers can consume the one-second metadata lifetime between scans. With a 10 ms timeout the new build won all 24 pairs and saved 37.3% at the median. The 10 ms TSV median regressed by 0.06 ms.

## Agent memory suite

These two-reader runs used ten measured rounds after one warmup. Values are median / p95 in milliseconds. Handoff ends when the reader sees the new note.

| Operation | New GitFS | Git script |
|---|---:|---:|
| [Automatic handoff](results/lookup/handoff.csv) | 1,557.77 / 1,902.39 | 1,003.41 / 1,631.29 |
| [Explicit handoff](results/lookup/flush.csv) | 11.80 / 13.47 | 40.75 / 52.75 |
| [Separate notes](results/lookup/search.csv) | 9.08 / 12.07 | 7.29 / 8.86 |
| [Single TSV](results/lookup/search.csv) | 2.08 / 2.75 | 2.06 / 3.12 |

All 30 [failure probes](results/lookup/probes.csv) matched the previous outcomes and commit counts. Direct checks of all 74 handoff and probe remotes, including warmups, verified branch tips, commit counts, note contents, preferences and `git fsck --full`. A single [idle sample](results/lookup/idle.csv) recorded 50 ms of combined reader and writer CPU for GitFS and 310 ms for the script over 15 seconds per pair at 10 ms resolution.

## Checkout checks

- The [live directory test](../../tests/mount.rs) held an enumeration open across checkout. It returned all 512 original names in order while a fresh listing saw the changes. A later page returned the new file size. The [unit test](../../src/fuse/linux.rs) also checked that a removed child received no stale attributes.
- A daemon mounted via `mount -t fuse.gitfs` synchronized an external commit. Through a bind mount, 1,000 warmed paths matched immediately after `sync --wait` across 250 renames, 250 deletions, 250 file-to-directory replacements and 250 same-size edits.
- In isolated fault builds, a failed name expiry delayed sync for the configured timeout before a file-to-directory change became visible. A failed inode notification rejected sync and stopped the read-only mount. Writable, zero-timeout and signal-handler fallback traces retained the previous lookup behavior.
- A parallel test exposed a clean remount blocked by an inherited checkout lock. A [regression test](../../src/repository.rs) reproduced it with a duplicate descriptor on both Linux and macOS. Commit `3cd41f1` explicitly releases the lock. All 83 Linux tests passed in three consecutive parallel runs after the fix. The timed measurements use `e242131`. Repeating the trace after the lock fix produced identical counts.

## Reproduce

December 17, 2026 on Bastion, Ubuntu 24.04, AMD Ryzen 5 3600, Linux 6.8.0-60-generic, libfuse 3.14.0 and Git 2.43.0. The installed package stayed at `2.2.0-1~ppa81~ubuntu24.04`. Both release builds used rustc 1.91.1 and the same lockfile. The [Rust lab](lab.rs) used rustc 1.75.0. Each query ran in a fresh unprivileged process. The [fixture](README.md#reproduction-and-limits) uses private namespaces and local bare Git remotes. Backing OS caches stayed warm. Timings exclude GitHub and model inference. This is a shared host, so compare builds within each series.

From the repo root, use runner revision `642e5ad` or later on a disposable Linux host with the runner prerequisites and the 2.2.0 package at `/usr/bin/gitfs`.

```sh
set -eu
work=$(mktemp -d)
for rev in 94cad34 e242131; do
    mkdir "$work/$rev"
    git archive "$rev" Cargo.toml Cargo.lock src | tar -xf - -C "$work/$rev"
    cargo build --locked --release --manifest-path "$work/$rev/Cargo.toml" --target-dir "$work/$rev/target"
done
before="$work/94cad34/target/release/gitfs"
after="$work/e242131/target/release/gitfs"
for mode in compare reuse trace fresh listing; do
    sudo benchmarks/memory/run "$mode" "$before" "$after" > "$work/$mode.csv"
done
for mode in search handoff flush probes idle; do
    sudo env PATH="$(dirname "$after"):$PATH" benchmarks/memory/run "$mode" > "$work/$mode.csv"
done
```
