# Handling file capability probes on writable GitFS mounts

The [next experiment](writable-ioctl.md) removes recurring capability probes by moving search to a directory ioctl, now the default on writable Linux mounts.

The [Linux change](../../src/fuse/linux/entries.rs) saved a median **3.27 µs per 1 KiB save on tmpfs** on Bastion. The clearest gain came from writing 100 notes on one logical CPU. All 12 mount pairs were faster, with a median saving of **1.35 µs per note**. On ext4 the observed median increased by **19.27 µs** across two runs, about 0.23% of an 8.28 ms save. We did not measure a consistent disk speedup.

## What changed

The [original experiment](writable-bastion.md#how-much-is-change-tracking) found that Linux checked for file capabilities on truncate and write. GitFS does not expose file capabilities. On writable indexed mounts with libfuse custom I/O, GitFS now answers the exact size probe directly with `ENODATA`. This avoids path resolution, worker dispatch and locking the checkout. The kernel still sends the requests. [Linux 6.8 disables all extended attribute reads on the connection after ENOSYS](https://github.com/torvalds/linux/blob/v6.8/fs/fuse/xattr.c#L47-L84), which would also disable search.

We counted requests in [separate traces](results/writable-capability/requests.csv). Each indexed mount handled 2,604 writes. All 5,187 capability probes originally reached the high-level callback. After the change we counted 5,187 direct replies on `/dev/fuse` with distinct request IDs and no capability probes in the high-level log. Both versions served 1,031 search requests through the regular handler. The unindexed control still received only one capability probe.

## Two warm indexes, same edits

Each trial used an original daemon (`ed20f3c`) and an optimized daemon (`0edfb6f`), each with an already built index. Both received the same writes and queries with the same CLI. Save order alternated by trial and mount order by pair. Each difference below is **optimized minus original** within a trial, then aggregated by median. Negative values mean less time. Save times include open, truncate, write and close. Git commit and push happened outside the timers.

| Backing store | Host CPU idle | Paired saves | Original, µs | Optimized, µs | Paired Δ, µs | 100 notes, Δ µs per note |
|---|---:|---:|---:|---:|---:|---:|
| [tmpfs](results/writable-capability/pair-tmpfs.csv) | 75.81% | 720 | 151.35 | 148.08 | −3.27 | −2.13 |
| [tmpfs, CPU 9](results/writable-capability/pair-pin.csv) | 77.31% | 720 | 115.06 | 113.58 | −1.50 | −1.35 |
| [ext4](results/writable-capability/pair-ext4.csv) | 70.79% | 240 | 8,324.52 | 8,353.46 | +47.08 | +4.54 |
| [ext4, roles reversed](results/writable-capability/reverse-ext4.csv) | 81.25% | 240 | 8,242.13 | 8,255.72 | −0.11 | +4.06 |

The second ext4 run swapped the two binaries in the harness. Pooling both runs with the signs aligned gave +77.43 µs when the original wrote first and −76.87 µs when the optimized version wrote first. The central 90% of all 480 paired differences ranged from −1.67 to +2.92 ms. Small changes on disk are difficult to separate from order effects and I/O variability.

The tmpfs single-save results were also sensitive to order. The 100-note batches were more consistent. Under normal scheduling 10 of 12 pairs were faster, and daemon CPU time fell by a median 2.74 µs per note. On CPU 9 the saving in elapsed time was 1.33 µs per note when the original wrote first and 1.37 µs when the optimized build wrote first. Daemon CPU time fell by 1.36 µs per note.

### First search after a save

These are median times in µs for the optimized daemon in the forward comparisons. The direct query starts after close and includes refreshing the changed note. The CLI numbers include client communication and, for the last column, process startup.

| Backing store | Direct | Direct p95 | Cached repeat | Resident CLI | New CLI |
|---|---:|---:|---:|---:|---:|
| ext4 | 84.34 | 130.85 | 20.85 | 137.11 | 2,629.06 |
| tmpfs | 45.50 | 66.70 | 14.55 | 72.95 | 1,914.86 |
| tmpfs, CPU 9 | 35.81 | 51.89 | 10.14 | 67.16 | 1,824.04 |

## Cost of enabling search

We also repeated the [original on/off benchmark](writable-bastion.md) for each build. These figures compare a warm index with an unindexed mount of **the same build**. Each column gives the median paired difference per single save in µs.

| Backing store | Original | Optimized |
|---|---:|---:|
| ext4 | [+23.54](results/writable-capability/ext4-before.csv) | [+38.88](results/writable-capability/ext4-after.csv) |
| tmpfs | [+31.81](results/writable-capability/tmpfs-before.csv) | [+31.25](results/writable-capability/tmpfs-after.csv) |
| tmpfs, CPU 9 | [+22.39](results/writable-capability/pin-before.csv) | [+24.51](results/writable-capability/pin-after.csv) |

We used four blocks per storage type in original, optimized, optimized, original order. Each block contained two ext4 pairs or six tmpfs pairs. Each file joins the two blocks for that build, labeled `a` and `b` in the load log, with consecutive pair numbers. [Host load](results/writable-capability/load.csv) varied between blocks, especially on CPU 9. Use the [simultaneous pairs](results/writable-capability/load-paired.csv) above to estimate the change between builds.

## Reproduce

We used Bastion's [previous setup](writable-bastion.md#host-load-and-checks) on December 19, 2026. All 88 timed pairs passed the [workload checks](writable-index.md#setup-and-checks), including exact search results, matching Git trees and `git fsck --full`. Debug traces were excluded. The 32 direct comparison pairs used the [updated harness](index/writable.rs) at `f70e813`. It validates queries on both sides and records search latency for the command-line binary.

Build both revisions with `cargo build --release --locked` in separate checkouts. From the updated harness checkout, set `before` and `after` to absolute paths to the respective executables. Use an ext4-backed temporary directory for the disk runs. For tmpfs and CPU affinity use the [private mount instructions](writable-bastion.md#reproduce) with 12 pairs and the same control variable.

```bash
lab=benchmarks/memory
sudo env WRITABLE_PAIRS=4 WRITABLE_CONTROL="$before" "$lab/run" writable-index "$after" > pair-ext4.csv
sudo env WRITABLE_PAIRS=4 WRITABLE_CONTROL="$after" "$lab/run" writable-index "$before" > reverse-ext4.csv
python3 "$lab/index/writable.py" --pairs 4 pair-ext4.csv reverse-ext4.csv
```

To compare with the archived Bastion runs, summarize the checked-in files separately.

```bash
data="$lab/results/writable-capability"
python3 "$lab/index/writable.py" --pairs 4 "$data"/{pair-ext4,reverse-ext4,ext4-before,ext4-after}.csv
python3 "$lab/index/writable.py" "$data"/{pair-tmpfs,pair-pin,tmpfs-before,tmpfs-after,pin-before,pin-after}.csv
```

In the CSVs, `off` means the control and `on` the command-line binary. Negate the reverse run's `write_delta` and swap its order labels before pooling individual trials. Pool `rewrite`, `stdin` and `single` for the `one_save` metric and divide `batch100` by 100 for per-note times. For request counts, wrap the [debug run](writable-bastion.md#reproduce) in `strace -qq -f -s 16 -xx -e trace=write -P /dev/fuse` and count successful 16-byte replies with error −61 alongside the libfuse logs.
