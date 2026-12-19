---
title: Examples
description: Compare WordPress templates, trace Rust in the Linux kernel, store a binary with Git LFS and search a shared notebook.
---

## WordPress

When did the search box appear in the Twenty Twenty-Five header? These two commits on a [WordPress fork](https://github.com/vtemian/WordPress/tree/gitfs-demo-search) added the [search block](https://github.com/vtemian/WordPress/commit/6396d8e8abcd94175c84b91a26bb17fd553696ff) and then [included it in the header](https://github.com/vtemian/WordPress/commit/2aed8fe8c7ff2f4fe3c427467ed071948bf2d428).

Start in an empty directory. Fetch the recent history and keep the checkout for a second mount.

```sh
mkdir wp
gitfs https://github.com/vtemian/WordPress.git wp \
  -o ro,allow_root=false,branch=gitfs-demo-search,depth=16,cache=true
header=wp-content/themes/twentytwentyfive/parts/header.html
diff wp/history/*/*-6396d8e8ab/"$header" wp/history/*/*-2aed8fe8c7/"$header"
```

```text
1a2
> <!-- wp:template-part {"slug":"search"} /-->
```

`diff` returns 1 for a difference. If the branch advances beyond these commits, remount with a larger `depth`. A GitFS snapshot name ends with ten digits of the commit ID.

Unmount and repeat the mount with the same options. The **Checkout** line in both reports points to the same directory. GitFS still checks the remote for new commits.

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

How many Rust source files were under `drivers/` in Linux 6.1, 6.12 and 6.18? One shell counts files in the first two releases and writes a question in a notebook. A second shell mounts the notebook afresh, adds 6.18 and reads the deleted question from history.

From the [GitFS source tree](https://github.com/vtemian/gitfs), run the replay on Linux with GitFS, Git, FUSE 3, `tree`, diffutils and util-linux. It needs mount and network namespaces and space for five kernel checkouts.

```sh
sudo bash script/linux/demo.sh </dev/null
```

```text
Rust files under drivers/
   0 drivers/6.1
   4 drivers/6.12
  63 drivers/6.18
```

The [host script](../script/linux/demo.sh) fetches four pinned tags, starting with 6.0. It mounts the sources read-only and pushes notebook changes to a disposable local repository. The [first](../script/linux/first.sh) and [second](../script/linux/second.sh) shells have only file tools. The host checks both lists and the final report against Git.

## Git LFS

Start in `gitfs-demo/` after the [local example](usage.md#local-example), with `notes` unmounted. Git LFS stores file contents separately from Git. Track `*.bin` in the ordinary clone first, so other Git clients know how to read the files.

```sh
git -C writer pull --ff-only
git -C writer lfs install --local
git -C writer lfs track '*.bin'
git -C writer add .gitattributes
git -C writer commit -m 'Track binary attachments'
git -C writer push origin main
```

Write a small binary through GitFS. The tracking rule applies even to this four-byte file. GitFS uploads the contents before pushing the commit.

```sh
gitfs "$PWD/origin.git" notes -o allow_root=false
printf '\001\002\003\004' > notes/current/sample.bin
gitfs sync --wait notes
git -C origin.git show main:sample.bin
fusermount3 -u notes
```

The Git blob is a pointer. Its last line reads `size 4`. Mount again with a fresh checkout to fetch the actual bytes.

```sh
gitfs "$PWD/origin.git" notes -o ro,allow_root=false
od -An -t u1 notes/current/sample.bin
fusermount3 -u notes
```

`od` prints `1 2 3 4`. For files larger than 10 MiB, raise [`max_size`](arguments.md#checkout-and-views) on the writable mount. The LFS size threshold alone does not write a tracking rule.

## Search a shared notebook

Start in `gitfs-demo/` after the [local example](usage.md#local-example), with `notes` unmounted. On Linux, one process can leave notes for another to search. Write two handoff files and let GitFS push them.

```sh
gitfs "$PWD/origin.git" notes -o allow_root=false
mkdir notes/current/handoff
printf 'Call the ranger before crossing\n' > notes/current/handoff/route
printf 'Pack a spare map\n' > notes/current/handoff/gear
gitfs sync --wait notes
fusermount3 -u notes
```

Mount the same branch read-only. `search_index` names a directory relative to `current/`. Send one literal query per line to the same process, then read the file it found.

```sh
gitfs "$PWD/origin.git" notes -o ro,allow_root=false,search_index=handoff
printf '%s\n' 'ranger' 'map' 'tent' | gitfs search --stdin notes/current/handoff
cat notes/current/handoff/route
fusermount3 -u notes
```

```text
["route"]
["gear"]
[]
Call the ranger before crossing
```

The index lives in memory. It covers only the files directly in `handoff/`. See [search limits](arguments.md#agent-search).
