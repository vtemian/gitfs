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
```

If `add-apt-repository` is missing, install `software-properties-common` first. For ARM64, download the [Ubuntu packages](https://github.com/vtemian/gitfs-builder/releases/latest).

### macOS

On **Apple silicon with macOS 26 or later**, install GitFS with Homebrew or use the signed and notarized installer below.

#### Homebrew

```sh
brew install --cask vtemian/tap/gitfs
```

Enter your Mac administrator password when prompted. Homebrew installs `/Applications/GitFS.app` and adds `gitfs` to your path.

Already installed 3.0.0 with the old ZIP cask? Unmount your GitFS volumes, then run `brew update` and `brew reinstall --cask vtemian/tap/gitfs`. The version stays at 3.0.0.

#### Install without Homebrew

[Download GitFS 3.0.0 for macOS (.pkg)](https://github.com/vtemian/gitfs/releases/download/macos-v3.0.0/GitFS-3.0.0-macos-arm64.pkg) and its [SHA-256 checksum](https://github.com/vtemian/gitfs/releases/download/macos-v3.0.0/GitFS-3.0.0-macos-arm64.pkg.sha256). Run this in the download directory to verify the package and open Installer if the checksum matches.

```sh
shasum -a 256 -c GitFS-3.0.0-macos-arm64.pkg.sha256 &&
  open -W ./GitFS-3.0.0-macos-arm64.pkg
```

Follow the installer prompts. Add the bundled helper to your path in this terminal and put the same line in your shell profile (for example, `~/.zshrc`) for future sessions.

```sh
export PATH="/Applications/GitFS.app/Contents/Helpers:$PATH"
```

#### Before the first mount

Enable **GitFS** in **System Settings → General → Login Items & Extensions → File System Extensions**. To check the extension and see the mount command, run `open /Applications/GitFS.app`.

The macOS helper starts a private [FSKit](https://developer.apple.com/documentation/fskit) session. For a [local test](mounts.md#local-example), follow the setup through `mkdir "$work/mount"`, then use the [macOS mount example](https://github.com/vtemian/homebrew-tap#gitfs). The `mount -t fuse.gitfs` commands in this guide are for Linux.

Once mounted, the same file operations work on both platforms. To unmount, close open files and leave the directory. Use `umount "$work/mount"` for the local example or `umount memory` for [your GitHub repository](#agent-memory).

**Receiving changes from another clone.** Keep the default `current/` layout. GitFS uses FSKit cache notifications on macOS 27 or later when built with Swift 6.4 or later. If an app still shows an old version after the mount has picked up a change, close and reopen the affected file or directory.

On macOS 27.0.1 with `current_path=/`, looking up a missing top-level name can keep it inaccessible after a peer adds it. Remount to clear that lookup. GitFS also blocks creation of the volume’s `.fseventsd` directory and its `fseventsd-uuid` file to keep the system event log out of Git.

#### Build the macOS app from source

**Build from a checkout containing `script/build-macos`.** Use Xcode 26 or later, Rust 1.91 or later and an Apple Developer team that supports the [FSKit Module capability](https://developer.apple.com/help/account/reference/supported-capabilities-macos). A free Personal Team cannot sign the extension. Replace `YOUR_TEAM_ID` with your team ID. Xcode can register the app and extension identifiers and create the development profile.

```sh
brew install xcodegen pkg-config openssl@3
DEVELOPMENT_TEAM=YOUR_TEAM_ID make macos-app
app="$PWD/target/macos/Build/Products/Release/GitFS.app"
open "$app"
```

Enable the extension as described above and keep the app in place. In the same terminal, add its helper to your path.

```sh
export PATH="$app/Contents/Helpers:$PATH"
```

**Testing without a signing team.** Run `make test-protocol` from the checkout. It exercises the Swift volume and Rust sync engine against a local Git repository without mounting a directory in macOS.

### Linux

Install FUSE 3 and OpenSSL 3. Download GitFS 3.0.0 for [x86-64](https://github.com/vtemian/gitfs/releases/download/v3.0.0/gitfs-3.0.0-x86_64-unknown-linux-gnu.tar.gz) or [ARM64](https://github.com/vtemian/gitfs/releases/download/v3.0.0/gitfs-3.0.0-aarch64-unknown-linux-gnu.tar.gz).

Verify the archive against [SHA256SUMS](https://github.com/vtemian/gitfs/releases/download/v3.0.0/SHA256SUMS), extract it and install the executable from the extracted folder.

```sh
sudo install -m 755 gitfs /usr/local/bin/
```

### Build from source

For the FSKit build, follow the [macOS instructions](#macos). On Linux, use Rust 1.91 or later with Cargo.

- **Ubuntu or Debian** — `sudo apt-get install build-essential pkg-config libssl-dev fuse3 git`

```sh
git clone --branch v3.0.0 https://github.com/vtemian/gitfs.git
cd gitfs
cargo install --locked --path .
```

Make sure Cargo’s bin directory is on your `PATH` for [user mounts](mounts.md#local-example). For a [system mount](mounts.md#linux-mount), install the executable on the system path too.

## Agent memory

Follow [Keep a coding agent’s memory across sessions](agent-memory.md) to mount a private GitHub repository, save a `memory.md` file and verify that a fresh session can read it. The guide also shows how to recover an earlier decision.

## Directory structure

- `memory/current/` contains the files on your branch. Edit them with any editor.
- `memory/history/` contains a read-only copy of each commit, grouped by date. You can [compare two versions](_index.md#browse-snapshots) or copy an old file back into `current/`.

Close open files and run `umount memory` from the directory above the mount. To try GitFS without GitHub credentials, use the [local example](mounts.md#local-example).

## Sharing notes

To share a note, close it and [verify the push](synchronization.md#check-a-push). The other mount picks up the change on a later fetch. Reopen the note there and check the new text. Try the [shared notebook](examples.md#search-a-shared-notebook) or watch the [recorded sessions](recordings.md).
