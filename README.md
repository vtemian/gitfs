<p align="center"><img src="docs/assets/gitfs.svg" width="88" height="88" alt=""></p>

<h1 align="center">GitFS</h1>

<p align="center">Mount a Git branch as a directory. GitFS commits and pushes your edits automatically.</p>

<p align="center">
  <a href="https://gitfs.md">gitfs.md</a> ·
  <a href="https://gitfs.md/docs/">Manual</a> ·
  <a href="https://gitfs.md/docs/arguments/">Mount options</a> ·
  <a href="https://gitfs.md/docs/benchmarks/">Benchmarks</a> ·
  <a href="https://github.com/vtemian/gitfs/releases">Releases</a>
</p>

https://github.com/user-attachments/assets/19b23722-0b73-4e2f-aac2-7e03e12fe17f

<p align="center"><a href="https://gitfs.md/docs/examples/#linux-kernel">Replay the demo</a> · Two shell sessions trace Rust drivers across four Linux releases.</p>

## Install

Install from the GitFS PPA on Ubuntu 22.04, 24.04 or 26.04 (x86-64).

```sh
sudo add-apt-repository ppa:vladtemian/gitfs
sudo apt-get update
sudo apt-get install gitfs
```

See the [installation guide](https://gitfs.md/docs/usage/#installation) for ARM64 packages, Linux and macOS binaries, and source builds.

## Try it on the Linux kernel

Mount the latest commit read-only and count Rust source files by driver directory.

```sh
mkdir linux
sudo mount -t fuse.gitfs -o ro,allow_other,branch=master,depth=1 \
  https://github.com/torvalds/linux.git linux

find linux/current/drivers -name '*.rs' | cut -d/ -f4 | sort | uniq -c
sudo umount linux
```

`allow_other` lets other local users read the mount. On a [writable mount](https://gitfs.md/docs/usage/#local-example), edit files in `current/` and [restore earlier versions](https://gitfs.md/docs/filesystem/#restore-a-deleted-file) from `history/`.

Originally developed by [Presslabs](https://www.presslabs.com/). [EuroPython 2015 talk](https://www.youtube.com/watch?v=LEJb1VZxRoE) · [Contributing](CONTRIBUTING.md) · [Apache 2.0](LICENSE)
