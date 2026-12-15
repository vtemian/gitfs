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

## Git LFS

These instructions apply to a build from this branch. The published GitFS 2.0.1 binary predates LFS support. Install `git-lfs` alongside Git on the mounting machine. GitFS uses the Git LFS client for remote transfers. Test authentication with an ordinary clone first. Configure an SSH agent, `ssh_key` or a Git credential helper. The LFS client does not receive GitFS’s `password` option.

For interoperability, commit a tracking rule from an ordinary checkout before adding large files. In the example above, unmount GitFS first, then run these commands from the peer checkout.

```sh
cd "$work/peer"
git lfs install --local
git lfs track '*.bin'
git add .gitattributes
git commit -m 'Track binary assets with Git LFS'
git push origin main
```

Start GitFS with a fresh checkout. The default 10 MiB write limit still applies unless you raise or disable it.

```sh
gitfs "$work/remote.git" "$work/mount" \
    -o "repo_path=$work/lfs-checkout,max_size=512,lfs_size_threshold=0"
```

A file matching `filter=lfs` uses LFS even with a zero threshold. For example, write a binary asset through `current/`. Once the worker pushes, `git -C "$work/remote.git" show main:asset.bin` displays the pointer. Reading `"$work/mount/current/asset.bin"` returns the bytes. A size threshold alone does not add rules to `.gitattributes`, so other Git clients can display pointers for those paths.

GitFS recognizes three-line SHA-256 v1 pointers, including the legacy Hawser URL. It reports the payload size in both views and fetches missing data on first open. It verifies the size and SHA-256 before serving cached data. A missing or corrupt object fails the read. Set `lfs_enabled=false` to work directly with the stored Git blobs. Empty files and Git control files stay in ordinary Git.

The worker writes objects to the checkout’s `.git/lfs/objects` directory and publishes them before pushing the Git branch. If transfer fails, it retries. If the mount stops before recovery, keep the checkout and its LFS directory together. After restoring access, run `git lfs push origin HEAD` in the checkout before pushing pending Git commits.

**Manual uploads.** With `lfs_auto_push=false`, Git commits still travel to the remote. Other clients can encounter missing data until you upload the objects. This mode requires a persistent `repo_path`. After unmounting, run `git lfs push --all origin main` from that checkout, substituting your branch name. Use `lfs_auto_fetch=false` to read only locally cached payloads.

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
