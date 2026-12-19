---
title: Getting started
description: Install GitFS on Ubuntu, create a local Git repository and see a file arrive on the remote.
---

## Installation

On Ubuntu 22.04, 24.04 or 26.04 for x86-64, use the [GitFS PPA](https://launchpad.net/~vladtemian/+archive/ubuntu/gitfs). The examples below use GitFS 2.5.0 and Git. The `tree` utility prints the directory layout.

```sh
sudo add-apt-repository -y ppa:vladtemian/gitfs
sudo apt-get update
sudo apt-get install -y gitfs git tree
gitfs --version
```

If `add-apt-repository` is missing, install `software-properties-common` first. For ARM64, use the [Ubuntu packages](https://github.com/vtemian/gitfs-builder/releases/tag/v2.5.0-ppa84).

The [release archives](https://github.com/vtemian/gitfs/releases/tag/v2.5.0) include Linux and macOS binaries. Verify the archive against `SHA256SUMS` before extracting it. Linux requires FUSE 3 and OpenSSL 3. On macOS, install and enable macFUSE. The macOS binaries are not notarized.

### Build from source

The [source tree](https://github.com/vtemian/gitfs) requires Rust 1.91 or later, Cargo, a C compiler, pkg-config and the OpenSSL development files. From the project root on Linux, run

```sh
cargo build --release --locked
target/release/gitfs --version
```

Put the resulting `gitfs` binary on your path. For `sudo mount` the binary must be on the system path.

## Local example

Start in a directory you can write to. This example uses a local repository as the remote so you can try GitFS without a GitHub account. Run the commands in one terminal as your own user.

GitFS needs an existing branch. Create `main` with one empty commit. Keep the `writer` clone for later.

```sh
mkdir gitfs-demo
cd gitfs-demo
git init --bare --initial-branch=main origin.git
git clone origin.git writer
git -C writer config user.name Sam
git -C writer config user.email sam@example.org
git -C writer commit --allow-empty -m 'Start the notebook'
git -C writer push origin main
```

Mount the branch in an empty directory and write a file.

```sh
mkdir notes
gitfs "$PWD/origin.git" notes -o allow_root=false
printf 'Meet at the bridge\n' > notes/current/plan.txt
```

GitFS commits and pushes automatically after the last writer closes and five seconds pass without edits. To check the result right away, ask GitFS to finish the batch and wait for the push.

```sh
gitfs sync --wait notes
git -C origin.git log -1 --oneline
git -C origin.git show main:plan.txt
```

The last command reads `Meet at the bridge` from the remote. Leave the mount before unmounting it. On Linux, run this from `gitfs-demo/`.

```sh
fusermount3 -u notes
```

On macOS use `umount` instead. Keep `gitfs-demo/` to [restore a deleted file](filesystem.md#restore-a-deleted-file).

## Linux mount

The Ubuntu package also works with `mount -t fuse.gitfs`. The mount point must exist and be empty.

### WordPress on GitHub

Read a theme from the [WordPress fork](https://github.com/vtemian/WordPress/tree/gitfs-demo-search) without downloading the full history. Start in a directory where `wp` does not already exist.

```sh
mkdir wp
sudo mount -t fuse.gitfs -o ro,allow_other,branch=gitfs-demo-search,depth=1 \
  https://github.com/vtemian/WordPress.git wp
grep '^Theme Name:' wp/current/wp-content/themes/twentytwentyfive/style.css
sudo umount wp
```

`ro` prevents writes. `allow_other` lets other local users read the public files. With `sudo`, GitFS uses root’s credentials. For private repositories, mount as your own user and omit `allow_other`.

## Shallow clones and persistent checkouts

`depth=1` downloads the latest commit and all its files. Omit `depth` for full history. Later commits extend a shallow checkout. Shallow transfers require Git on the mounting user’s path.

`cache=true` keeps a private checkout under `$XDG_CACHE_HOME/gitfs` or `$HOME/.cache/gitfs`. GitFS looks it up by remote, branch and depth. Remounting still requires access to the remote. Only one mount can use a checkout at a time. See the [WordPress example](examples.md#wordpress).

## Checking and requesting sync

Run `gitfs status notes` to see whether a file is still open, a commit is waiting to go out or a fetch failed. Close the files and run `gitfs sync --wait notes` to check the push. See what happens when [two writers edit the same file](synchronization.md#two-writers).

## Sharing notes

### Replay the Linux kernel demo

In the [recording](../recordings/linux-240.cast), one shell leaves a question about Rust drivers for the next. The second shell answers it, removes the question and reads it again from history. [Run both sessions](examples.md#linux-kernel) on a disposable repository.

### WordPress for a coding agent

In the [WordPress recording](../recordings/wordpress-240.cast), two sessions compare theme directories across 16 years. They share lists through a writable notebook. To try the same approach, [compare two snapshots](examples.md#wordpress) and [search a handoff](examples.md#search-a-shared-notebook).

## Git LFS

The Ubuntu package includes Git LFS. Other installations need `git-lfs` on the mounting user’s path. [Store a binary file](examples.md#git-lfs) and compare the pointer in Git with the bytes in the mount.

## Permissions and limits

A mount starts in an empty directory. `allow_root=false` limits it to the mounting user. See [file permissions](filesystem.md#permissions-and-limits) and [mount options](arguments.md#fuse-and-logging) before sharing it.

## Shutdown and recovery

Close files, leave the mount and wait for sync before unmounting. If a push fails, [recover the checkout](synchronization.md#after-a-failed-unmount) before deleting anything.
