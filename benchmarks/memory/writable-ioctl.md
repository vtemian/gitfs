# Avoiding repeated capability checks on writable Linux mounts

On Bastion, switching indexed search to `ioctl` removed **5,187 capability probes in 2,604 writes**. A 1 KiB save on tmpfs took **20.37 µs less** in the paired comparison. On ext4, GitFS used less CPU in all four pairs, but only two pairs saved time on individual writes.

Current builds use `ioctl` by default on writable Linux mounts with `search_index`.

```sh
mkdir notes
gitfs /srv/memory.git notes \
  -o allow_root=false,search_index=memory/archive
gitfs search notes/current/memory/archive "escalate to payments"
```

For Python `os.getxattr`, older clients or sandboxes that block directory ioctls, add [`search_transport=xattr`](../../docs/arguments.md#agent-search). Read-only Linux mounts still use `xattr`. The updated CLI detects both transports, including in `--stdin` mode. Both use the same incremental index.

## What crossed the FUSE boundary

Linux checked `security.capability` on truncate and write. The [previous optimization](writable-capability.md) answered the probes before libfuse dispatched them. The requests still crossed into userspace. [Linux 6.8 remembers an ENOSYS reply for the whole connection](https://github.com/torvalds/linux/blob/v6.8/fs/fuse/xattr.c#L53-L90), so disabling those reads also disables search by extended attribute. In the new mode, GitFS answers the first attribute read with `ENOSYS` and serves search through a [directory ioctl](../../src/search/ioctl.rs).

[Counts from two separate traced runs](results/writable-ioctl/requests.csv) include the initial query and warmup. Each row describes one mount.

| Mount | WRITE | GETXATTR for capabilities | GETXATTR for search | Search IOCTL |
|---|---:|---:|---:|---:|
| Unindexed control in each run | 2,604 | 1 | 0 | 0 |
| Indexed, xattr | 2,604 | 5,187 | 1,031 | 0 |
| Indexed, ioctl | 2,604 | 0 | 1 | 1,031 |

The first query triggered the single unsupported attribute read. When we [wrote before searching](../../tests/mount.rs) on Bastion, the first write triggered one capability request instead. Later writes needed none. We counted reads from `/dev/fuse` because both indexed mounts logged zero capability requests in the high-level callback.

## Two warm indexes, same saves

Both mounts handled identical edits and queries. The control used the earlier xattr build (`3646d23`), the candidate used ioctl (`ba1d0d7`), and both used the updated CLI. We alternated write order by trial and mount order by pair. Each delta is the **median of ioctl minus xattr within each trial**. The CPU column measures all GitFS daemon threads during a save. Times are in µs.

| Backing store | Paired saves | xattr | ioctl | Paired Δ | CPU Δ | 100 notes, Δ per note |
|---|---:|---:|---:|---:|---:|---:|
| [tmpfs](results/writable-ioctl/pair-tmpfs.csv) | 720 | 154.10 | 131.79 | −20.37 | −13.72 | −20.95 |
| [tmpfs, CPU 9](results/writable-ioctl/pair-pin.csv) | 720 | 114.58 | 97.77 | −17.25 | −11.51 | −17.06 |
| [ext4](results/writable-ioctl/pair-ext4.csv) | 240 | 8,487.89 | 8,377.13 | −48.79 | −20.43 | −187.53 |

On tmpfs, all 12 pairs under each scheduling policy saved time. Write order mattered for a single save under normal scheduling (+6.24 µs when xattr wrote first, −41.62 µs when ioctl wrote first). The 100-note batches were more consistent and saved 18.68 and 23.67 µs per note in the two orders.

On ext4, the single-save delta was +52.38 µs with xattr first and −138.05 µs with ioctl first. The central 90% of the differences ranged from −3.92 to +3.42 ms. The batch result was faster in all four pairs, but disk timing was noisy. [Host CPU idle](results/writable-ioctl/load-paired.csv) averaged 57.58% during the ext4 comparison, 68.66% on tmpfs and 80.15% on pinned tmpfs.

## Cost relative to an unindexed mount

Each run below pairs an indexed mount with an unindexed mount of the **same build**. The first two columns are the median extra time per 1 KiB save in µs. The last two show the first direct search after close, including the incremental refresh, in µs.

| Backing store | xattr save Δ | ioctl save Δ | xattr search | ioctl search |
|---|---:|---:|---:|---:|
| tmpfs | [+21.45](results/writable-ioctl/base-tmpfs.csv) | [+0.38](results/writable-ioctl/ioctl-tmpfs.csv) | 42.87 | 44.92 |
| tmpfs, CPU 9 | [+19.02](results/writable-ioctl/base-pin.csv) | [+2.31](results/writable-ioctl/ioctl-pin.csv) | 34.39 | 36.35 |
| ext4 | [+52.32](results/writable-ioctl/base-ext4.csv) | [+27.71](results/writable-ioctl/ioctl-ext4.csv) | 83.76 | 86.41 |

The tiny tmpfs difference varied with order (+8.68 µs with the unindexed mount first, −9.37 µs with it second). Across a batch of 100 distinct notes, the ioctl index added 1.72 µs per note on tmpfs and 0.84 µs pinned. On ext4 the median single-save difference was about 0.33% of an 8.31 ms save.

The [xattr](results/writable-ioctl/load-base.csv) and [ioctl](results/writable-ioctl/load-ioctl.csv) runs were sequential. CPU idle ranged from 72.51–73.97% in the former and 81.03–82.23% in the latter. Direct searches were about 2–3 µs slower with ioctl in these runs. Use the paired comparison above to estimate write savings.

### Search latency with ioctl

Times in µs from the ioctl runs above. The direct reader keeps a directory open. The resident CLI uses `gitfs search --stdin`. Starting a new process for each query includes startup and transport detection.

| Backing store | First direct, median / p95 | Cached repeat | Resident CLI | New CLI |
|---|---:|---:|---:|---:|
| tmpfs | 44.92 / 63.14 | 18.80 | 83.09 | 2,036.27 |
| tmpfs, CPU 9 | 36.35 / 45.47 | 12.28 | 68.60 | 1,911.24 |
| ext4 | 86.41 / 129.58 | 27.48 | 143.27 | 2,933.22 |

These queries fit in a single 4 KiB frame. Larger answers require additional calls. If the result changes between pages, the reader rejects the mixed answer.

## Reproduce

We used [Bastion's Linux setup](writable-bastion.md#host-load-and-checks) on December 19, 2026. All 84 timed mount pairs completed one warmup and 20 measured rounds of seven cases over 1,000 notes. The [runner](index/writable.rs) checked exact results and revision tokens across 11,760 measured trials. Each save included open, truncate, write and close. On unmount, outside the timers, GitFS committed and pushed to local bare remotes. Each pair passed the final tree comparison and `git fsck --full`.

Follow the [Linux setup](writable-index.md#reproduce). Build each revision in a separate checkout with `cargo build --release --locked` and set `before` and `after` to the absolute paths of the executables. Use the harness at `f9afce9` or later. These commands assume ext4 for the lab's temporary directory. For tmpfs, use the [private mount instructions](writable-bastion.md#reproduce) with 12 pairs, optionally pinned to CPU 9.

```bash
lab=benchmarks/memory
sudo env WRITABLE_PAIRS=4 "$lab/run" writable-index "$before" > base-ext4.csv
sudo env WRITABLE_PAIRS=4 WRITABLE_CONTROL="$before" WRITABLE_TRANSPORT=ioctl \
  "$lab/run" writable-index "$after" > pair-ext4.csv
sudo env WRITABLE_PAIRS=4 WRITABLE_TRANSPORT=ioctl \
  "$lab/run" writable-index "$after" > ioctl-ext4.csv

python3 "$lab/index/writable.py" --pairs 4 base-ext4.csv pair-ext4.csv ioctl-ext4.csv
```

To compare with the archived Bastion runs, summarize the checked-in files separately.

```bash
data="$lab/results/writable-ioctl"
python3 "$lab/index/writable.py" --pairs 4 "$data"/*-ext4.csv
python3 "$lab/index/writable.py" "$data"/*-{tmpfs,pin}.csv
```

The `off` fields refer to the control, including the indexed xattr control in `pair-*`. The `on` and search fields refer to the command-line binary. The summary pools `rewrite`, `stdin` and `single` as `one_save`. Divide `batch100` differences by 100 for per-note times.

When comparing two current builds, the baseline binary uses its own default. Set `WRITABLE_TRANSPORT=xattr` to test the compatibility mode on the command-line binary. With ioctl as the baseline, a positive delta means ioctl was faster.

### Check the kernel requests

Keep tracing separate from timing. Run each mode with the new binary and an unindexed control. Use a fresh directory for the trace files. These traces can include query text and filenames.

```bash
for mode in xattr ioctl; do
  mkdir "probe-$mode"
  sudo env WRITABLE_PAIRS=1 WRITABLE_TRACE=1 WRITABLE_TRANSPORT="$mode" \
    strace -ff -qq -e trace=read -s 80 -xx -P /dev/fuse -o "probe-$mode/r" \
    "$lab/run" writable-index "$after" > /dev/null
done
```

Count FUSE requests from both mounts together. In each run the unindexed mount contributed 2,604 writes and a single capability probe. Check this in `write-1-plain/plain/host.log` under the printed lab directory. Only the indexed xattr mount answers probes before libfuse logs them. On Bastion the combined counts were 5,208 writes per run and 5,188 vs 1 capability probes.

```bash
cat > count-requests.py <<'PY'
from collections import Counter
import struct, sys
counts = Counter()
for line in sys.stdin:
    if not line.startswith('read(') or '"' not in line:
        continue
    b = bytes.fromhex(line.split('"')[1].replace('\\x', ''))
    size, op = struct.unpack_from('<II', b)
    assert size == int(line.split(' = ')[-1])
    if op == 22:
        attr = b[48:].split(b'\0')[0]
        counts['search xattr' if attr.startswith(b'user.gitfs.search.') else attr] += 1
    elif op == 16:
        counts['write'] += 1
    elif op == 39 and struct.unpack_from('<I', b, 52)[0] == 0xd0004753:
        counts['search ioctl'] += 1
print(counts)
PY
for mode in xattr ioctl; do
  sudo cat "probe-$mode"/r.* | python3 count-requests.py
done
```
