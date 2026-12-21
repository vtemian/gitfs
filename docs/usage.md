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

On Apple silicon with macOS 26 or later, install GitFS.app and the `gitfs` command with Homebrew. GitFS uses [Apple FSKit](https://developer.apple.com/documentation/fskit) and runs in user space.

```sh
brew install --cask vtemian/tap/gitfs
open -a GitFS
gitfs --version
```

Enable **GitFS** in **System Settings → General → Login Items & Extensions → File System Extensions**. Try the [local example](mounts.md#local-example) or [mount your GitHub repository](#agent-memory). To unmount, close open files and run `umount` with your mount point. Use `umount "$work/mount"` for the local example or `umount memory` for the GitHub guide.

**Receiving changes from another clone.** Keep the default `current/` layout. GitFS uses FSKit cache notifications on macOS 27 or later when built with Swift 6.4 or later. If an app still shows an old version after `gitfs sync --wait memory`, close and reopen the affected file or directory.

On macOS 27.0.1 with `current_path=/`, looking up a missing top-level name can keep it inaccessible after a peer adds it. Remount to clear that lookup. GitFS also blocks creation of the volume’s `.fseventsd` directory and its `fseventsd-uuid` file to keep the system event log out of Git.

#### Install from the ZIP

Download the [signed and notarized ZIP](https://github.com/vtemian/gitfs/releases/download/macos-v2.5.0/GitFS-2.5.0-macos-arm64.zip) and its [SHA-256 checksum](https://github.com/vtemian/gitfs/releases/download/macos-v2.5.0/GitFS-2.5.0-macos-arm64.zip.sha256). In the download directory, run `shasum -a 256 -c GitFS-2.5.0-macos-arm64.zip.sha256`. After the check passes, unzip the archive and move GitFS.app to Applications.

```sh
open /Applications/GitFS.app
export PATH="/Applications/GitFS.app/Contents/Helpers:$PATH"
gitfs --version
```

Enable the extension as described above. To use `gitfs` in new terminals, add the `export` line to your shell profile.

#### Build the macOS app from source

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

**Testing without a signing team.** Run `make test-protocol` from the checkout. It exercises the Swift volume and Rust sync engine against a local Git repository without mounting a directory in macOS.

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

Follow [Keep a coding agent’s memory across sessions](agent-memory.md) to mount a private GitHub repository, save a `memory.md` file and verify that a fresh session can read it. The guide also shows how to recover an earlier decision.

## Directory structure

- `memory/current/` contains the files on your branch. Edit them with any editor.
- `memory/history/` contains a read-only copy of each commit, grouped by date. You can [compare two versions](_index.md#browse-snapshots) or copy an old file back into `current/`.

For a foreground mount, leave the mounted directory and press Ctrl-C in the terminal running GitFS. To try GitFS without GitHub credentials, use the [local example](mounts.md#local-example).

## Sharing notes

To pick up a note from a different checkout, [sync the writer](synchronization.md#check-a-push) before syncing the reader. Try the [shared notebook](examples.md#search-a-shared-notebook) or watch the [recorded sessions](recordings.md).
