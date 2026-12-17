# FUSE dispatch for long-lived searches

A dedicated Linux agent can add `singlethread` to an indexed mount. One thread then serves every FUSE request. The default still uses a worker pool, which lets other requests proceed during slow I/O. Both modes now compare the exact configured directory path once per lookup without parsing its components. Owner checks, checkout invalidation and the index algorithm are unchanged. Each query still makes a real filesystem request.

```sh
sudo mount -t fuse.gitfs -o ro,branch=main,search_index=memory/archive,singlethread \
  /srv/memory.git notes
sudo gitfs search --stdin notes/current/memory/archive
```

This requires the development build. On Bastion the system mount helper loaded the development binary inside a private mount namespace. We verified two streamed answers, a successful `sync --wait` and clean unmount. The installed GitFS 2.2.0 package was left unchanged. Keep the default for mixed traffic, especially if a read can download an LFS object.

## Where the time went

The [earlier result](resident.md) was 13.684 µs per query against 11.574 µs for the same index on a plain Git checkout, a gap of 18.2%. Both agents kept their connections open. The plain checkout used a persistent Unix socket service. A bare Git checkout has no such service.

A separate [instrumented run](results/dispatch/timings.csv) on the previous build took 16.19 µs end to end. Only 2.46 µs elapsed from returning from the daemon's FUSE read to entering the reply write. That included 1.90 µs in the GitFS callback, of which 1.12 µs was index search and JSON encoding. These are nested means from one diagnostic, including timing overhead. Daemon counters included one priming request in addition to the 50,000 timed calls. The rest includes kernel work, scheduling, copying and client checks. Both transports pay some of these costs.

Several FUSE threads woke up during a single serial stream. In two [exploratory](results/dispatch/single.csv) [runs](results/dispatch/single-reverse.csv) changing only the previous binary's dispatch loop to `fuse_loop` reduced the median from 13.726 to 12.345 µs, winning 57 of 72 rounds. Requesting cloned FUSE descriptors instead [saved](results/dispatch/cloned.csv) [0.6%](results/dispatch/cloned-reverse.csv) and won only 34 rounds. We kept the single-thread option. The tests isolate the effect of choosing the loop, but cannot attribute the full difference to thread handoffs alone.

## Same-machine comparison

The [raw results](results/dispatch/) contain four pairs of runs with the starting order reversed. Each pair includes 72 measured batches of 100 successive ten-hit searches per implementation. Times below are medians in **µs per query**. The previous binary was built at `12e79e0`. The two new mounts both ran `650ae11`. All GitFS readers used the same adaptive directory descriptor client.

| Run pair | Plain Git + socket | Previous | New default | Single thread |
|---|---:|---:|---:|---:|
| 1 | 12.968 | 14.347 | 14.049 | 13.475 |
| 2 | 14.718 | 15.760 | 15.369 | 14.368 |
| 3 | 22.765 | 26.405 | 24.446 | 19.453 |
| 4 | 22.467 | 24.972 | 21.276 | 17.131 |

Bastion was shared. CPU use reached 98–100% on all 12 logical CPUs around the end of the last pair. The socket median nearly doubled across the runs. In pair 1 the old gap was 10.6% and the single-thread gap was 3.9%. In pair 4 the single thread beat the socket. The ranking changed as load increased. A [three-minute follow-up](results/dispatch/cpu.csv) sampled the machine every two seconds. CPU use never fell below 77.69%, so the planned extra run requiring two consecutive samples below 35% could not start. These samples cover the follow-up only.

### Pooled observations

Median / nearest-rank p95 of **batch means** in µs per query. P95 is the 95th percentile across batches. The last column counts pairs won by the single thread against the previous daemon.

| Workload | Git + socket | Previous | Default | Single thread | Wins |
|---|---:|---:|---:|---:|---:|
| Ten hits, repeated | 18.270 / 30.933 | 18.128 / 48.794 | 18.339 / 41.736 | 15.641 / 38.498 | 199/288 |
| 100 distinct one-hit queries | 16.400 / 32.619 | 17.307 / 42.547 | 16.289 / 42.840 | 14.733 / 26.334 | 220/288 |
| 990 hits | 70.449 / 108.927 | 69.147 / 114.494 | 72.565 / 139.833 | 70.348 / 127.096 | 44/80 |
| Alternating ten and 990 hits | 47.963 / 87.172 | 46.140 / 83.038 | 47.172 / 84.503 | 44.850 / 95.827 | 50/80 |

For ten hits, the single thread took **13.7% less time** than the previous build. Its median corresponds to 63,936 queries/s, compared with 55,163 previously, 54,528 by default and 54,735 through the socket. It still had a slower p95 than the socket. The pooled default median was 1.2% slower than before even though its median fell within each run pair. Pooling distributions under changing load can reverse small differences. The default won 159 of 288 rounds. Large answers regressed on both new mounts, and alternating results had a worse single-thread p95.

Four readers each issued 500 ten-hit requests against one mount. Across 144 rounds, median aggregate throughput was 127,704 queries/s previously, 143,898 by default and 165,183 with one FUSE thread. In the first pair alone the pool won, 231,157 versus 199,514 queries/s. The benchmark includes thread release and join and excludes process startup. This only tests simultaneous short searches. The socket helper handles one connection at a time, so it was excluded from this test.

## Independent checks

The full paired benchmark built the index on first use, changed a note on the remote, synchronized, renamed the note, synchronized again and checked the answers. Each column pair below came from separate runs with its own socket control. Times are medians. The [default](results/dispatch/default.csv) and [single-thread](results/dispatch/paired.csv) runs each have a reversed counterpart.

| Operation | Git control | Default | Git control | Single thread |
|---|---:|---:|---:|---:|
| First query, ms | 13.948 | 14.528 | 13.934 | 14.284 |
| Edit, sync and query, ms | 39.504 | 15.616 | 40.521 | 15.422 |
| Rename, sync and query, ms | 42.472 | 24.396 | 49.322 | 26.550 |
| Warm agent process per query, ms | 1.263 | 1.284 | 1.281 | 1.290 |
| Long-lived reader, µs | 11.005 | 13.572 | 11.315 | 13.189 |

Here the single-thread mount still cost **16.6% more than the socket** over 48 batches. The default cost 23.3% more. These are independent comparisons with fewer samples. The [initial baseline](results/dispatch/baseline.csv) measured 13.838 versus 12.789 µs over 24 batches. There is no consistent zero-overhead result.

The [CLI benchmark](index/stream.rs) also includes stdin, JSON validation and printing the answer. Two runs per binary and mode in forward and reverse order gave 48 batches of 20 requests each after warmup. Under heavy load, `gitfs search --stdin` measured 43.06 / 95.20 µs previously, 44.18 / 158.08 µs by default and 40.58 / 140.93 µs with a single thread. Both new p95s were worse. Starting the CLI per query took 2.84–2.95 ms at the median.

## Reproduction

Bastion, December 17, 2026. Ubuntu 24.04.2, kernel 6.8.0-60-generic, libfuse 3.14.0, Ryzen 5 3600, six cores with SMT, 62 GiB usable RAM, local ext4. Release binaries used Rust 1.91.1. The standalone lab and static agent used Rust 1.75.0. No CPU pinning or system cache drops. Each run created a fresh local Git remote and independent checkouts of 1,000 synthetic 1 KiB Markdown files. The lab used real FUSE mounts in private mount and network namespaces, one-second background intervals and a read-only bind mount inside an unprivileged chroot. These are warm local searches. Network latency and model inference are outside the measurement.

The harness rotates the readers and reverses the order. It drops round zero, primes each query before the clock starts, checks every timed answer byte for byte, and checks primed answers against the fixture. The mount and the socket both run the same Rust index. The lab verifies the commit IDs and runs Git integrity checks. An independent audit verified the seed trees, clean checkouts and the remote edits and renames.

```sh
set -eu
work=$(mktemp -d)
mkdir "$work/old"
git archive 12e79e0 Cargo.toml Cargo.lock src | tar -xf - -C "$work/old"
cargo build --locked --release --manifest-path "$work/old/Cargo.toml" --target-dir "$work/old/target"
export CARGO_TARGET_DIR="$work/new"
cargo build --locked --release
benchmarks/memory/build-index-host
before="$work/old/target/release/gitfs"
after="$work/new/release/gitfs"
helper="$work/new/release/git-index-host"
run=benchmarks/memory/run
for name in dispatch dispatch-reverse dispatch2-reverse dispatch2 \
            dispatch3 dispatch3-reverse dispatch4-reverse dispatch4
do
    case "$name" in *-reverse) reverse=1 ;; *) reverse=0 ;; esac
    sudo env INDEX_REVERSE="$reverse" "$run" dispatch "$before" "$after" "$helper" >"$work/$name.csv"
done
for mode in default paired
do
    single=0
    if [ "$mode" = paired ]; then single=1; fi
    for reverse in 0 1
    do
        sudo env INDEX_SINGLE="$single" INDEX_REVERSE="$reverse" \
          "$run" paired-index "$after" "$helper" >"$work/$mode-$reverse.csv"
    done
    python3 benchmarks/memory/index/summarize.py "$work/$mode-"*.csv
done
python3 benchmarks/memory/index/resident.py --dispatch "$work"/dispatch*.csv
```

Run `python3 benchmarks/memory/index/resident.py --dispatch` without paths for the archived four pairs. The paired-index checks were run between pairs 1 and 2. The exploratory loop tests used the older resident harness with its previous reader switched from `indexed` to `adaptive`. The CLI files use `cli-old`, `cli-multi` and `cli-single` for the previous, default and single-thread mounts. Compile `index/stream.rs` with `rustc -O --edition 2021` and pass the binary and the corresponding mounted `current/memory/archive` directory.
