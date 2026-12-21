---
title: How we removed 5,187 FUSE requests from 2,604 writes
description: Our callback counted zero capability checks while Linux was still sending thousands. Tracing the FUSE device explained the gap.
date: 2026-12-20
topic: Filesystems
weight: 5
---

We put a counter in the GitFS callback that reads extended attributes. After 2,604 writes, the counter showed **zero** requests for `security.capability`. We moved the counter closer to the kernel and found **5,187**.

Both counts were right. We had already taught GitFS to answer those requests before they reached the high-level callback. The kernel still had to send them to userspace and wait for an answer.

## Why search showed up in a write benchmark

On our Linux 6.8 host, truncating and writing a file could each trigger a check for the file’s capability attribute. A GitFS mount without indexed search could tell Linux that reading extended attributes was unsupported.

[Linux remembers an ENOSYS response](https://github.com/torvalds/linux/blob/v6.8/fs/fuse/xattr.c#L53-L90) for the entire FUSE connection. Future reads of **any** extended attribute on that connection can stop in the kernel. That includes the attribute we used to [search an agent’s notes](/blog/search-agent-memory-after-a-write/).

We moved searches on writable Linux mounts to an `ioctl` on an open directory. Now GitFS can answer the first extended attribute read with `ENOSYS` and still serve queries.

## Count the messages at the device

We traced reads from `/dev/fuse` in two runs of the same workload. Each column covers one indexed mount, including warmup.

| Request | Before | After |
|---|---:|---:|
| File writes | 2,604 | 2,604 |
| Capability checks | 5,187 | 0 |
| Attribute reads for search | 1,031 | 1 |
| Directory ioctls for search | 0 | 1,031 |

The stray **1** matters. Our first query tried the attribute, learned it was unsupported and switched to ioctl. When we wrote before searching, the first write triggered a single capability check instead. Later writes skipped it. The [device counts (CSV)](/data/writable-ioctl/requests.csv) include both unindexed controls and the callback counters.

## Did saves get faster?

We timed a separate set of paired writes without the trace. Both sides had a warm index. We alternated which mount wrote first and compared the old xattr build (`3646d23`) with the ioctl build (`ba1d0d7`). Each save opened, truncated, wrote and closed a 1 KiB note.

| Paired runs and data | Saves | Median change per save |
|---|---:|---:|
| [tmpfs](/data/writable-ioctl/pair-tmpfs.csv) | 720 | −20.37 µs |
| [tmpfs, pinned to CPU 9](/data/writable-ioctl/pair-pin.csv) | 720 | −17.25 µs |
| [ext4](/data/writable-ioctl/pair-ext4.csv) | 240 | −48.79 µs |

For each row, subtract the xattr time from the ioctl time **within each trial**, then take the median of those differences. In the CSVs, use `on_ns - off_ns` for `rewrite`, `stdin` and `single` after round zero.

On tmpfs, all twelve mount pairs were faster under each scheduling policy. On ext4, only two of four pairs were faster. The daemon used less CPU in all four, but the disk timings were too noisy to predict how much sooner an editor would finish a save.

## Which setting should I use?

In the GitFS development build, writable Linux mounts with `search_index` use ioctl by default. The current CLI detects the transport. If a Python program reads the search attribute with `os.getxattr`, or the sandbox blocks directory ioctls, set [`search_transport=xattr`](/docs/arguments/#agent-search). Read-only Linux mounts still use extended attributes.
