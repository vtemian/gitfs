---
title: Install and use GitFS
linktitle: Install GitFS
menu:
  global:
    weight: 2
---

## Installation

Follow the [build instructions](../README.md#build-and-install) for Linux or macOS. Run `gitfs --version` to identify the installed executable. The Rust executable replaces the previous package and uses the same command name.

## Local example

This creates a temporary bare remote with a main branch and a single initial commit. Git must have a committer name and email configured.

```sh
work=$(mktemp -d)
git init --bare --initial-branch=main "$work/remote.git"
git clone "$work/remote.git" "$work/peer"
git -C "$work/peer" commit --allow-empty -m "Initial commit"
git -C "$work/peer" push origin HEAD:main
mkdir "$work/mount"
echo "$work"
gitfs "$work/remote.git" "$work/mount" \
    -o "repo_path=$work/checkout,foreground=true,allow_root=false,log=-,log_level=info"
```

In another shell set `work` to the printed directory. Write a file and inspect the resulting commit after the worker logs a successful push.

```sh
printf 'hello\n' > "$work/mount/current/hello.txt"
git -C "$work/remote.git" log -1 --stat
ls "$work/mount/history"
```

Snapshots have names like `history/2026-01-15/12-33-26-b6758e0c38/`. Dates and times use the mounting machine's local time. Each snapshot contains the tree at the named commit, including Git's executable bits and symlinks. Following an absolute symlink can lead outside a mount. Only mount repositories you trust.

## Permissions and limits

The default branch is `main`. Specify `-o branch=other` for another existing branch. The mount point must be an empty directory. Use `allow_root=false` for an owner-only mount. Sharing through `allow_other` or `allow_root` may require `user_allow_other` in the host's FUSE configuration.

GitFS hides `.git` and empty-directory placeholders from working listings. It rejects writes to ignored paths and submodules. Git stores file contents, executable bits and symlink targets. Hard-link relationships, owners, timestamps and extended attributes do not round-trip through Git. Special device nodes and extended attributes are unsupported.

## Shutdown and recovery

Close open files and leave the mount point. Use Ctrl-C in the foreground, `fusermount3 -u MOUNT` on Linux, or `umount MOUNT` on macOS. Shutdown waits for a final synchronization. A file's successful close or fsync does not guarantee a completed push.

If the final push or commit fails, inspect the path in the error or log. Preserve a copy before resolving divergent histories. These commands show pending work, including any edits that did not reach a commit.

```sh
checkout="$work/checkout"
git -C "$checkout" status --short
git -C "$checkout" diff HEAD
git -C "$checkout" log --oneline --branches --not --remotes
```

An explicit `repo_path` stays on disk. A later mount requires the same remote and branch, an unlocked GitFS checkout, a clean worktree, and no outstanding local commits. Recover pending work first or point the next mount at an empty directory. The default temporary checkout may be cleared by the OS.

See [mount options](arguments.md) for authentication and timing.
