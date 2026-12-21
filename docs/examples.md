---
title: GitFS examples
linktitle: Examples
description: Compare WordPress commits, explore the Linux kernel, inspect Git LFS objects and search a mounted notebook from the terminal.
---

## WordPress

To see where Twenty Twenty-Five added its search block, compare the [two template commits](recordings.md#wordpress-on-github). On a read-only mount of the `gitfs-demo-search` branch, the paths end in the same short IDs as the GitHub commits.

```sh
mkdir wp
gitfs https://github.com/vtemian/WordPress.git wp \
  -o ro,allow_root=false,branch=gitfs-demo-search,depth=16,cache=true
header=wp-content/themes/twentytwentyfive/parts/header.html
diff wp/history/*/*-6396d8e8ab/"$header" wp/history/*/*-2aed8fe8c7/"$header"
```

Look for the new `search` template part. A difference gives `diff` exit status 1. If either commit falls outside the last 16 commits, remount with a larger `depth`.

On Linux, remount with the same options. The **Checkout** line in both reports points to the same directory. GitFS still checks the remote for new commits.

```sh
gitfs status wp
fusermount3 -u wp
gitfs https://github.com/vtemian/WordPress.git wp \
  -o ro,allow_root=false,branch=gitfs-demo-search,depth=16,cache=true
gitfs status wp
cat wp/current/wp-content/themes/twentytwentyfive/parts/search.html
fusermount3 -u wp
```

## Linux kernel

How many Rust files were under `drivers/` in Linux 6.1, 6.12 and 6.18? The [kernel walkthrough](recordings.md#replay-the-linux-kernel-demo) checks three snapshots, writes the counts to a notebook, then recovers a deleted question.

The [replay script](../script/linux/demo.sh) checks the results against the pinned Git tags. Expect 0 files in 6.1, 4 in 6.12 and 63 in 6.18.

## Git LFS

The [local LFS exercise](mounts.md#git-lfs) tracks `*.bin` and stores a binary through GitFS. Compare the pointer in Git with the bytes read through the mount. You can repeat the read with `lfs_enabled=false` to see the pointer instead.

## Search a shared notebook

Start with the [local example](mounts.md#local-example) on Linux. In the second terminal, create two notes and sync them. Mount the branch in a second directory with a read-only index.

```sh
mkdir "$work/mount/current/handoff"
printf 'Retry checkout with a gift card\n' > "$work/mount/current/handoff/test.md"
printf 'Use pnpm\n' > "$work/mount/current/handoff/tools.md"
gitfs sync --wait "$work/mount"
mkdir "$work/reader"
gitfs "$work/remote.git" "$work/reader" -o ro,allow_root=false,search_index=handoff
printf '%s\n' 'gift card' 'pnpm' 'billing' | gitfs search --stdin "$work/reader/current/handoff"
fusermount3 -u "$work/reader"
```

The [index](arguments.md#agent-search) returns one JSON array of matching filenames per line.

```json
["test.md"]
["tools.md"]
[]
```
