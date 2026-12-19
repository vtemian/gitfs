# Writable search on Bastion

These results use xattr search. The [follow-up comparison](writable-capability.md) measures the Linux change that answers `security.capability` probes before resolving the file path. The [current writable default](writable-ioctl.md) uses ioctl to avoid recurring probes.

On native Linux, enabling search added a median **55 µs per 1 KiB save on ext4** and **25 µs on tmpfs** in the quieter runs. The first direct search after the save took **89 µs on ext4** and **42 µs on tmpfs**, including the incremental refresh. The ext4 write difference was small relative to an 8.35 ms baseline and varied with write order.

GitFS [marks changed files](../../src/search.rs) as the application writes them. The next query reads those files. In isolation, marking a single file took **under 0.2 µs of thread CPU time**. The Linux mount also handled extra requests from the kernel when search was enabled.

## What the writer pays

Each trial saved identical contents through two writable mounts. We timed open, truncate, write and close, then subtracted the control time from the indexed time **within each trial**. The median of those differences can differ from subtracting the two medians. The three single-save cases contributed 60 paired saves per mount pair. The index was already built on the queried mount.

| Quieter run | Host CPU idle | Paired saves | Off, µs | On, µs | Paired Δ, µs | Off writes first, Δ µs | On writes first, Δ µs |
|---|---:|---:|---:|---:|---:|---:|---:|
| [ext4](results/writable-bastion/repeat-ext4.csv) | 52.73% | 240 | 8,349.56 | 8,558.95 | +55.12 | +122.75 | +1.34 |
| [tmpfs](results/writable-bastion/repeat-tmpfs.csv) | 78.20% | 720 | 115.69 | 136.73 | +24.56 | +33.87 | +8.25 |
| [tmpfs, CPU 9](results/writable-bastion/repeat-pinned.csv) | 76.95% | 720 | 92.96 | 111.94 | +20.37 | +28.93 | +11.17 |

All 28 mount pairs in this table had a positive median difference. On ext4 the p95 of the paired differences was 5.82 ms. Scheduling and disk variability make a fixed per-save penalty hard to infer. On tmpfs the p95 was 73.78 µs with normal scheduling and 49.39 µs pinned.

### How much is change tracking?

In [separate debug runs](results/writable-bastion/requests.csv), each mount handled 2,604 writes. With search off, the [FUSE handler](../../src/fuse.rs) returned `ENOSYS` to the first `security.capability` request and we saw no further requests for that attribute. With search configured it returned `ENODATA` and we saw **5,187** such requests, even on a mount that never served a query. The 1,031 search requests on the queried mount were counted separately.

We repeated the tmpfs comparison with `search_index` configured on both mounts. The control never received a query, so it handled the same capability requests without building an index. The table shows median paired differences in µs per note. The batch column divides each 100-note write difference by 100.

| Scheduling | Control | Host CPU idle | One save | 100 distinct notes, per note |
|---|---|---:|---:|---:|
| Default | Off | 78.20% | +24.56 | +24.90 |
| Default | [Configured, never queried](results/writable-bastion/cold.csv) | 77.45% | +7.93 | +0.82 |
| CPU 9 | Off | 76.95% | +20.37 | +20.13 |
| CPU 9 | [Configured, never queried](results/writable-bastion/cold-pinned.csv) | 75.15% | +4.36 | +0.39 |

This points to extra FUSE traffic as a contributor. The runs were sequential and the remaining difference still depended on order. With the configured control and default scheduling, the single-save difference was +22.37 µs when the control wrote first and −9.25 µs when it wrote second.

The [CPU benchmark](index/cpu.rs) replayed two `Index::modified` calls per save for truncate and write, with metadata already available. It subtracted a matching loop without those calls and excluded FUSE, disk access and the later refresh. Over 24 measured rounds, the median cost was 146.5 ns with one cached answer and 178.6 ns with four in the [first run](results/writable-bastion/notifications.csv). The [repeat](results/writable-bastion/notifications-repeat.csv) gave 127.4 ns and 160.5 ns respectively.

## How soon the edit is searchable

Times below are **median / p95 in µs** in the quieter runs with the control off. The first search started immediately after the indexed save. Direct reads used the open directory descriptor. CLI timings include communication with the client. A fresh process also pays startup cost.

| Query after a change | ext4 | tmpfs | tmpfs, CPU 9 |
|---|---:|---:|---:|
| One rewrite, direct | 88.73 / 430.94 | 42.01 / 58.47 | 34.50 / 44.13 |
| Incremental refresh within that query, estimated | 70.28 / 416.60 | 26.83 / 41.10 | 22.98 / 32.39 |
| Immediate cached repeat | 20.78 / 57.00 | 14.44 / 22.43 | 10.21 / 15.19 |
| Replace via rename | 98.54 / 150.30 | 58.40 / 87.52 | 49.86 / 60.88 |
| Rewrite the same note 10 times | 77.67 / 622.00 | 37.55 / 48.94 | 33.21 / 43.24 |
| Rewrite 10 different notes | 226.49 / 369.74 | 157.45 / 195.29 | 152.87 / 175.34 |
| Rewrite 100 different notes | 1,832.41 / 3,925.27 | 1,354.46 / 1,674.96 | 1,352.43 / 1,503.09 |
| One rewrite, resident `gitfs search --stdin` | 131.82 / 943.39 | 75.03 / 115.69 | 68.56 / 86.63 |
| One rewrite, new CLI process | 2,270.49 / 6,741.14 | 2,012.95 / 2,892.91 | 1,999.98 / 2,225.52 |

To estimate refresh, we subtracted the time for the same query after evicting its cached answer with four other requests. That control runs later and may benefit from warmer caches. The first ever query on a mount, including the initial build over 1,000 notes, took a median 14.88 ms on ext4 and 13.13 ms on tmpfs with default scheduling.

## Host load and checks

On December 19, 2026 Bastion ran Ubuntu 24.04.2, Linux 6.8.0-60-generic on a Ryzen 5 3600 with 12 logical CPUs. GitFS 2.5.0 used the release build from `c75a72b`, Rust 1.100.1, libfuse 3.14.0 and Git 2.43.0. Pinning kept both daemons and the client on logical CPU 9 with the default worker pool. Other processes could use that CPU.

The [first ext4 run](results/writable-bastion/ext4.csv) started with a load average of 53.77. In pairs 1–4 the CPU was 0.11–2.91% idle and the first direct search took a median 119.91 µs. In pairs 5–12 it was 29.55–50.00% idle and the median fell to 90.24 µs. The paired save difference for the full run was +51.46 µs. The initial [tmpfs](results/writable-bastion/tmpfs.csv) and [pinned tmpfs](results/writable-bastion/pinned.csv) runs had 43.53% and 43.45% idle CPU and differences of +30.89 µs and +25.32 µs.

The [initial](results/writable-bastion/load.csv) and [repeat](results/writable-bastion/load-repeat.csv) load logs cover the entire host. Idle and I/O wait are separate shares of the first eight CPU tick counters in `/proc/stat`. Pressure is the change in `some total` from `/proc/pressure/cpu` divided by elapsed microseconds. Segments ended at each pair's last output row and include setup or teardown. Totals span the CSV header through process exit.

The [same workload and checks as on Docker](writable-index.md#setup-and-checks) ran on 88 timed mount pairs, with one warmup and 20 measured rounds of seven cases per pair. All 12,320 trials checked exact search results and the revision token. Commit and push to local bare remotes happened on unmount, outside the timers. The runner verified matching final trees and `git fsck --full` on both remotes.

## Reproduce

Follow the [Linux setup](writable-index.md#reproduce) outside `/tmp`. For the disk runs use ext4 for the lab's temporary directory. The first disk run used 12 pairs and the repeat used four. Choose an allowed logical CPU for the pinned runs.

```bash
cargo build --release --locked
lab=benchmarks/memory
sudo env WRITABLE_PAIRS=4 "$lab/run" writable-index "$PWD/target/release/gitfs" > repeat-ext4.csv
for control in off cold; do
  for cpu in all 9; do
    sudo unshare --mount --propagation private bash -ec '
      mount -t tmpfs -o size=768M tmpfs /tmp
      affinity=()
      if [ "$2" != all ]; then affinity=(taskset -c "$2"); fi
      export WRITABLE_CONTROL="$1" WRITABLE_PAIRS=12
      "${affinity[@]}" benchmarks/memory/run writable-index "$PWD/target/release/gitfs"
    ' bash "$control" "$cpu" > "tmpfs-$control-$cpu.csv"
  done
done
"$lab/build-index-host" index-cpu
target/release/index-cpu --writes > notifications.csv
```

For request counts run a separate pair with `WRITABLE_PAIRS=1 WRITABLE_TRACE=1`. Count `grep -c '^getxattr .* security.capability '` in each `write-1-*/*/host.log` under the printed lab directory before leaving the temporary mount namespace. Debug output changes the timings.

To recompute the tables from the archived CSVs, run these commands from the repository root. The `off` fields always describe the control, including in the two `cold` files.

```bash
report=benchmarks/memory/index/writable.py
data=benchmarks/memory/results/writable-bastion
python3 "$report" --pairs 4 "$data/repeat-ext4.csv"
python3 "$report" "$data"/{ext4,tmpfs,pinned,repeat-tmpfs,repeat-pinned,cold,cold-pinned}.csv
python3 "$report" --select-pairs 5,6,7,8,9,10,11,12 "$data/ext4.csv"
python3 "$report" --notifications "$data"/notifications*.csv
```
