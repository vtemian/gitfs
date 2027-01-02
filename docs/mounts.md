---
title: Working with mounts
description: Mount a public branch or a local Git repository, verify a push and recover unpublished changes.
---

## Linux mount

To explore a public GitHub repository, mount it read-only. You need FUSE 3 and `gitfs` on the system path. The Ubuntu package installs it in `/usr/bin`.

```sh
mkdir demo
sudo mount -t fuse.gitfs -o ro,allow_other \
  https://github.com/vtemian/gitfs.git demo
ls demo/current
ls demo/history
```

Compare the current version with [GitFS 2.0.0](https://github.com/vtemian/gitfs/releases/tag/v2.0.0), then unmount. The wildcards match the date and time of that commit in your time zone.

```sh
grep '^version =' demo/current/Cargo.toml
grep '^version =' demo/history/*/*-ec55f4e2e5/Cargo.toml
sudo umount demo
```

`allow_other` lets other local users read the files. `sudo` uses root’s credentials. For a [private repository](agent-memory.md#mount-a-private-repository), run `mount` as your own user with `allow_root=false`.

The user mounts below assume [util-linux 2.35 or later](https://man7.org/linux/man-pages/man8/mount.8.html), unprivileged FUSE access and an empty directory you own.

## Local example

Try a writable mount without a GitHub account. Create a temporary repository with a `main` branch and a second copy called `peer` for testing changes from another writer.

```sh
work=$(mktemp -d)
git init --bare --initial-branch=main "$work/remote.git"
git clone "$work/remote.git" "$work/peer"
git -C "$work/peer" config user.name Sam
git -C "$work/peer" config user.email sam@example.org
git -C "$work/peer" commit --allow-empty -m "Initial commit"
git -C "$work/peer" push origin HEAD:main
mkdir "$work/mount"
mount -t fuse.gitfs -o "allow_root=false,repo_path=$work/checkout" \
  "$work/remote.git" "$work/mount"
```

Write a file and read it back through the mount.

```sh
printf 'hello\n' > "$work/mount/current/hello.txt"
cat "$work/mount/current/hello.txt"
```

Now check the branch in the bare repository. If the file is missing, let GitFS finish the batch and repeat this check.

```sh
git -C "$work/remote.git" show main:hello.txt
```

Once the remote prints `hello`, try [restoring the file](filesystem.md#restore-a-deleted-file) or [editing it from two places](synchronization.md#two-writers) in the same shell. When done, run `umount "$work/mount"`.

## Checking and requesting sync

Close all files open for writing. GitFS batches nearby edits, commits locally and tries to push. A new snapshot in `history/` shows that a commit exists locally. [Check the remote branch](synchronization.md#check-a-push) to confirm delivery.

Ordinary file operations cannot request an immediate push or wait for one to succeed. The worker retries network failures while the mount stays open. If a change stalls, check the [log](arguments.md#fuse-and-logging) for errors. [Manual LFS uploads](#git-lfs) still require a separate transfer.

## Shallow clones and persistent checkouts

For a large repository, start with the latest commit and reuse the checkout on the next mount. Shallow transfers require Git on your `PATH`.

```sh
mkdir -p wp
mount -t fuse.gitfs -o ro,allow_root=false,branch=gitfs-demo-search,depth=1,cache=true \
  https://github.com/vtemian/WordPress.git wp
ls wp/current
umount wp
```

- `depth=1` includes every file at the tip. Use `depth=50` for recent history or omit it for all available commits. Merges can bring in multiple commits at one depth. Later commits extend the history from the original boundary.
- By default the checkout is temporary. `cache=true` stores a private copy under `$XDG_CACHE_HOME/gitfs` or `$HOME/.cache/gitfs`, keyed by remote, branch and depth. Set `cache_dir` for another private location. Keep credentials out of stored URLs.
- Each checkout serves one active mount. Remounting needs remote access, a clean checkout and no unpublished commits. A different depth selects a new cache entry. For an explicit `repo_path`, keep the same depth.
- GitFS keeps cached checkouts until you remove them. Unmount first and check for [unsent changes](#shutdown-and-recovery), including local LFS objects.

## Git LFS

Check `git lfs version` as the mounting user. Ubuntu packages include Git and Git LFS. Configure your SSH agent, `ssh_key` or a Git credential helper. The LFS client cannot use GitFS’s `password` option.

After the [local example](#local-example), unmount and use the same shell to pull the commit that added `hello.txt` before pushing a tracking rule.

```sh
cd "$work/peer"
git pull --ff-only origin main
git lfs install --local
git lfs track '*.bin'
git add .gitattributes
git commit -m 'Track binary assets with Git LFS'
git push origin main
```

Use a fresh checkout. Raise the default 10 MiB write limit to 512 MiB and select files using only `.gitattributes`.

```sh
mount -t fuse.gitfs -o "allow_root=false,repo_path=$work/lfs-checkout" \
  -o max_size=512,lfs_size_threshold=0 \
  "$work/remote.git" "$work/mount"
printf 'example\n' > "$work/mount/current/asset.bin"
cat "$work/mount/current/asset.bin"
```

The mount prints `example`. Check the remote branch again until you see an LFS pointer for the new file.

```sh
git -C "$work/remote.git" show main:asset.bin
```

Run `umount "$work/mount"` when finished. Empty files stay in ordinary Git. A size threshold alone does not add tracking rules for other Git clients.

GitFS checks the payload size and SHA-256 before serving it. Missing objects download on open or on first read with [zero-message opens](arguments.md#kernel-cache-behavior). Use `lfs_auto_fetch=false` for cached objects only or `lfs_enabled=false` to see raw Git blobs.

GitFS uploads objects before pushing commits and retries on failure. Keep the checkout and its `.git/lfs/objects` together. After unmounting and restoring access, run `git lfs push origin HEAD` from the checkout before pushing pending commits.

`lfs_auto_push=false` requires a persistent checkout. Other clients can receive commits before the objects arrive. After unmounting, read each missing object's SHA-256 from the Git pointer. Run `git lfs push --object-id origin OID` in the saved checkout, replacing `OID` with the hexadecimal digest alone. Uploading the entire history can fail if this checkout never downloaded older objects.

## Permissions and limits

Start with an empty mount point and an existing branch. The default is `main`. Change it with `-o branch=other`. On Linux, use `allow_root=false` for an owner-only mount. Sharing through `allow_other` or `allow_root` may require `user_allow_other` in the host’s FUSE configuration. On macOS, FSKit manages access to the mount.

GitFS hides `.git` and empty-directory placeholders. It rejects writes to ignored paths and submodules. Git preserves content, executable bits and symlink targets. Hard links, ownership, timestamps and extended attributes do not round-trip. Absolute symlinks can point outside the mount. Mount only repositories you trust.

## Shutdown and recovery

Close open files and leave the mount directory. Run `umount MOUNT` as the mounting user or `sudo umount MOUNT` for a system mount. On Linux, [unprivileged unmounts](https://man7.org/linux/man-pages/man8/umount.8.html) work when the kernel mount table records your user ID. Use the mount point as the argument.

GitFS attempts one last sync. A successful close, `fsync` or unmount alone cannot confirm a push.

If the final commit or push fails, **copy the retained checkout** from the path in the error or log. The OS may clean up temporary directories. Inspect pending files and unpublished commits before attempting recovery.

```sh
checkout=/path/from/the/error
git -C "$checkout" status --short
git -C "$checkout" diff HEAD
git -C "$checkout" log --oneline --branches --not --remotes
```

Recover pending work before reusing a checkout. A merge commit retains both parents. See [conflicting edits](how-it-works.md#conflicting-edits) for which changes GitFS keeps and [how to compare the two versions](synchronization.md#two-writers).
