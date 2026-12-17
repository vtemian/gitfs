# What still happens on open and close

On December 17, 2026, we traced the [remaining file access cost](names.md) on Bastion. A warm search of 1,000 notes still opens and closes 1,001 files, including the preference file. **Linux handled every one of those opens and closes without a message to GitFS.** We found a second source of descriptor churn inside GitFS on first reads and metadata refreshes.

The [GitFS change](../../src/fs/probe.rs) cut first-scan latency by **9.6%** and latency after the default metadata timeout by **24.7%**. The latter is a small sample of four pairs. Warm results were mixed. We also tested a [kernel experiment](#diskless-kernel-experiment) in VMs to measure how much of the warm cost might be removable. Bastion kept its original kernel and installed package.

## Two different sets of descriptors

The [kernel trace](results/descriptors/kernel.csv) followed one warm search process using [bpftrace](descriptors/descriptor.bt). For both builds we counted 1,001 calls each to `fuse_open`, `fuse_flush` and `fuse_release`. Including the directory, we counted 1,002 calls each to `fuse_file_alloc`, `fuse_prepare_release` and `fuse_file_put`. Only one open went to `fuse_send_open` (the directory). We observed 14 calls to `fuse_simple_request` in total. The [daemon trace](results/descriptors/trace.csv) shows zero file OPEN, READ or FLUSH requests on the repeat search. Its debug log also had no file RELEASE requests.

Linux 6.8 still [allocates per-open state](https://github.com/torvalds/linux/blob/v6.8/fs/fuse/file.c#L59-L171) and [prepares release state](https://github.com/torvalds/linux/blob/v6.8/fs/fuse/file.c#L276-L333) when the server has disabled OPEN. Inside `fuse_flush` we counted 1,001 calls each to `write_inode_now` and `filemap_check_errors`. The counters measure checks on close. They do not measure disk writes. The [flush path](https://github.com/torvalds/linux/blob/v6.8/fs/fuse/file.c#L482-L512) checks the connection's disabled FLUSH flag after that work. Returning a per-open flag such as `FOPEN_NOFLUSH` would require an OPEN reply on a path that already skips OPEN.

Separately, [strace on the daemon](results/descriptors/backing.csv) found the following calls on the backing archive files. Counts exclude clone and setup. This run used a three-second metadata timeout and a 3.25-second pause.

| Search | Previous opens / closes / preads | New opens / closes / preads |
|---|---:|---:|
| First | 2,000 / 2,000 / 3,000 | 1,000 / 1,000 / 1,000 |
| Immediate repeat | 0 / 0 / 0 | 0 / 0 / 0 |
| After expiry | 1,000 / 1,000 / 1,000 | 0 / 0 / 0 |

When reporting file sizes, GitFS already reads small files to detect LFS pointers. Previously it reopened an ordinary file for the first READ, checked again for a pointer, then read the data. On eligible read-only Linux mounts with zero-message opens and LFS enabled, GitFS now saves the ordinary bytes once. Before serving them it rechecks the timeout, regular file type, device, inode, size and change timestamp. A later metadata lookup can reuse the ordinary-file classification if the identity still matches. Actual pointers follow the existing LFS path.

The cache clears before checkout and holds at most 1,024 entries with up to 1 MiB of payloads plus paths and bookkeeping. It holds no extra descriptors. The fixture's 1,024-byte notes fit the 120–1,024 byte pointer range and the whole archive fits in the cache. Larger files, working sets above the cap, writable mounts and LFS-disabled mounts should not be assumed to see these gains. Direct edits to the private backing tree bypass checkout notifications.

An [earlier prototype](results/descriptors/prototype/) discarded the classification with the bytes. Its first scan improved from 101.44 to 85.93 ms, but its 10 ms timeout scan regressed from 33.49 to 34.83 ms. That prompted us to keep the classification after consuming the bytes. Those exploratory runs are separate from the final comparisons below.

## Native results

Previous is `80938c1` and new is `d0f4bc7`. Times are median / nearest-rank p95 in milliseconds. Throughput is 1,000 notes divided by the unrounded new median in seconds. Wins count paired rounds with lower latency. The [reversed run](results/descriptors/compare-reverse.csv) swapped the binary arguments, so its raw `before` slot is the new build. Tables always show the actual versions.

| Scan | Previous | New | New notes/s | Median change | New wins |
|---|---:|---:|---:|---:|---:|
| [First on fresh mount](results/descriptors/fresh.csv) | 112.76 / 123.87 | 101.92 / 122.62 | 9,812 | −9.6% | 11/12 |
| [After 30.5 s](results/descriptors/long-reuse.csv) | 36.03 / 47.59 | 27.13 / 29.07 | 36,866 | −24.7% | 4/4 |
| [10 ms timeout](results/descriptors/compare.csv) | 41.00 / 49.90 | 31.30 / 39.77 | 31,947 | −23.6% | 22/24 |
| 10 ms, reversed | 38.58 / 49.58 | 31.81 / 37.46 | 31,439 | −17.6% | 21/24 |
| [Default, warm](results/descriptors/compare.csv) | 13.35 / 19.29 | 15.26 / 18.48 | 65,542 | +14.3% | 10/24 |
| Default, reversed | 12.84 / 16.25 | 12.46 / 16.65 | 80,270 | −3.0% | 12/24 |
| [After 1.2 s](results/descriptors/reuse.csv) | 14.05 / 19.45 | 14.56 / 17.62 | 68,679 | +3.6% | 7/12 |
| Immediate repeat after 1.2 s test | 15.06 / 21.61 | 12.32 / 18.16 | 81,152 | −18.2% | 8/12 |
| Immediate repeat after 30.5 s test | 11.26 / 17.54 | 11.77 / 12.53 | 84,947 | +4.6% | 1/4 |

The default timeout was 30 seconds. The [long trace](results/descriptors/long-trace.csv) confirmed that expiry refreshed directory metadata while file pages remained cached. The six-reader runs also included a plain checkout (10.80 / 12.50 ms initially, 10.53 / 15.71 ms reversed) and Ubuntu GitFS 2.2.0 (603.32 ms and 534.54 ms medians). A [names-only listing](results/descriptors/listing.csv) after 1.2 seconds took 4.82 / 11.52 ms before and 3.90 / 7.76 ms after. The immediate repeat took 3.53 / 5.45 and 3.29 / 5.89 ms.

### Why there is no warm speedup claim

The [initial profile](results/descriptors/profile.csv) isolated file operations. Each diagnostic collected paths first, read the files in enumeration order, then timed open, stat, read and close independently in a sorted pass. The original interleaved search ran separately. These medians come from distinct measurements and need not sum to elapsed search time.

| Median per 1,000 files (ms) | Plain checkout | Previous | New |
|---|---:|---:|---:|
| List names | 0.70 | 0.85 | 1.15 |
| Entire file loop | 7.27 | 8.25 | 8.37 |
| Open | 3.15 | 3.63 | 3.56 |
| Stat | 1.57 | 1.56 | 1.59 |
| Read | 1.17 | 1.07 | 1.08 |
| Close | 0.80 | 1.53 | 1.50 |

The largest remaining difference was close, about 0.70 microseconds per file. Neither GitFS build touched the backing files on a warm scan. We repeated the profile, swapping binary slots and including a control with the same previous binary in both slots. Each row has 48 measured pairs.

| End-to-end scan (ms) | Plain checkout | Previous | New or second control |
|---|---:|---:|---:|
| [Initial](results/descriptors/profile.csv) | 10.54 / 13.84 | 12.15 / 18.15 | 12.66 / 19.57 |
| [Same binary twice](results/descriptors/profile-aa.csv) | 10.32 / 13.92 | 14.56 / 18.55 | 14.28 / 17.27 |
| [Reversed](results/descriptors/profile-reverse.csv) | 10.33 / 15.14 | 13.92 / 19.30 | 13.85 / 18.98 |
| [Forward](results/descriptors/profile-forward.csv) | 10.29 / 13.12 | 13.84 / 17.51 | 11.98 / 16.80 |
| [Reversed again](results/descriptors/profile-reverse2.csv) | 9.96 / 13.76 | 13.68 / 19.36 | 13.19 / 17.33 |

The direction and size of the warm differences varied across runs. These results do not establish a repeatable improvement or rule out a warm regression.

## Diskless kernel experiment

We built upstream Linux 6.8 twice with the same minimal configuration and ran it in QEMU/KVM on Bastion. Only the [experimental patch](descriptors/guest/no-open.patch) differed. It skips release-record allocation for read-only regular files on read-only superblocks with OPEN disabled and writeback caching off. It retains an inode reference for outstanding users. With FLUSH also disabled and the superblock still read-only, it skips the writeback drain and keeps the mapping error check.

These are **guest-only measurements**. Each boot used two virtual CPUs, 768 MiB RAM, an in-memory root and no network or disk. The guest ran the same new GitFS binary on both kernels with 60-second sync intervals. We tested a same-size peer edit on each kernel, then alternated which kernel booted first across six pairs of fresh boots. In the [raw guest data](results/descriptors/guest.csv), both `before` and `after` are identical GitFS readers. We pooled their 96 measured observations within each boot and took the median of the six boot medians. The plain checkout contributed 48 observations per boot.

| Median per boot (ms) | Stock 6.8 | Patched 6.8 | Change | Patched wins |
|---|---:|---:|---:|---:|
| GitFS open | 1.430 | 1.356 | −5.2% | 6/6 |
| GitFS close | 0.510 | 0.410 | −19.6% | 6/6 |
| GitFS file loop | 3.262 | 3.094 | −5.1% | 6/6 |
| GitFS end-to-end search | 6.244 | 5.854 | −6.3% | 4/6 |
| Plain end-to-end search | 4.039 | 4.099 | +1.5% | 3/6 |

The experiment changed two kernel operations together. It does not isolate their individual effects. The modified kernel is for disposable tests only. We did not validate concurrent remounts, broad locking behavior, async I/O stress or memory pressure. No part of this patch is installed or required by GitFS.

## Other native checks

The [two-reader test](results/descriptors/search.csv) compared the new build with a plain checkout maintained by the periodic script. Handoff ends when the reader sees the updated note. Each cell is median / p95 in milliseconds over ten measured rounds.

| Operation | GitFS | Git script |
|---|---:|---:|
| [Automatic handoff](results/descriptors/handoff.csv) | 1,557.94 / 2,038.27 | 1,020.89 / 1,605.65 |
| [Explicit handoff](results/descriptors/flush.csv) | 17.34 / 26.10 | 53.95 / 67.68 |
| Two named files | 2.34 / 5.51 | 1.81 / 5.18 |
| Separate notes | 13.80 / 18.72 | 10.49 / 15.76 |
| Single TSV | 3.05 / 4.87 | 2.92 / 4.52 |

* The [checkout trace](results/descriptors/checkout.csv) showed one READ after a same-size edit. The agent verified the eleventh matching ID. A separate bind-mounted test verified 250 renames, 250 deletions, 250 file-to-directory changes and 250 same-size edits. A daemon mounted via `mount -t fuse.gitfs` synchronized a peer edit.
* The [disabled-cache and writable controls](results/descriptors/fallback.csv) each issued 1,001 READs per search. The [ignored SIGTERM control](results/descriptors/signal.csv) issued 1,001 OPENs while the normal build issued zero on repeat. All 88 Linux tests passed once serially and three times in parallel.
* All 30 [failure probes](results/descriptors/probes.csv) matched the previous outcomes and remote commit counts. We verified committed contents, parent history where relevant, tips and `git fsck --full` across 74 handoff and probe remotes. Another 67 scan repositories passed tree and integrity checks.
* One [15-second idle sample](results/descriptors/idle.csv) recorded 30 ms of combined reader and writer CPU for GitFS and 330 ms for the script at 10 ms resolution.

## Reproduction and limits

Bastion ran Ubuntu 24.04.2, Linux 6.8.0-60-generic, ext4, libfuse 3.14.0 and Git 2.43.0 on an AMD Ryzen 5 3600 with 12 logical CPUs. GitFS used rustc 1.91.1. We compiled the [lab](lab.rs) and [agent](agent.rs) once with rustc 1.75.0 and reused them. The runner below recompiles them outside the timed interval. The local bare remotes started from tree `f41ba2727622914d0e74d49eff0a4f9f7327a06d`. Each unprivileged search process had a read-only bind mount inside a chroot. We verified all ten matching IDs and 1,024,000 bytes. The sorted diagnostic also checked every filename and byte.

We excluded round zero. The profile also primed each reader first. Three- and six-reader tests rotated the starting reader and reversed direction after each cycle. Fresh mounts started with empty FUSE pages and warm backing storage. Setup and teardown were excluded. Native timed runs used one-second sync intervals. The separate syscall trace used 60 seconds. No network or inference latency is included. The host was shared and busy, with load averages sometimes above the logical CPU count. Some long-delay and diagnostic runs overlapped other checks. Compare within each run. With fewer than 20 samples nearest-rank p95 is the maximum.

Use the [runner prerequisites](README.md#reproduction-and-limits), Ubuntu package `2.2.0-1~ppa81~ubuntu24.04` at `/usr/bin/gitfs`, strace and bpftrace on a disposable Linux host with the probe symbols available. Run the following from the repository root.

```sh
set -eu
work=$(mktemp -d)
for rev in 80938c1 d0f4bc7; do
    mkdir "$work/$rev"
    git archive "$rev" Cargo.toml Cargo.lock src | tar -xf - -C "$work/$rev"
    cargo build --locked --release --manifest-path "$work/$rev/Cargo.toml" --target-dir "$work/$rev/target"
done
before="$work/80938c1/target/release/gitfs"
after="$work/d0f4bc7/target/release/gitfs"
run=benchmarks/memory/run
for mode in compare profile reuse trace fresh listing checkout; do
    sudo "$run" "$mode" "$before" "$after" >"$work/$mode.csv" 2>"$work/$mode.log"
done
for mode in trace reuse; do
    sudo env DELAY_MS=30500 "$run" "$mode" "$before" "$after" >"$work/long-$mode.csv"
done
for mode in search handoff flush probes idle; do
    sudo env PATH="$(dirname "$after"):$PATH" "$run" "$mode" >"$work/$mode.csv"
done
sudo "$run" profile "$before" "$before" >"$work/profile-aa.csv"
sudo "$run" profile "$after" "$before" >"$work/profile-reverse.csv"
sudo "$run" profile "$before" "$after" >"$work/profile-forward.csv"
sudo "$run" profile "$after" "$before" >"$work/profile-reverse2.csv"
sudo "$run" compare "$after" "$before" >"$work/compare-reverse.csv"
fixture=$(awk 'NR==1 {print $NF}' "$work/trace.log")
sudo benchmarks/memory/descriptors/trace "$fixture" "$before" "$after"
```

The [trace helper](descriptors/trace) prints cumulative backing-file counts per binary. Subtract the preceding row to obtain each pass. The kernel trace uses the single-word query `payments` and checks the same ten IDs.

For the optional guest experiment use an amd64 Ubuntu 24.04 host with KVM, QEMU x86, SeaBIOS, static BusyBox, cpio, a kernel build toolchain including flex, bison, bc, libelf and OpenSSL headers, and the [Linux 6.8 source archive](https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.8.tar.xz). The [runner](descriptors/guest/run) checks the source SHA-256 and prints its temporary results directory. It never installs a kernel. The last command summarizes the archived results. To summarize a new run, pass its guest.csv instead.

```sh
sudo benchmarks/memory/descriptors/guest/run /absolute/path/linux-6.8.tar.xz "$after" "$fixture"
python3 benchmarks/memory/descriptors/guest/summarize.py benchmarks/memory/results/descriptors/guest.csv
```
