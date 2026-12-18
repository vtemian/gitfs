---
title: Install and use GitFS
linktitle: Install GitFS
menu:
  global:
    weight: 2
---

## Installation

Download the [GitFS 2.5.0 archive](https://github.com/vtemian/gitfs/releases/tag/v2.5.0) for your CPU and OS and verify it against `SHA256SUMS`. Linux builds require FUSE 3 and OpenSSL 3. macOS builds require macFUSE and are not notarized. Extract the archive and install `gitfs` on your PATH.

On x86-64 Ubuntu 22.04, 24.04 or 26.04, install from the [GitFS PPA](https://launchpad.net/~vladtemian/+archive/ubuntu/gitfs).

```sh
sudo add-apt-repository ppa:vladtemian/gitfs
sudo apt-get update
sudo apt-get install gitfs
gitfs --version
```

If `add-apt-repository` is missing, install `software-properties-common` first. For ARM64 or a manual x86-64 install, download the [GitFS 2.5.0 Ubuntu packages and checksums](https://github.com/vtemian/gitfs-builder/releases/tag/v2.5.0-ppa84).

### Build from source

Use Rust 1.91 or later with Cargo, a C compiler and pkg-config. The native Git and TLS dependencies also need development libraries. Linux requires FUSE 3. On macOS install macFUSE and enable its filesystem support.

Ubuntu or Debian

```sh
sudo apt-get install build-essential pkg-config libssl-dev fuse3 git
cargo install --locked --path .
```

macOS with Homebrew and the Xcode command line tools

```sh
brew install pkg-config openssl@3
brew install --cask macfuse
cargo install --locked --path .
```

For a local build run `cargo build --release --locked`. The executable is `target/release/gitfs`. The CLI accepts the original two positional arguments and comma-separated `-o` options.

## Agent memory

Keep `memory.md` in a private GitHub repository. After [installing GitFS](#installation), replace `OWNER/agent` with a repository where your SSH key can push to an existing `main` branch.

The homepage shows [`mount -t fuse.gitfs`](mounts.md#linux-mount) in a simulated Linux root shell. To use your own SSH credentials, run GitFS as your regular user and keep this terminal open.

```sh
mkdir memory
gitfs git@github.com:OWNER/agent.git memory -o foreground=true,allow_root=false
```

In a second terminal in the same directory, add a project preference and save the file. GitFS commits and pushes the change to GitHub automatically. Use [`sync --wait`](mounts.md#checking-and-requesting-sync) to confirm the push.

```sh
ls memory/
vim memory/current/memory.md
gitfs sync --wait memory
```

Give your coding agent access to `memory/current/` and include this instruction in its startup prompt.

> Read memory.md at the start of each session. Before you finish, update it with important decisions and what changed.

Check `memory.md` on GitHub or browse earlier versions in `memory/history/`. Press Ctrl-C in the first terminal to unmount.
