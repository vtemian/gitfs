<p align="center"><img src="docs/assets/gitfs.svg" width="88" height="88" alt=""></p>

<h1 align="center">GitFS</h1>

<p align="center">Mount a Git branch as a directory. Save a file and GitFS commits and pushes it.</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#try-it-on-the-linux-kernel">Linux kernel example</a> ·
  <a href="#releases">Releases</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="docs/arguments.md">Mount options</a>
</p>

https://github.com/user-attachments/assets/19b23722-0b73-4e2f-aac2-7e03e12fe17f

<p align="center">Two agent sessions trace Rust through four Linux releases, share notes and read a deleted task from history.</p>

<p align="center">
  <a href="recordings/linux-240.cast">Terminal recording</a> ·
  <a href="docs/recordings.md#replay-the-linux-kernel-demo">Replay both sessions</a> ·
  <a href="https://www.youtube.com/watch?v=LEJb1VZxRoE">Building a filesystem in Python (EuroPython 2015)</a>
</p>

## Install

On Ubuntu 22.04, 24.04 or 26.04 (x86-64), use the [GitFS PPA](https://launchpad.net/~vladtemian/+archive/ubuntu/gitfs).

```sh
sudo add-apt-repository ppa:vladtemian/gitfs
sudo apt-get update
sudo apt-get install gitfs
gitfs --version
```

| [GitFS 2.5.0](https://github.com/vtemian/gitfs/releases/tag/v2.5.0) | x86-64 | ARM64 |
|---|---|---|
| Ubuntu 26.04 | [amd64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.5.0-ppa84/gitfs_2.5.0-1.ppa84.ubuntu26.04_amd64.deb) | [arm64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.5.0-ppa84/gitfs_2.5.0-1.ppa84.ubuntu26.04_arm64.deb) |
| Ubuntu 24.04 | [amd64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.5.0-ppa84/gitfs_2.5.0-1.ppa84.ubuntu24.04_amd64.deb) | [arm64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.5.0-ppa84/gitfs_2.5.0-1.ppa84.ubuntu24.04_arm64.deb) |
| Ubuntu 22.04 | [amd64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.5.0-ppa84/gitfs_2.5.0-1.ppa84.ubuntu22.04_amd64.deb) | [arm64.deb](https://github.com/vtemian/gitfs-builder/releases/download/v2.5.0-ppa84/gitfs_2.5.0-1.ppa84.ubuntu22.04_arm64.deb) |
| Linux | [x86_64.tar.gz](https://github.com/vtemian/gitfs/releases/download/v2.5.0/gitfs-2.5.0-x86_64-unknown-linux-gnu.tar.gz) | [aarch64.tar.gz](https://github.com/vtemian/gitfs/releases/download/v2.5.0/gitfs-2.5.0-aarch64-unknown-linux-gnu.tar.gz) |
| macOS (legacy macFUSE) | [Intel (.tar.gz)](https://github.com/vtemian/gitfs/releases/download/v2.5.0/gitfs-2.5.0-x86_64-apple-darwin.tar.gz) | [Apple silicon (.tar.gz)](https://github.com/vtemian/gitfs/releases/download/v2.5.0/gitfs-2.5.0-aarch64-apple-darwin.tar.gz) |

Linux requires FUSE 3 and OpenSSL 3. [Installation guide](docs/usage.md#installation)

**macOS 26+** — The development version uses Apple FSKit. [Build and enable GitFS.app](docs/usage.md#macos) to run the bundled CLI without macFUSE. The 2.5.0 downloads above still require macFUSE.

## Try it on the Linux kernel

Which driver directories contain Rust code? Mount the latest kernel source and count `.rs` files in each directory.

```sh
mkdir linux
sudo mount -t fuse.gitfs -o ro,allow_other,branch=master,depth=1 \
  https://github.com/torvalds/linux.git linux

head -n 4 linux/current/Makefile
find linux/current/drivers -name '*.rs' | cut -d/ -f4 | sort | uniq -c

sudo umount linux
```

`depth=1` downloads the current source tree with one commit of history. `allow_other` gives all local users read access. The counts change as Linux evolves.

## Releases

| Version | What changed |
|---|---|
| [2.5.0](https://github.com/vtemian/gitfs/releases/tag/v2.5.0) | [Cache metadata](docs/arguments.md#kernel-cache-behavior) for one second on supported writable Linux mounts. Refresh history dates after local commits and keep hard-link attributes in sync. |
| [2.4.0](https://github.com/vtemian/gitfs/releases/tag/v2.4.0) | [Index one directory](docs/arguments.md#agent-search) for repeated queries with `gitfs search --stdin DIR`. Supported read-only Linux mounts [cache file data and metadata](docs/arguments.md#kernel-cache-behavior) and invalidate changed paths on checkout. |
| [2.3.0](https://github.com/vtemian/gitfs/releases/tag/v2.3.0) | [Start with the latest commit](docs/mounts.md#shallow-clones-and-persistent-checkouts) using `depth=1`. Reuse the checkout with `cache=true`. |
| [2.2.0](https://github.com/vtemian/gitfs/releases/tag/v2.2.0) | [Check pending changes](docs/mounts.md#checking-and-requesting-sync) with `gitfs status MOUNT`. Close files and run `gitfs sync --wait MOUNT` as the mounting user to confirm a push. |
| [2.1.0](https://github.com/vtemian/gitfs/releases/tag/v2.1.0) | [Git LFS](docs/mounts.md#git-lfs) is on by default. Raise the 10 MiB write limit to 512 MiB with `max_size=512`. |
| [2.0.2](https://github.com/vtemian/gitfs/releases/tag/v2.0.2) | Restored [`mount -t fuse.gitfs`](docs/mounts.md#linux-mount) on Linux. |
| [2.0.0](https://github.com/vtemian/gitfs/releases/tag/v2.0.0) | Rewrote GitFS in Rust. |

## Benchmarks

- **[Mounting WordPress from GitHub](benchmarks/mounts.md)** took a median of **84.57 s** with full history on 2.2.0, **8.06 s** with `depth=1` and **0.55 s** when reusing the shallow checkout. The shallow mount exposed one snapshot instead of 55,171.
- During [indexed search tuning](benchmarks/memory/answers.md), median latency for a repeated query with 990 hits fell from **49.06 µs to 18.35 µs**. Distinct one-hit queries took **3.8% longer** at the median.

### WordPress on a local Git remote

GitFS 2.5.0 enables [one second of metadata caching](docs/arguments.md#kernel-cache-behavior) on supported writable Linux mounts. In the [2.5.0 pre-release build](https://github.com/vtemian/gitfs/commit/351d1c56d210258eb4d4bb0d9e91f2305facbece), checking 1,024 files took **75.94 ms**, down from **459.81 ms** on GitFS 2.4.0 (**6.06× faster**).

A separate comparison with Python used the same WordPress checkout with 55,162 commits and 5,359 files. Both comparisons report medians from 10 paired Linux FUSE trials.

| Workload | Python 1.0.0 | Rust (2.5.0 pre-release) | Speedup |
|---|---:|---:|---:|
| Read 12 historical versions | 331.99 ms | 6.86 ms | 48.41× |
| Read 32 MiB sequentially, warm cache | 336.10 ms | 56.58 ms | 5.94× |
| Edit two theme files, commit and push | 2,809.53 ms | 509.74 ms | 5.51× |
| Look up metadata for 1,024 files | 226.98 ms | 80.07 ms | 2.83× |

[Full results and methodology](benchmarks/writable/index.md) · [2.4.0 comparison (CSV)](benchmarks/writable/stable.csv) · [Python comparison (CSV)](benchmarks/writable/python.csv)

Originally developed by [Presslabs](https://www.presslabs.com/). [Recovery](docs/mounts.md#shutdown-and-recovery) · [Contributing](CONTRIBUTING.md) · [Apache 2.0](LICENSE)
