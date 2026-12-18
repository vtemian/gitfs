<h1 align="center">GitFS</h1>

<p align="center">Mount a Git branch as a directory. Save a file and GitFS commits and pushes it.</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#try-it-on-wordpress">WordPress example</a> ·
  <a href="#releases">Releases</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="docs/arguments.md">Mount options</a>
</p>

https://github.com/user-attachments/assets/d50ac1a8-24a5-4aac-9c6b-efe48933a269

<p align="center">Two Codex sessions compare 16 years of WordPress themes, write a report and read a deleted file from history.</p>

<p align="center">
  <a href="recordings/GitFS-2.4.0.mp4?raw=true">GitFS 2.4.0 (90s MP4)</a> ·
  <a href="recordings/wordpress-240.cast">Terminal recording</a> ·
  <a href="docs/usage.md#wordpress-for-a-coding-agent">Replay both sessions</a> ·
  <a href="https://www.youtube.com/watch?v=LEJb1VZxRoE">Building a filesystem in Python (EuroPython 2015)</a>
</p>

## Install

On Ubuntu 22.04, 24.04 or 26.04 (x86-64), use the [GitFS PPA](https://launchpad.net/~vladtemian/+archive/ubuntu/gitfs).

```sh
sudo add-apt-repository ppa:vladtemian/gitfs
sudo apt-get update
sudo apt-get install gitfs
```

| GitFS 2.4.0 | x86-64 | ARM64 |
|---|---|---|
| Ubuntu 26.04 | [amd64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.4.0-ppa83/gitfs_2.4.0-1.ppa83.ubuntu26.04_amd64.deb) | [arm64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.4.0-ppa83/gitfs_2.4.0-1.ppa83.ubuntu26.04_arm64.deb) |
| Ubuntu 24.04 | [amd64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.4.0-ppa83/gitfs_2.4.0-1.ppa83.ubuntu24.04_amd64.deb) | [arm64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.4.0-ppa83/gitfs_2.4.0-1.ppa83.ubuntu24.04_arm64.deb) |
| Ubuntu 22.04 | [amd64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.4.0-ppa83/gitfs_2.4.0-1.ppa83.ubuntu22.04_amd64.deb) | [arm64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.4.0-ppa83/gitfs_2.4.0-1.ppa83.ubuntu22.04_arm64.deb) |
| Linux | [x86_64.tar.gz](https://github.com/vtemian/gitfs/releases/download/v2.4.0/gitfs-2.4.0-x86_64-unknown-linux-gnu.tar.gz) | [aarch64.tar.gz](https://github.com/vtemian/gitfs/releases/download/v2.4.0/gitfs-2.4.0-aarch64-unknown-linux-gnu.tar.gz) |
| macOS | [Intel (.tar.gz)](https://github.com/vtemian/gitfs/releases/download/v2.4.0/gitfs-2.4.0-x86_64-apple-darwin.tar.gz) | [Apple silicon (.tar.gz)](https://github.com/vtemian/gitfs/releases/download/v2.4.0/gitfs-2.4.0-aarch64-apple-darwin.tar.gz) |

Linux requires FUSE 3 and OpenSSL 3. macOS requires macFUSE. [Installation guide](docs/usage.md#installation) · [Package checksums](https://github.com/vtemian/gitfs-builder/releases/download/v2.4.0-ppa83/SHA256SUMS) · [Archive checksums](https://github.com/vtemian/gitfs/releases/download/v2.4.0/SHA256SUMS)

## Try it on WordPress

How has WordPress’s minimum PHP version changed since EuroPython 2015? Compare a July 2015 snapshot with the current branch without switching commits.

```sh
mkdir wp
sudo mount -t fuse.gitfs -o ro,allow_other,cache=true,branch=gitfs-demo-search \
  https://github.com/vtemian/WordPress.git wp

grep '^\$required_php_version =' wp/history/2015-07-*/*-3248497cf3/wp-includes/version.php
grep '^\$required_php_version =' wp/current/wp-includes/version.php

sudo umount wp
```

The snapshot requires PHP **5.2.4**. The demo branch requires **7.4**. The first mount downloads the full history. `cache=true` keeps the checkout for the next mount.

This public example gives all local users read access. To edit files in `current/` and push changes with your own SSH key, [mount a writable fork](docs/usage.md#wordpress-on-github).

## Releases

| Version | What changed |
|---|---|
| [2.4.0](https://github.com/vtemian/gitfs/releases/tag/v2.4.0) | [Index one directory](docs/arguments.md#agent-search) for repeated queries with `gitfs search --stdin DIR`. Supported read-only Linux mounts [cache file data and metadata](docs/arguments.md#kernel-cache-behavior) and invalidate changed paths on checkout. |
| [2.3.0](https://github.com/vtemian/gitfs/releases/tag/v2.3.0) | [Start with the latest commit](docs/usage.md#shallow-clones-and-persistent-checkouts) using `depth=1`. Reuse the checkout with `cache=true`. |
| [2.2.0](https://github.com/vtemian/gitfs/releases/tag/v2.2.0) | [Check pending changes](docs/usage.md#checking-and-requesting-sync) with `gitfs status MOUNT`. Close files and run `gitfs sync --wait MOUNT` as the mounting user to confirm a push. |
| [2.1.0](https://github.com/vtemian/gitfs/releases/tag/v2.1.0) | [Git LFS](docs/usage.md#git-lfs) is on by default. Raise the 10 MiB write limit to 512 MiB with `max_size=512`. |
| [2.0.2](https://github.com/vtemian/gitfs/releases/tag/v2.0.2) | Restored [`mount -t fuse.gitfs`](docs/usage.md#linux-mount) on Linux. |
| [2.0.0](https://github.com/vtemian/gitfs/releases/tag/v2.0.0) | Rewrote GitFS in Rust. |

## Benchmarks

- **[Mounting WordPress from GitHub](benchmarks/mounts.md)** took a median of **84.57 s** with full history on 2.2.0, **8.06 s** with `depth=1` and **0.55 s** when reusing the shallow checkout. The shallow mount exposed one snapshot instead of 55,171.
- During [indexed search tuning](benchmarks/memory/answers.md), median latency for a repeated query with 990 hits fell from **49.06 µs to 18.35 µs**. Distinct one-hit queries took **3.8% longer** at the median.

### WordPress on a local Git remote

Medians from 10 paired Linux FUSE trials with 55,162 commits and 5,359 files.

| Workload | Python 1.0.0 | Rust 2.0.1 | Rust vs. Python |
|---|---:|---:|---:|
| Read 12 historical versions | 333.22 ms | 10.39 ms | **32.07× faster** |
| Read 32 MiB sequentially, warm cache | 336.52 ms | 93.48 ms | 3.60× faster |
| Edit two theme files, commit and push | 2,831.62 ms | 480.98 ms | 5.89× faster |
| Look up metadata for 1,024 files | 215.49 ms | 389.87 ms | 1.81× as long |

[Full results and methodology](BENCHMARKS.md) · [Chart](benchmarks/WordPress.png) · [Raw data](benchmarks/wordpress.csv)

Originally developed by [Presslabs](https://www.presslabs.com/). [Recovery](docs/usage.md#shutdown-and-recovery) · [Contributing](CONTRIBUTING.md) · [Apache 2.0](LICENSE)
