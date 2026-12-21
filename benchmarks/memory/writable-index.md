# Search after a write on Linux

See the [native Linux results on Bastion](writable-bastion.md) for ext4, a quieter host and a separate control for FUSE extended attribute requests.

For an agent that repeatedly edits and searches memory, keep `gitfs search --stdin` open. On Docker's overlay filesystem, the median time from a completed 1 KiB save to the first search result was **0.81 ms** with the resident CLI and **5.55 ms** with a fresh process. Through the directory extended attribute directly, it was **0.34 ms**, including an estimated **0.11 ms** for incremental refresh.

The first query on a new mount built the index over 1,000 notes in **25.83 ms** on overlay. Ten rewrites of the same note before searching had a similar refresh cost to one edit. Editing 100 distinct notes increased the median first search to **2.50 ms**.

## First query after a save

Each cell shows **median / p95 in microseconds**. The timer starts after the last close or rename. The first five rows use the [production Linux reader](../../src/search/reader.rs) with an open directory descriptor. The CLI rows each follow one rewrite and include process communication and JSON validation.

| Change or client | [Overlay](results/writable-index/overlay.csv) | [tmpfs](results/writable-index/tmpfs.csv) | [tmpfs, one vCPU](results/writable-index/pinned.csv) |
|---|---:|---:|---:|
| Rewrite one note | 338.4 / 2,372.5 | 229.4 / 2,651.0 | 23.5 / 55.8 |
| Replace one note via rename | 601.5 / 2,666.2 | 345.5 / 3,303.2 | 25.8 / 60.3 |
| Rewrite the same note 10 times | 296.5 / 1,738.4 | 167.8 / 2,119.0 | 19.4 / 48.2 |
| Rewrite 10 different notes | 470.2 / 1,755.5 | 294.0 / 2,021.8 | 100.6 / 206.8 |
| Rewrite 100 different notes | 2,503.1 / 6,966.6 | 1,680.0 / 4,198.2 | 923.6 / 1,895.8 |
| Resident CLI with `--stdin` | 812.3 / 5,635.2 | 635.9 / 5,524.7 | 53.2 / 121.7 |
| New CLI process per search | 5,548.0 / 14,368.7 | 4,706.0 / 15,069.7 | 1,627.9 / 3,946.5 |

On overlay, an immediate repeat of the direct query took **183.2 µs** at the median. Adding the measured save and first direct query within each trial gave a median of **6.12 ms**. Commit, push and remote visibility were outside the timed interval.

## Cost of updating the index

GitFS marks the affected files during a write. The next search refreshes those files before matching the query. To estimate that extra work, we repeated the same query after evicting its cached answer with four distinct requests. We subtracted this warm, uncached time from the first search **within each trial**. The control always runs later and can benefit from warmer filesystem and processor caches.

The table reports median paired differences in **µs of elapsed time / µs of GitFS process CPU time**. The process clock covers all daemon threads, including any overlapping file release work. It excludes the client. A thread can run on a different CPU from the client.

| Pending changes | Overlay | tmpfs | tmpfs, one vCPU |
|---|---:|---:|---:|
| One rewrite | 106.3 / 88.8 | 75.5 / 50.4 | 18.2 / 17.2 |
| One replacement via rename | 341.8 / 119.4 | 160.1 / 67.5 | 20.7 / 19.1 |
| Same note 10 times | 120.9 / 97.1 | 56.8 / 48.3 | 14.4 / 13.5 |
| 10 distinct notes | 296.5 / 232.3 | 139.7 / 149.5 | 95.4 / 94.7 |
| 100 distinct notes | 2,067.8 / 1,943.4 | 1,311.8 / 1,296.1 | 918.5 / 913.8 |

## Cost on the write path

Each trial wrote identical data through two writable mounts of the same build. Only one enabled `search_index=memory/archive`. We pooled the three cases that save one note before using different search clients. The write timer includes opening, truncating, writing and closing the file. The paired difference is the median of indexed time minus control time within each pair of saves. It can differ from subtracting the two column medians.

| Storage | Paired saves | Index off, µs | Index on, µs | Paired difference, µs | Pairs with a positive median |
|---|---:|---:|---:|---:|---:|
| Overlay | 240 | 6,411.0 | 6,180.3 | −97.0 | 1 of 4 |
| tmpfs | 720 | 855.0 | 1,079.4 | +72.6 | 7 of 12 |
| tmpfs, one vCPU | 720 | 57.3 | 56.4 | +6.0 | 12 of 12 |

**The write measurements are sensitive to scheduling.** Even on one vCPU the difference was +13.5 µs when the control wrote first and −5.9 µs when the indexed mount wrote first. These data cannot establish a fixed cost per write or a speed benefit from indexing. The refresh estimate for one rewrite was positive in all 28 mount pairs.

## Setup and checks

- The [runner](index/writable.rs) used the [memory fixture](lab.rs) on real, writable FUSE 3 mounts. Each note was 1,024 bytes. The local bare Git remotes, private checkouts and mount points lived on the indicated backing store. The host process accessed the mount directly as root.
- Each pair had one warmup round and 20 measured rounds in a fixed order. The mount creation order alternated by pair and the save order alternated by trial. There were 80 measured trials per case on overlay and 240 in each tmpfs run. The [summarizer](index/writable.py) pools these trials and uses nearest-rank p95. Each cold reading is the first index query on a new mount with potentially warm OS caches.
- The query `escalate to payments` alternated between 10 and 11 hits. Every search checked the entire sorted result. A unique revision token checked all filenames in the latest batch. The three other eviction requests had to return empty arrays.
- Background timeouts were 300 seconds. The runner verified unchanged Git heads before unmount, one subsequent commit per remote, matching final Git trees and a successful `git fsck --full` on each remote.
- The release build used GitFS source from `b4aba6a` with the harness at `135ddfc`, Rust 1.100.1, Git 2.39.5, libfuse 3.14.0 and Debian 12 on Linux 6.12.76-linuxkit arm64. Docker Desktop had eight virtual CPUs on an Apple M1 Max. The host was heavily loaded, with one-minute load averages above 200 at run boundaries. The one-vCPU run kept the client and both daemons on the same virtual CPU. It still used the default GitFS worker pool.
- The runs were sequential. Storage and scheduling effects can vary between runs. These are local Linux results. macOS FSKit, network remotes and application startup beyond the CLI were outside this test.

## Reproduce

These runs used xattr search. The commands below select it explicitly for current GitFS builds. Omit `WRITABLE_TRANSPORT=xattr` for the original binaries, which predate the transport option. See the [writable ioctl comparison](writable-ioctl.md) for the current default.

Use a disposable Linux environment with root, a working `/dev/fuse`, permission to create private mount and network namespaces, and the [build dependencies](../../docs/usage.md). Run from the repository root outside `/tmp`. Choose an allowed CPU for `taskset`. The overlay command uses the environment's normal `/tmp` backing store.

```sh
cargo build --release --locked
lab=benchmarks/memory
sudo env WRITABLE_TRANSPORT=xattr WRITABLE_PAIRS=4 "$lab/run" writable-index "$PWD/target/release/gitfs" > overlay.csv

for mode in tmpfs pinned; do
  sudo env WRITABLE_TRANSPORT=xattr unshare --mount --propagation private bash -ec '
    mount -t tmpfs -o size=768M tmpfs /tmp
    affinity=()
    if [ "$1" = pinned ]; then
      affinity=(taskset -c 4)
    fi
    "${affinity[@]}" benchmarks/memory/run writable-index "$PWD/target/release/gitfs"
  ' bash "$mode" > "$mode.csv"
done

python3 "$lab/index/writable.py" --pairs 4 overlay.csv
python3 "$lab/index/writable.py" tmpfs.csv pinned.csv
```
