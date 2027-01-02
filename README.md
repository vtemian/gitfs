<p align="center"><img src="docs/assets/gitfs.svg" width="88" height="88" alt=""></p>

<h1 align="center">GitFS</h1>

<p align="center">Mount a Git branch as a directory. GitFS commits and pushes your edits automatically.</p>

<p align="center">
  <a href="https://gitfs.md">gitfs.md</a> ·
  <a href="https://gitfs.md/docs/agent-memory/">Agent memory</a> ·
  <a href="https://gitfs.md/guides/">Guides</a> ·
  <a href="https://gitfs.md/blog/">Blog</a> ·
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

GitFS 3.1.0 for Linux is also available for [x86-64](https://github.com/vtemian/gitfs/releases/download/v3.1.0/gitfs-3.1.0-x86_64-unknown-linux-gnu.tar.gz) and [ARM64](https://github.com/vtemian/gitfs/releases/download/v3.1.0/gitfs-3.1.0-aarch64-unknown-linux-gnu.tar.gz). See the [installation guide](https://gitfs.md/docs/usage/#installation) for packages and source builds.

On **macOS 26 or later (Apple silicon)**, Homebrew runs the signed installer and adds `gitfs` to your path.

```sh
brew install --cask vtemian/tap/gitfs
```

Without Homebrew, [download GitFS 3.0.0 for macOS (.pkg)](https://github.com/vtemian/gitfs/releases/download/macos-v3.0.0/GitFS-3.0.0-macos-arm64.pkg). The [macOS guide](https://gitfs.md/docs/usage/#macos) covers checksum verification, shell setup and mounting a local repository.

Before the first mount, enable **GitFS** in **System Settings → General → Login Items & Extensions → File System Extensions**. To see the mount command, run `open /Applications/GitFS.app`.

## Try it on the Linux kernel

Mount the latest commit read-only and count Rust source files by driver directory.

```sh
mkdir linux
sudo mount -t fuse.gitfs -o ro,allow_other,branch=master,depth=1 \
  https://github.com/torvalds/linux.git linux

find linux/current/drivers -name '*.rs' | cut -d/ -f4 | sort | uniq -c
sudo umount linux
```

`allow_other` lets other local users read the mount. On a [writable mount](https://gitfs.md/docs/mounts/#local-example), edit files in `current/` and [restore earlier versions](https://gitfs.md/docs/filesystem/#restore-a-deleted-file) from `history/`.

Originally developed by [Presslabs](https://www.presslabs.com/). [EuroPython 2015 talk](https://www.youtube.com/watch?v=LEJb1VZxRoE) · [Contributing](CONTRIBUTING.md) · [Apache 2.0](LICENSE)
