---
title: Working with mounts
description: Mount a public branch or a local Git repository, check for pending changes and recover an interrupted push.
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

`allow_other` lets other local users read the files. `sudo` uses root’s credentials. For a private repository, [mount as your own user](agent-memory.md#mount-a-private-repository).

## Local example

Try a writable mount without a GitHub account. Git needs a committer name and email. In one terminal, create a temporary repository with a `main` branch.

```sh
work=$(mktemp -d)
git init --bare --initial-branch=main "$work/remote.git"
git clone "$work/remote.git" "$work/peer"
git -C "$work/peer" config user.name Sam
git -C "$work/peer" config user.email sam@example.org
git -C "$work/peer" commit --allow-empty -m "Initial commit"
git -C "$work/peer" push origin HEAD:main
mkdir "$work/mount"
echo "$work"
gitfs "$work/remote.git" "$work/mount" \
  -o "repo_path=$work/checkout,foreground=true,allow_root=false"
```

In a second terminal, replace `/path/from/echo` with the directory printed above. Write a file and check that it reached the remote.

```sh
work=/path/from/echo
printf 'hello\n' > "$work/mount/current/hello.txt"
gitfs sync --wait "$work/mount"
git -C "$work/remote.git" log -1 --stat
ls "$work/mount/history"
```

The latest commit should include `hello.txt`. Press Ctrl-C in the first terminal to unmount.

## Checking and requesting sync

Run these commands as the user who mounted the repository. Replace `memory` with your mount point or omit it inside the mount.

```sh
gitfs status memory
gitfs sync --wait memory
```

- **`status`** shows open writers, pending paths, the checkout location, local and last fetched commits, and any failed operation or scheduled retry. It reads local state.
- **`sync`** queues a fresh fetch, merge and push. Close all writers first to skip the five-second wait.
- **`sync --wait`** waits for the result. A failure or a 120-second timeout returns an error. The background worker continues after a timeout and retries network failures. [Manual LFS uploads](#git-lfs) remain manual.

To mount a local repository named `sync` or `status`, give its path as `./sync` or `./status`.

## Shallow clones and persistent checkouts

For a large repository, start with the latest commit and reuse the checkout on the next mount. Shallow transfers require Git on your `PATH`.

```sh
mkdir -p wp
gitfs https://github.com/vtemian/WordPress.git wp \
  -o ro,branch=gitfs-demo-search,depth=1,cache=true \
  -o foreground=true,allow_root=false
```

- `depth=1` includes every file at the tip. Use `depth=50` for recent history or omit it for all available commits. Merges can bring in multiple commits at one depth. Later commits extend the history from the original boundary.
- By default the checkout is temporary. `cache=true` stores a private copy under `$XDG_CACHE_HOME/gitfs` or `$HOME/.cache/gitfs`, keyed by remote, branch and depth. Set `cache_dir` for another private location. Keep credentials out of stored URLs.
- Each checkout serves one active mount. Remounting needs remote access, a clean checkout and no unpublished commits. A different depth selects a new cache entry. For an explicit `repo_path`, keep the same depth.
- GitFS keeps cached checkouts until you remove them. Unmount first and check for [unsent changes](#shutdown-and-recovery), including local LFS objects.

## Git LFS

Check `git lfs version` as the mounting user. Ubuntu packages include Git and Git LFS. Configure your SSH agent, `ssh_key` or a Git credential helper. The LFS client cannot use GitFS’s `password` option.

After the [local example](#local-example), unmount and run the following in the second terminal. Pull the commit that added `hello.txt` before pushing a tracking rule.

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
gitfs "$work/remote.git" "$work/mount" \
  -o "repo_path=$work/lfs-checkout,max_size=512,lfs_size_threshold=0" \
  -o foreground=true,allow_root=false
```

In the first terminal, write a few bytes and compare what Git stores with what the mount returns.

```sh
printf 'example\n' > "$work/mount/current/asset.bin"
gitfs sync --wait "$work/mount"
git -C "$work/remote.git" show main:asset.bin
cat "$work/mount/current/asset.bin"
```

Git shows an LFS pointer. The mount prints `example`. Empty files stay in ordinary Git. A size threshold alone does not add tracking rules for other Git clients.

GitFS checks the payload size and SHA-256 before serving it. Missing objects download on open or on first read with [zero-message opens](arguments.md#kernel-cache-behavior). Use `lfs_auto_fetch=false` for cached objects only or `lfs_enabled=false` to see raw Git blobs.

GitFS uploads objects before pushing commits and retries on failure. Keep the checkout and its `.git/lfs/objects` together. After unmounting and restoring access, run `git lfs push origin HEAD` from the checkout before pushing pending commits.

`lfs_auto_push=false` requires a persistent checkout. Other clients can receive commits before the objects arrive. After unmounting, read each missing object's SHA-256 from the Git pointer. Run `git lfs push --object-id origin OID` in the saved checkout, replacing `OID` with the hexadecimal digest alone. Uploading the entire history can fail if this checkout never downloaded older objects.

## Permissions and limits

Start with an empty mount point and an existing branch. The default is `main`. Change it with `-o branch=other`. On Linux, use `allow_root=false` for an owner-only mount. Sharing through `allow_other` or `allow_root` may require `user_allow_other` in the host’s FUSE configuration. On macOS, FSKit manages access to the mount.

GitFS hides `.git` and empty-directory placeholders. It rejects writes to ignored paths and submodules. Git preserves content, executable bits and symlink targets. Hard links, ownership, timestamps and extended attributes do not round-trip. Absolute symlinks can point outside the mount. Mount only repositories you trust.

## Shutdown and recovery

Close open files and leave the mount directory. Press Ctrl-C in the foreground, run `fusermount3 -u MOUNT` on Linux or `umount MOUNT` on macOS. GitFS attempts one last sync. A successful file close or `fsync` alone cannot confirm a push.

If the final commit or push fails, **copy the retained checkout** from the path in the error or log. The OS may clean up temporary directories. Inspect pending files and unpublished commits before attempting recovery.

```sh
checkout=/path/from/the/error
git -C "$checkout" status --short
git -C "$checkout" diff HEAD
git -C "$checkout" log --oneline --branches --not --remotes
```

Recover pending work before reusing a checkout. For [conflicts](how-it-works.md#synchronization), GitFS keeps the entire local version of the affected file, including local deletions. The merge commit retains both parents.
