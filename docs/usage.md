---
title: Getting started
description: Install GitFS on Linux or macOS and mount a private GitHub repository for your agent’s memory.md file.
---

## Installation

### Ubuntu

On Ubuntu 22.04, 24.04 or 26.04 for x86-64, use the [GitFS PPA](https://launchpad.net/~vladtemian/+archive/ubuntu/gitfs).

```sh
sudo add-apt-repository ppa:vladtemian/gitfs
sudo apt-get update
sudo apt-get install gitfs
gitfs --version
```

If `add-apt-repository` is missing, install `software-properties-common` first. For ARM64, download the [Ubuntu packages](https://github.com/vtemian/gitfs-builder/releases/tag/v2.5.0-ppa84).

### macOS

The development version uses [Apple FSKit](https://developer.apple.com/documentation/fskit) on macOS 26 or later. One app contains the GitFS extension and the command-line tool. It works without macFUSE or a kernel extension.

**Build from a checkout containing `script/build-macos`.** Use Xcode 26 or later, Rust 1.91 or later and an Apple Developer team that supports the [FSKit Module capability](https://developer.apple.com/help/account/reference/supported-capabilities-macos). A free Personal Team cannot sign the extension. Replace `YOUR_TEAM_ID` with your team ID. Xcode can register the app and extension identifiers and create the development profile.

```sh
brew install xcodegen pkg-config openssl@3
DEVELOPMENT_TEAM=YOUR_TEAM_ID make macos-app
app="$PWD/target/macos/Build/Products/Release/GitFS.app"
open "$app"
```

In **System Settings → General → Login Items & Extensions → File System Extensions**, enable **GitFS**. Keep the app in place and use its CLI in the same terminal.

```sh
export PATH="$app/Contents/Helpers:$PATH"
gitfs --version
```

Try the [local example](mounts.md#local-example) or [mount your GitHub repository](#agent-memory). To unmount, close open files and run `umount memory`.

**Older release.** Download GitFS 2.5.0 for [Apple silicon](https://github.com/vtemian/gitfs/releases/download/v2.5.0/gitfs-2.5.0-aarch64-apple-darwin.tar.gz) or [Intel](https://github.com/vtemian/gitfs/releases/download/v2.5.0/gitfs-2.5.0-x86_64-apple-darwin.tar.gz). These archives require [macFUSE](https://github.com/macfuse/macfuse/wiki/Getting-Started) and are unnotarized. [Verify the checksum](https://github.com/vtemian/gitfs/releases/download/v2.5.0/SHA256SUMS) before installing.

### Linux

Install FUSE 3 and OpenSSL 3. Download GitFS 2.5.0 for [x86-64](https://github.com/vtemian/gitfs/releases/download/v2.5.0/gitfs-2.5.0-x86_64-unknown-linux-gnu.tar.gz) or [ARM64](https://github.com/vtemian/gitfs/releases/download/v2.5.0/gitfs-2.5.0-aarch64-unknown-linux-gnu.tar.gz).

Verify the archive against [SHA256SUMS](https://github.com/vtemian/gitfs/releases/download/v2.5.0/SHA256SUMS), extract it and run these commands from the extracted folder.

```sh
sudo install -m 755 gitfs /usr/local/bin/
gitfs --version
```

### Build from source

For the FSKit build, follow the [macOS instructions](#macos). On Linux, use Rust 1.91 or later with Cargo.

- **Ubuntu or Debian** — `sudo apt-get install build-essential pkg-config libssl-dev fuse3 git`

```sh
git clone --branch v2.5.0 https://github.com/vtemian/gitfs.git
cd gitfs
cargo install --locked --path .
gitfs --version
```

## Agent memory

Use a private GitHub repository with SSH push access and at least one commit on `main`. For a new repository, add a README and check the branch name.

Replace `OWNER/agent` with your repository. Run GitFS as your own user and keep this terminal open.

```sh
mkdir memory
gitfs git@github.com:OWNER/agent.git \
  memory -o foreground=true \
  -o allow_root=false
```

GitFS uses `~/.ssh/id_rsa` if present. Otherwise it asks your SSH agent. To select a different key, see [SSH options](arguments.md#synchronization-and-identity).

Open a second terminal in the same directory. You should see two folders, `current/` and `history/`.

```sh
ls memory/
vim memory/current/memory.md
```

Write “Use pnpm for this repo.” Save and close the file. GitFS commits and pushes it automatically. To verify the push, run this command and look for `memory.md` on GitHub.

```sh
gitfs sync --wait memory
```

Give your agent access to `memory/current/`. Add this instruction to its startup prompt.

> Read memory.md at the start of each session. Before you finish, update it with decisions that will matter next time.

## Directory structure

- `memory/current/` contains the files on your branch. Edit them with any editor.
- `memory/history/` contains a read-only copy of each commit, grouped by date. You can [compare two versions](_index.md#browse-snapshots) or copy an old file back into `current/`.

Press Ctrl-C in the first terminal to unmount. To try GitFS without GitHub credentials, use the [local example](mounts.md#local-example).
