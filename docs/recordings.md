---
title: Demo recordings
description: Watch GitFS read old Linux releases, recover a deleted note and edit a WordPress theme.
---

These recordings use older releases of GitFS. You can watch the terminal sessions with `asciinema play`. To try the current version, follow the [installation guide](usage.md#installation).

## Replay the Linux kernel demo

[Watch the video](../recordings/GitFS-Linux.mp4?raw=true) or [download the recording](../recordings/linux-240.cast).

Which Linux drivers used Rust in 6.1, 6.12 and 6.18? The [first session](../script/linux/first.sh) saves lists of `.rs` files under `/notes`. The [second session](../script/linux/second.sh) starts with a fresh checkout, finishes the report and recovers a deleted task from `/history/handoff`.

The [replay script](../script/linux/demo.sh) mounts four tags from [torvalds/linux](https://github.com/torvalds/linux) read-only and writes notes to a temporary local branch. Allow space for five kernel checkouts.

```sh
sudo bash script/linux/demo.sh </dev/null
```

## WordPress for a coding agent

[Download the recording](../recordings/wordpress-240.cast) to see how the themes in [WordPress](https://github.com/vtemian/WordPress/tree/gitfs-demo-search) changed between 2010 and 2026.

The [first session](../script/agent-queries.sh) compares two snapshots. The [second](../script/history-queries.sh) adds a third, writes a report and reads a deleted note. The [replay script](../script/wordpress-240.sh) pushes only to a temporary local repository.

```sh
sudo bash script/wordpress-240.sh </dev/null
```

Both replay scripts above run from the GitFS repository root. They use Ubuntu 24.04, GitFS 2.4.0, Git, FUSE 3, tree, diffutils and util-linux. They require mount and network namespace privileges.

## WordPress on GitHub

To read the theme from the public fork on Linux, mount just the latest commit in an empty directory. The `allow_other` option lets other local users read the mount.

```sh
mkdir wp
sudo mount -t fuse.gitfs -o ro,allow_other,branch=gitfs-demo-search,depth=1 \
  https://github.com/vtemian/WordPress.git wp
grep '^Theme Name:' wp/current/wp-content/themes/twentytwentyfive/style.css
sudo umount wp
```

The [original session](../recordings/wordpress.cast) adds a search block to Twenty Twenty-Five. Compare the commits for [search.html](https://github.com/vtemian/WordPress/commit/6396d8e8abcd94175c84b91a26bb17fd553696ff) and [header.html](https://github.com/vtemian/WordPress/commit/2aed8fe8c7ff2f4fe3c427467ed071948bf2d428). The [debug session](../recordings/wordpress-debug.cast) shows a merge and recovery after an SSH failure.

**This [script](../script/demo.sh) requires GitFS 2.0.1.** Its `--install` flag reinstalls that version. Use a disposable Ubuntu 24.04 amd64 machine with 2.0.1 already installed, Git, FUSE 3, tree and SSH push access to your own WordPress fork.

```sh
export GITFS_DEMO_WORK="$HOME/wp-demo-$(date +%s)"
script/demo.sh --wordpress YOUR_GITHUB_LOGIN
script/wordpress-debug.sh "$HOME/.ssh/id_ed25519"
```

The scripts leave a new branch on the fork and two local clones. The [debug script](../script/wordpress-debug.sh) uses a separate SSH agent to interrupt and restore access.
