---
title: GitFS examples
linktitle: Examples
description: Compare WordPress commits, explore the Linux kernel, inspect Git LFS objects and search a mounted notebook from the terminal.
---

## WordPress

To see where Twenty Twenty-Five added its search block, compare the [two template commits](recordings.md#wordpress-on-github). On a read-only mount of the `gitfs-demo-search` branch, the paths end in the same short IDs as the GitHub commits.

```sh
mkdir wp
mount -t fuse.gitfs -o ro,allow_root=false,branch=gitfs-demo-search,depth=16,cache=true \
  https://github.com/vtemian/WordPress.git wp
header=wp-content/themes/twentytwentyfive/parts/header.html
diff wp/history/*/*-6396d8e8ab/"$header" wp/history/*/*-2aed8fe8c7/"$header"
```

Look for the new `search` template part. A difference gives `diff` exit status 1. If either commit falls outside the last 16 commits, remount with a larger `depth`.

Remount with the same options to reuse the [cached checkout](mounts.md#shallow-clones-and-persistent-checkouts). GitFS still checks the remote for new commits.

```sh
umount wp
mount -t fuse.gitfs -o ro,allow_root=false,branch=gitfs-demo-search,depth=16,cache=true \
  https://github.com/vtemian/WordPress.git wp
cat wp/current/wp-content/themes/twentytwentyfive/parts/search.html
umount wp
```

## Linux kernel

How many Rust files were under `drivers/` in Linux 6.1, 6.12 and 6.18? The [kernel walkthrough](recordings.md#replay-the-linux-kernel-demo) checks three snapshots, writes the counts to a notebook, then recovers a deleted question.

The [replay script](../script/linux/demo.sh) checks the results against the pinned Git tags. Expect 0 files in 6.1, 4 in 6.12 and 63 in 6.18.

## Git LFS

The [local LFS exercise](mounts.md#git-lfs) tracks `*.bin` and stores a binary through GitFS. Compare the pointer in Git with the bytes read through the mount. You can repeat the read with `lfs_enabled=false` to see the pointer instead.

## Search a shared notebook

Start with the [local example](mounts.md#local-example) on Linux. Leave the mount running and create two notes.

```sh
mkdir "$work/mount/current/handoff"
printf 'Retry checkout with a gift card\n' > "$work/mount/current/handoff/test.md"
printf 'Use pnpm\n' > "$work/mount/current/handoff/tools.md"
```

Check that both notes reached the remote before opening a second mount. Repeat these checks until both print the text you wrote.

```sh
git -C "$work/remote.git" show main:handoff/test.md
git -C "$work/remote.git" show main:handoff/tools.md
```

Mount the branch read-only. Search the Markdown files for a literal phrase and read the matching note.

```sh
mkdir "$work/reader"
mount -t fuse.gitfs -o ro,allow_root=false "$work/remote.git" "$work/reader"
notes="$work/reader/current/handoff"
grep -Fl 'gift card' "$notes"/*.md
cat "$notes/test.md"
```

`grep` prints the path to `test.md`. Try `pnpm` for `tools.md` or `billing` for no matches (exit status 1). These searches read the files directly and work without an [index](arguments.md#agent-search).

When finished, unmount both directories.

```sh
umount "$work/reader"
umount "$work/mount"
```
