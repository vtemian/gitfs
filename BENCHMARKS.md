# GitFS on Linux FUSE

[Writable metadata caching on WordPress](benchmarks/writable/index.md) compares development build `351d1c5` with GitFS 2.4.0 and Python 1.0.0 in separate paired runs. The median for 1,024 metadata checks fell from 459.81 ms on 2.4.0 to 75.94 ms on the development build. The [original WordPress comparison](#wordpress-on-bastion) below retains the 2.0.1 results.

[Shallow mounts and checkout reuse on Bastion](benchmarks/mounts.md) compares the development build with 2.2.0 over GitHub HTTPS and a local copy of the WordPress fork. The earlier benchmarks below cover GitFS 2.0.1 and Python.

[Agent memory on Bastion](benchmarks/memory/README.md) compares GitFS 2.2.0 with a periodic Git script for handoffs, recovery, conflicts and retrieval. The [small-file investigation](benchmarks/memory/reads.md) traces the 42× scan gap. Follow-up experiments measured [inode invalidation](benchmarks/memory/invalidation.md) and [directory entry expiry](benchmarks/memory/entries.md).

[Zero-message opens](benchmarks/memory/open.md) reduced the median time to search 1,000 files from 39.22 to 9.85 ms against the [page reuse build](benchmarks/memory/pages.md) on the same host.

[Batched directory metadata](benchmarks/memory/lookup.md) reduced LOOKUP requests from 1,003 to 3 after metadata expiry. The median for that scan fell from 44.89 to 30.47 ms. With a mix of warm and expired scans, the median rose from 9.47 to 9.67 ms and p95 fell from 55.89 to 35.67 ms.

[Read-only metadata retention](benchmarks/memory/retention.md) cut the median search across 1,000 notes after a 1.2-second pause from 32.01 to 10.08 ms. With six readers taking turns, p95 fell from 33.04 to 10.98 ms. Fresh mount scans were slightly slower.

[Reusing sorted directory names](benchmarks/memory/names.md) reduced the median 1,000-note search from 9.06 to 8.34 ms in the six-reader test. A plain checkout took 7.58 ms. The [operation profile](benchmarks/memory/results/names/profile.csv) found most of the remaining difference in opening and closing files.

[Tracing file descriptors](benchmarks/memory/descriptors.md) found duplicate opens during Git LFS pointer checks. Reusing the probe cut the median first search from 112.76 to 101.92 ms. After a 30.5-second pause it fell from 36.03 to 27.13 ms across four pairs. Warm results were mixed.

[Optional agent search](benchmarks/memory/index.md) returned ten filenames from 1,000 warm notes in 1.50 ms. Reading every file took 8.37 ms through GitFS and 7.51 ms on a plain checkout. The first indexed query took 14.51 ms.

[Using the same index on both readers](benchmarks/memory/paired-index.md) reduced the warm gap to 1.246 ms on plain Git versus 1.278 ms on GitFS. Including an explicit sync after a peer edit, the Git script plus search took 39.13 ms and GitFS took 15.37 ms.

[Long-lived agent searches](benchmarks/memory/resident.md) took 13.68 µs per request with the new reader, 16.24 µs with the previous reader and 11.57 µs on the same index behind a Unix socket.

## WordPress on Bastion

On December 15, 2026, GitFS 2.0.1 read 12 historical versions of WordPress’s `wp-includes/version.php` **32.07× faster** than the Python release. A two-file edit to Twenty Twenty-Five through local push was **5.89× faster**. The Rust release took **1.81× as long** for 1,024 metadata lookups. These ratios apply to this checkout and access pattern. The documentation fixtures below showed much smaller gains on historical reads.

[Raw WordPress measurements](benchmarks/wordpress.csv) · [PNG summary](benchmarks/WordPress.png) · [Workload code](benchmarks/wordpress.rs) · [Reproduction](#reproduction)

### 5359 WordPress files and 55162 commits

| Metric | python median | python p95 | rust median | rust p95 | python / rust | python per s | rust per s |
|---|---:|---:|---:|---:|---:|---:|---:|
| mount (ms) | 3635.58 | 3801.95 | 3056.15 | 3182.27 | 1.19× | 0.28 | 0.33 |
| warm_read (ms) | 336.52 | 354.18 | 93.48 | 120.04 | 3.60× | 95.09 | 342.32 |
| history (ms) | 333.22 | 372.90 | 10.39 | 16.17 | 32.07× | 36.01 | 1155.01 |
| stat (ms) | 215.49 | 242.59 | 389.87 | 657.14 | 0.55× | 4752.02 | 2626.49 |
| theme_push (ms) | 2831.62 | 3006.60 | 480.98 | 505.69 | 5.89× | 0.35 | 2.08 |
| peak_rss (MiB) | 262.15 | 263.30 | 208.09 | 208.32 | 1.26× | — | — |
| unmount (ms) | 747.46 | 807.88 | 421.45 | 490.70 | 1.77× | 1.34 | 2.37 |

Both implementations mounted fresh local bare clones of [the exact WordPress revision](https://github.com/vtemian/WordPress/tree/aa85e6640dfae24653c34d58bfa7a18a1ae28df7) used to start the GitHub demo. All 22 runs used real Linux FUSE mounts. Round zero warmed up both versions. Ten measured pairs alternated the first engine, starting with Rust in round one. Each median and nearest-rank p95 uses ten observations, so p95 is the observed maximum. Rates divide work by median time. Ratios divide unrounded medians.

- Before each mount the harness read the packed objects into the host page cache. Each process used master, foreground mode, the same author, allow_root, cache_size=800, a 300 ms quiet period and 60 s fetch intervals. The released Rust binary uses zero entry and attribute cache lifetimes. No global cache flush or kernel tuning was performed.
- Mount includes cloning and checkout through the first correct read of `current/index.php`. The harness confirms a FUSE mount in mountinfo. Unmount includes process exit and requires the mount to disappear. Rates count mounts and unmounts per second.
- Warm read repeats the first 4 MiB of `wp-includes/js/dist/block-editor.js` eight times after a primer. Each pass opens the file and checks the contents in memory. Reads use 64 KiB requests and Linux POSIX_FADV_RANDOM to limit readahead on both engines. Rates are MiB/s.
- History reads the last 12 commits changing `wp-includes/version.php` through their UTC timestamp and short hash paths. Timing includes path lookups and byte comparisons with precomputed Git blobs. Listing all history directories is excluded. Rates are revisions/s. The metadata test checks file type and size for 1,024 distinct tracked paths, taking every fifth file in Git index order. Rates are calls/s.
- Theme push starts before creating `search.html` and appending the block reference to `header.html` in `wp-content/themes/twentytwentyfive/parts`. It includes both writes, scheduling, the quiet period, commit and local push until the remote ref moves, polled every 2 ms. Rates count complete batches/s. The benchmark requires one commit with the seed as its sole parent and compares the entire remote tree against an independently edited checkout. It rechecks the head after unmount. Peak RSS is the GitFS process high-water mark before shutdown.
- The lab used a shared host. Reinstallation of the same GitFS package and a separate WordPress download overlapped later trials. This is a warm local comparison with validation costs. The live [GitHub recording](recordings/wordpress.cast) uses a one-second quiet period and slower, separate edits to show two commits. GitHub transfer time is excluded from all benchmark results.

## Additional workloads and host details

The following suite uses three controlled repository sizes to isolate other operations, including random reads, parallel writes, CPU and idle behavior. These results are separate from the WordPress charts.

### Host and setup

- Bastion ran Ubuntu 24.04.2 LTS, Linux 6.8.0-60-generic x86_64, FUSE 3.14.0, Git 2.43.0 and rustc 1.75.0 for the harness. AMD Ryzen 5 3600, six cores, twelve hardware threads, schedutil governor, 62.7 GiB RAM. Both the temporary checkouts and remotes were on ext4 over non-rotating RAID1.
- The [Python source](https://github.com/vtemian/gitfs/tree/6c27079dcacd5f6c3d3d5933ce08e4740cf517f9) ran from an isolated Python 3.12.3 environment with mfusepy 3.0.0, pygit2 1.21.0 and libgit2 1.9.7. GitFS 1.0.0 is the package version for this revision.
- The [Rust release](https://github.com/vtemian/gitfs/tree/46acc6cc67210b78f35faa88ad7c20875fb0daaf) ran from the [published Ubuntu amd64 package](https://github.com/vtemian/gitfs-builder/releases/tag/v2.0.1-ppa77), version 2.0.1-1~ppa77~ubuntu24.04. SHA-256 was 874cbdce91a41c7f81ff2460bc027047fd2cdbad591c05f4835df1045a350667. The later cache option was measured separately.
- Each fixture is a deterministic documentation tree of 4 KiB Markdown files in groups of 64, one 4 MiB binary asset and a changing README. Small, medium and large have 128, 1,536 and 12,288 documents plus the two shared files. The 12, 96 and 384 commits start on January 1, 2024 UTC. Every six hours a revision updates the notes and a rotating three-document group. This models incremental edits in a packed, linear history. It omits merges, LFS, submodules and large media collections.
- Each size started with a discarded full pair (round 0). Ten more pairs alternated Rust first on odd rounds and Python first on even rounds. The [raw CSV](benchmarks/results.csv) retains all 66 mounts. Trials ran serially, each with a fresh bare clone from the same seed, process, checkout and kernel mount. Both used main, foreground mode, the same author, allow_root, a 300 ms quiet period, active and idle fetch intervals of 2 s and cache_size=800.
- The harness warms the packed Git objects with a plain local clone and explicit reads, without dropping system caches. A new mount resets its FUSE state. The first sequential pass still benefits from checkout and the backing page cache. Subsequent reads reopen the asset and each implementation controls its kernel cache policy. Timing includes syscall and validation costs. The host was shared and had no core pinning, service shutdown or frequency lock. A separate WordPress download overlapped the final large pair.
- A preliminary Python mount failed byte equality during an unrestricted whole-file read. Python uses separate lseek/read calls on one descriptor, which could race with readahead. The cause was not conclusively established. The measured protocol uses POSIX_FADV_RANDOM on both implementations to suppress speculative reads and fixed 64 KiB sequential requests. This is a controlled comparison, not a default readahead test. An earlier setup attempt also needed the legacy /var/lib/gitfs directory restored after the package upgrade. Neither setup attempt contributed samples.

### Reading the documentation fixture tables

Each row gives the median and nearest-rank p95 of trial totals. For ten measured rounds p95 is the slowest observed trial and is a poor estimate of rare tail events. Ratios divide the Python median by the Rust median, using unrounded values. Values below 1 mean Rust took longer or consumed more. Per-second rates are work divided by median elapsed time. Small differences near parity are inconclusive.

| CSV metric | Timed work and rate unit |
|---|---|
| git_clone | Plain local Git CLI clone and checkout immediately before that engine. Both columns run the same Git command. Clones/s. |
| mount | Launch through reading the expected README, including clone, checkout, history startup and mount. Poll every 2 ms and confirm fuse in mountinfo. Mounts/s. |
| first_read, warm_read | One 4 MiB pass, then eight passes. Check every byte and EOF. MiB/s. |
| random_read | 1,024 deterministic permuted 4 KiB positional reads with byte comparisons. Reads/s. |
| history | Read 12 evenly spaced README versions, including oldest and newest, after enumerating and counting all snapshots. Check the revision text. Versions/s. |
| list, stat | 32 directory reads including sorting and checking all 64 names, then 1,024 permuted metadata calls checking type and size. Listings/s and calls/s. The small fixture revisits each document eight times. |
| single_io, batch_io | Replace README, then create 64 distinct 4 KiB files as a separate batch. Writes/s through close, including data generation. |
| mixed_io | Four threads released together. Two perform 256 checked 4 KiB reads each and two create 16 files each. Combined operations/s including thread setup. |
| single_push, batch_push, mixed_push | Elapsed from the first edit through observing the bare main ref move, including I/O, quiet period, worker scheduling, commit, fetch and local push. Changed files/s. These overlap the I/O rows. |
| cpu, peak_rss | GitFS process user plus system CPU during active workloads, in 10 ms ticks, and resident high-water mark sampled before shutdown. Includes background work during verification. Excludes harness and Git CLI processes. |
| idle_cpu, idle_rss | Summed live-thread scheduler CPU time as percent of one core over 2.2 s, and RSS at the end. Includes an idle fetch opportunity. Thread churn and the short sample limit precision. |
| unmount | fusermount3 through successful process exit and cleanup. Confirm the mount and current/ disappeared. Unmounts/s. |

For every push the harness checks the new commit has exactly the preceding head as parent and compares the entire remote tree ID to an independently updated Git index. This catches missing, extra and corrupted files, unexpected modes and split commits. It checks the final head again after shutdown and runs git fsck --strict. Rows are emitted only after these checks pass.

## Documentation fixtures

### 128 documents and 12 commits

| Metric | python median | python p95 | rust median | rust p95 | python / rust | python per s | rust per s |
|---|---:|---:|---:|---:|---:|---:|---:|
| git_clone (ms) | 23.84 | 30.95 | 23.17 | 43.21 | 1.03× | 41.95 | 43.15 |
| mount (ms) | 180.11 | 235.60 | 60.95 | 74.93 | 2.95× | 5.55 | 16.41 |
| idle_cpu (percent) | 0.139 | 0.149 | 0.052 | 0.074 | 2.70× | — | — |
| idle_rss (MiB) | 39.05 | 39.23 | 15.30 | 15.50 | 2.55× | — | — |
| first_read (ms) | 85.27 | 106.69 | 8.17 | 11.37 | 10.43× | 46.91 | 489.47 |
| warm_read (ms) | 428.01 | 454.30 | 60.37 | 84.09 | 7.09× | 74.76 | 530.11 |
| random_read (ms) | 122.23 | 134.99 | 39.18 | 52.70 | 3.12× | 8377.79 | 26137.22 |
| history (ms) | 7.81 | 11.86 | 2.89 | 6.82 | 2.70× | 1536.39 | 4152.69 |
| list (ms) | 16.86 | 21.28 | 14.43 | 25.31 | 1.17× | 1898.43 | 2217.22 |
| stat (ms) | 16.88 | 22.52 | 195.43 | 268.76 | 0.09× | 60648.17 | 5239.85 |
| single_io (ms) | 12.75 | 21.61 | 22.10 | 37.00 | 0.58× | 78.46 | 45.26 |
| single_push (ms) | 327.12 | 336.53 | 333.17 | 359.41 | 0.98× | 3.06 | 3.00 |
| batch_io (ms) | 617.21 | 667.02 | 571.29 | 638.95 | 1.08× | 103.69 | 112.03 |
| batch_push (ms) | 979.25 | 1021.72 | 942.86 | 1002.32 | 1.04× | 65.36 | 67.88 |
| mixed_io (ms) | 289.48 | 303.05 | 292.29 | 309.57 | 0.99× | 1879.21 | 1861.15 |
| mixed_push (ms) | 625.78 | 652.70 | 617.66 | 647.82 | 1.01× | 51.14 | 51.81 |
| cpu (ms) | 920.00 | 980.00 | 345.00 | 390.00 | 2.67× | — | — |
| peak_rss (MiB) | 42.44 | 42.62 | 18.75 | 18.88 | 2.26× | — | — |
| unmount (ms) | 315.11 | 338.03 | 18.56 | 29.94 | 16.98× | 3.17 | 53.89 |

### 1536 documents and 96 commits

| Metric | python median | python p95 | rust median | rust p95 | python / rust | python per s | rust per s |
|---|---:|---:|---:|---:|---:|---:|---:|
| git_clone (ms) | 73.74 | 79.90 | 75.34 | 84.58 | 0.98× | 13.56 | 13.27 |
| mount (ms) | 277.04 | 291.57 | 161.65 | 174.55 | 1.71× | 3.61 | 6.19 |
| idle_cpu (percent) | 0.127 | 0.143 | 0.067 | 0.072 | 1.90× | — | — |
| idle_rss (MiB) | 41.18 | 41.36 | 17.25 | 17.37 | 2.39× | — | — |
| first_read (ms) | 80.76 | 110.34 | 5.77 | 7.85 | 14.00× | 49.53 | 693.23 |
| warm_read (ms) | 400.07 | 500.91 | 47.76 | 55.08 | 8.38× | 79.99 | 670.03 |
| random_read (ms) | 107.22 | 119.55 | 31.56 | 46.78 | 3.40× | 9550.75 | 32444.59 |
| history (ms) | 6.34 | 9.03 | 2.78 | 3.25 | 2.28× | 1894.04 | 4309.19 |
| list (ms) | 13.45 | 17.95 | 13.15 | 14.42 | 1.02× | 2379.51 | 2434.15 |
| stat (ms) | 90.22 | 97.64 | 152.85 | 179.54 | 0.59× | 11349.49 | 6699.50 |
| single_io (ms) | 25.12 | 35.94 | 18.45 | 35.88 | 1.36× | 39.81 | 54.21 |
| single_push (ms) | 353.11 | 380.63 | 343.19 | 367.64 | 1.03× | 2.83 | 2.91 |
| batch_io (ms) | 601.35 | 719.81 | 570.38 | 620.84 | 1.05× | 106.43 | 112.21 |
| batch_push (ms) | 967.57 | 1113.84 | 954.23 | 984.98 | 1.01× | 66.15 | 67.07 |
| mixed_io (ms) | 295.75 | 341.80 | 302.82 | 359.11 | 0.98× | 1839.42 | 1796.47 |
| mixed_push (ms) | 650.55 | 708.53 | 647.15 | 690.85 | 1.01× | 49.19 | 49.45 |
| cpu (ms) | 985.00 | 1080.00 | 350.00 | 370.00 | 2.81× | — | — |
| peak_rss (MiB) | 44.04 | 44.27 | 19.25 | 19.38 | 2.29× | — | — |
| unmount (ms) | 335.87 | 348.38 | 43.60 | 48.70 | 7.70× | 2.98 | 22.93 |

### 12288 documents and 384 commits

| Metric | python median | python p95 | rust median | rust p95 | python / rust | python per s | rust per s |
|---|---:|---:|---:|---:|---:|---:|---:|
| git_clone (ms) | 497.82 | 670.54 | 487.08 | 640.93 | 1.02× | 2.01 | 2.05 |
| mount (ms) | 1183.15 | 1664.27 | 1003.35 | 1317.55 | 1.18× | 0.85 | 1.00 |
| idle_cpu (percent) | 0.132 | 0.170 | 0.113 | 0.164 | 1.17× | — | — |
| idle_rss (MiB) | 56.60 | 56.88 | 32.60 | 32.85 | 1.74× | — | — |
| first_read (ms) | 73.89 | 104.69 | 6.94 | 9.82 | 10.65× | 54.13 | 576.42 |
| warm_read (ms) | 405.36 | 516.01 | 53.79 | 83.84 | 7.54× | 78.94 | 594.91 |
| random_read (ms) | 111.89 | 167.08 | 35.14 | 61.36 | 3.18× | 9151.53 | 29143.39 |
| history (ms) | 6.56 | 11.22 | 2.79 | 7.16 | 2.35× | 1830.08 | 4305.03 |
| list (ms) | 14.62 | 31.12 | 12.55 | 35.59 | 1.17× | 2188.07 | 2549.33 |
| stat (ms) | 112.12 | 162.53 | 152.59 | 301.55 | 0.73× | 9132.96 | 6710.76 |
| single_io (ms) | 11.32 | 34.30 | 28.15 | 61.02 | 0.40× | 88.32 | 35.52 |
| single_push (ms) | 447.98 | 489.39 | 454.25 | 512.94 | 0.99× | 2.23 | 2.20 |
| batch_io (ms) | 615.72 | 735.35 | 567.65 | 638.80 | 1.08× | 103.94 | 112.75 |
| batch_push (ms) | 1086.88 | 1234.07 | 1038.72 | 1129.60 | 1.05× | 58.88 | 61.61 |
| mixed_io (ms) | 302.67 | 340.53 | 290.99 | 333.60 | 1.04× | 1797.33 | 1869.50 |
| mixed_push (ms) | 732.92 | 825.57 | 710.76 | 781.95 | 1.03× | 43.66 | 45.02 |
| cpu (ms) | 1265.00 | 1610.00 | 600.00 | 760.00 | 2.11× | — | — |
| peak_rss (MiB) | 62.13 | 62.57 | 37.85 | 37.97 | 1.64× | — | — |
| unmount (ms) | 502.40 | 593.85 | 263.56 | 346.57 | 1.91× | 1.99 | 3.79 |

## Regressions and follow-up

**Metadata.** Version 2.0.1 sets both FUSE entry and attribute timeouts to zero. The Python mount leaves them at libfuse defaults. The small test revisits 128 files, so it particularly rewards kernel cache hits. Rust took 195.43 ms versus 16.88 ms there. On the large fixture the corresponding medians were 152.59 ms and 112.12 ms.

This earlier build added `metadata_timeout` in seconds from zero to one, with a default of zero. See the [subsequent checkout invalidation measurements](benchmarks/memory/invalidation.md) for the updated Linux read-only default.

The [separate experiment](benchmarks/metadata.csv) compares the same candidate binary built with Rust 1.91.1, toggling just this option. It ran one warmup and four alternating pairs per size. The medium lookup median fell from 170.12 ms to 33.40 ms. The candidate results are excluded from all 2.0.1 comparisons. The small and medium follow-up runs overlapped some of the WordPress work. With only four pairs these ratios are exploratory.

| Documents | Default median / p95 (ms) | One second median / p95 (ms) | Default / cached | Default calls/s | Cached calls/s |
|---|---:|---:|---:|---:|---:|
| 128 | 258.69 / 338.28 | 8.46 / 9.39 | 30.57× | 3,958 | 120,995 |
| 1,536 | 170.12 / 182.87 | 33.40 / 38.30 | 5.09× | 6,019 | 30,658 |
| 12,288 | 159.85 / 201.79 | 32.80 / 35.91 | 4.87× | 6,406 | 31,219 |

**Single writes and concurrency.** Replacing one file was slower in Rust on small and large fixtures and faster on medium. With the quiet period and push included the median differences were under 3%. The small and medium mixed I/O medians also regressed slightly. Both implementations sync the working file on close. A diagnostic strace of ten sequential README replacements per implementation recorded 20 fsync calls per engine with variable latency. Shell redirection can close multiple descriptors for one write. The [trace samples](benchmarks/fsync.csv) are from a separate one-file repository. They do not establish the cause of the timing difference. Enabling the cache did not consistently improve single writes. We retained the durability behavior. Other differences include the Rust filesystem lock and the two libgit2 versions.

## Git transport control

The main comparison uses local paths, eliminating network transit. I/O rows stop before waiting for a push. An independent [transport experiment](benchmarks/transport.csv) runs the Git CLI without GitFS against disposable copies of the same fixtures, alternating file:// and git:// to an isolated loopback daemon. It uses one warmup pair and six measured pairs per size. Each run verifies a clean clone of the seed head, commits one README edit, times the push and checks parent, tree and contents. Rates are clones or pushes per second.

On medium repositories the median TCP clone took 57.62 ms longer and the median TCP push took 40.31 ms longer. This captures daemon and protocol effects on localhost. SSH, Internet latency and hosting providers are outside this control. Subtracting these values from GitFS timings would mix Git CLI and libgit2 measurements.

### 128 documents and 12 commits

| Metric | file median | file p95 | tcp median | tcp p95 | file / tcp | file per s | tcp per s |
|---|---:|---:|---:|---:|---:|---:|---:|
| clone (ms) | 108.61 | 115.22 | 153.55 | 161.85 | 0.71× | 9.21 | 6.51 |
| push (ms) | 14.78 | 16.99 | 55.32 | 56.94 | 0.27× | 67.66 | 18.08 |

### 1536 documents and 96 commits

| Metric | file median | file p95 | tcp median | tcp p95 | file / tcp | file per s | tcp per s |
|---|---:|---:|---:|---:|---:|---:|---:|
| clone (ms) | 220.52 | 237.25 | 278.14 | 289.56 | 0.79× | 4.53 | 3.60 |
| push (ms) | 14.54 | 15.73 | 54.85 | 56.78 | 0.27× | 68.78 | 18.23 |

### 12288 documents and 384 commits

| Metric | file median | file p95 | tcp median | tcp p95 | file / tcp | file per s | tcp per s |
|---|---:|---:|---:|---:|---:|---:|---:|
| clone (ms) | 1040.90 | 1106.56 | 1081.51 | 1124.73 | 0.96× | 0.96 | 0.92 |
| push (ms) | 17.61 | 21.32 | 59.49 | 60.53 | 0.30× | 56.79 | 16.81 |

## Reproduction

Use an isolated Ubuntu 24.04 amd64 host with /dev/fuse, FUSE 3, Git, curl, iproute2, util-linux, build-essential, python3-venv and rustc 1.75 or later. Run from a full checkout of this branch as a user allowed to mount and write /var/lib/gitfs. The reference run used root. Use a fresh directory on the same filesystem for each run. The harness requires Linux with CLK_TCK=100 and paths without spaces or commas. The install step changes the system GitFS package.

```bash
set -euo pipefail
out=$(mktemp -d /var/tmp/gitfs-XXXXXX)
mkdir "$out/legacy"
git archive 6c27079dcacd5f6c3d3d5933ce08e4740cf517f9 gitfs pyproject.toml README.md LICENSE |
  tar -x -C "$out/legacy"
python3 -m venv "$out/py"
"$out/py/bin/pip" install "$out/legacy" pygit2==1.21.0 cffi==2.1.1 pycparser==3.12 \
  sentry-sdk==3.1.0 urllib3==2.8.1 certifi==2026.11.20
sudo script/demo.sh --install
sudo mkdir -p /var/lib/gitfs
rustc --edition 2021 -O benchmarks/fuse.rs -o "$out/bench"
rustc --edition 2021 -O benchmarks/report.rs -o "$out/report"
cd "$out"
git clone --bare --single-branch -b master https://github.com/vtemian/WordPress.git WordPress.git
# Pin only the fresh disposable clone if the fork has advanced.
git -C WordPress.git update-ref refs/heads/master aa85e6640dfae24653c34d58bfa7a18a1ae28df7
WORDPRESS_SEED=WordPress.git ./bench ./py/bin/gitfs /usr/bin/gitfs wordpress-run 10 >wordpress.csv
./report wordpress.csv 10
./bench ./py/bin/gitfs /usr/bin/gitfs mounts 10 >results.csv
./report results.csv 10
sudo unshare -n bash -ec 'ip link set lo up; ./bench --transport - transport 6' >transport.csv
./report transport.csv 6
```

For the cache control, build this branch with `cargo build --release --locked` in the source directory using the project toolchain. From the output directory run `./bench --metadata /absolute/path/to/target/release/gitfs cache 4 >metadata.csv` and `./report metadata.csv 4`. To inspect close latency separately, prefix each foreground mount with `strace -f -T -yy -e trace=fsync,fdatasync` and use Bash echo redirection to overwrite README.md ten times at half-second intervals. The timing CSVs contain the integer round, implementation, metric, measured value, unit and work count. The reporter skips warmups and rejects missing rounds and duplicate samples.

## Background fetching during writes

On December 16, 2026, the development build detected an incoming commit **while the writer was open in all 10 measured trials**. GitFS 2.1.0 detected it after close in all 10. The checkout waited for close and the quiet period in both builds. Median time to read the incoming bytes increased by 0.77 ms, within the variation between runs.

| From completion of the peer push | 2.1.0 median | 2.1.0 p95 | Development median | Development p95 |
|---|---:|---:|---:|---:|
| Tracking ref updated | 1,174.84 ms | 1,191.67 ms | 125.88 ms | 126.45 ms |
| Local writer closed | 1,015.11 ms | 1,035.70 ms | 1,017.03 ms | 1,023.96 ms |
| Remote edit readable in current/ | 1,178.86 ms | 1,197.76 ms | 1,179.63 ms | 1,189.37 ms |

[Raw timings](benchmarks/visibility.csv) · [Rust workload](benchmarks/visibility.rs)

Bastion ran Ubuntu 24.04.2, kernel 6.8.0-60-generic and Git 2.43.0 on an AMD Ryzen 5 3600. The baseline was the [Ubuntu 24.04 amd64 package](https://github.com/vtemian/gitfs-builder/releases/tag/v2.1.0-ppa79). The candidate was a release build of `b344120`. Each trial mounted a fresh local bare clone of the 128-document, 12-commit fixture through kernel FUSE. Round zero warmed both builds. Ten measured pairs alternated order on the same host with warm OS caches. The p95 is the nearest rank, the maximum of ten measurements.

Both builds used 150 ms for the active and idle poll intervals and the commit quiet period. A peer changed README.md while a local writer kept a separate file open for one second after the push, writing 50 bytes in 50 calls. The harness sampled the tracking ref and reopened README.md with a 2 ms sleep between samples. It checked the original bytes until checkout, the incoming commit as a merge parent, both final files on the remote, and clean unmount. No manual sync was requested.

The 9.33× difference in median detection time depends on the writer duration and polling interval. The default active interval is 30 seconds. The local remote excludes internet latency. Earlier detection costs additional fetches while writers stay open.

To reproduce on Linux, set `BASELINE` to the extracted 2.1.0 executable and build the candidate with the project toolchain. The run directory must be new.

```sh
cargo build --release --locked
out=$(mktemp -d)
rustc --edition 2021 -O benchmarks/fuse.rs -o "$out/bench"
GITFS_VISIBILITY=1 "$out/bench" "$BASELINE" target/release/gitfs "$out/run" 10 > "$out/visibility.csv"
```
