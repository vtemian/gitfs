---
title: Install and use GitFS
linktitle: Install GitFS
menu:
  global:
    weight: 2
---

## Installation

Download the archive for your CPU and OS from [GitHub Releases](https://github.com/vtemian/gitfs/releases) and verify it against `SHA256SUMS`. Linux builds require FUSE 3 and OpenSSL 3. macOS builds require macFUSE and are not notarized. Extract the archive and install `gitfs` on your PATH.

On Ubuntu 22.04, 24.04 or 26.04, install from the [GitFS PPA](https://launchpad.net/~vladtemian/+archive/ubuntu/gitfs).

```sh
sudo add-apt-repository ppa:vladtemian/gitfs
sudo apt-get update
sudo apt-get install gitfs
gitfs --version
```

If `add-apt-repository` is missing, install `software-properties-common` first. Standalone Ubuntu packages and checksums are available from [gitfs-builder](https://github.com/vtemian/gitfs-builder/releases).

### Build from source

Use Rust 1.91 or later with Cargo, a C compiler and pkg-config. The native Git and TLS dependencies also need development libraries. Linux requires FUSE 3. On macOS install macFUSE and enable its filesystem support.

Ubuntu or Debian

```sh
sudo apt-get install build-essential pkg-config libssl-dev fuse3 git
cargo install --locked --path .
```

macOS with Homebrew and the Xcode command line tools

```sh
brew install pkg-config openssl@3
brew install --cask macfuse
cargo install --locked --path .
```

For a local build run `cargo build --release --locked`. The executable is `target/release/gitfs`. The CLI accepts the original two positional arguments and comma-separated `-o` options.

## Linux mount

Use GitFS 2.0.2 or later with FUSE 3. Linux `mount` calls `mount.fuse`, which looks for `gitfs` on the system path. The Ubuntu package installs it in `/usr/bin`. For a source build, run `sudo install -m 0755 target/release/gitfs /usr/local/bin/gitfs` only if you are managing the executable yourself.

The public WordPress example uses `ro` to prevent writes and `allow_other` so users other than root can read the mounted files. Use this combination only for content you intend to share with local users.

```sh
mkdir wp
sudo mount -t fuse.gitfs -o ro,allow_other,branch=gitfs-demo-search \
  https://github.com/vtemian/WordPress.git wp
ls wp/current
ls wp/history | head
sudo umount wp
```

For a writable mount with a local bare remote, run `sudo mount -t fuse.gitfs -o branch=main /srv/project.git /mnt/project` as the administrator. The mount point must exist and be empty. With `sudo`, GitFS uses root’s credentials. For personal SSH keys or private data, use the direct command as your own user.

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

## WordPress on GitHub

The [recorded session](../recordings/wordpress.cast) installs the published Ubuntu package, mounts [the WordPress fork](https://github.com/vtemian/WordPress/tree/gitfs-demo-search) and adds a search block to Twenty Twenty-Five. The full SSH mount command appears at 1m34s. It requires a GitHub SSH identity with access to the fork.

```sh
mkdir wp
gitfs git@github.com:vtemian/WordPress.git wp \
  -o branch=gitfs-demo-search,repo_path=checkout,fetch_timeout=5 \
  -o merge_timeout=1,committer_name=GitFS,committer_email=gitfs@example.org
```

GitFS committed [search.html](https://github.com/vtemian/WordPress/commit/6396d8e8abcd94175c84b91a26bb17fd553696ff) and [header.html](https://github.com/vtemian/WordPress/commit/2aed8fe8c7ff2f4fe3c427467ed071948bf2d428) separately. At 4m02s a second full checkout fetches the GitHub branch and verifies the commits with `git log` and `git show`. The recording uses UTC. The wildcard below finds the same commit when your local time differs. At 4m14s the session explores the dates back to April 2003, lists the WordPress root and reads the header from before both edits.

```sh
cd wp
tree -n -d -L 1 history | sed -n '1,6p;$p'
tree -n -L 1 history/2026-12-15
cd history/*/*-aa85e6640d
tree -n -L 1
cd wp-content/themes/twentytwentyfive/parts
tree -n
cat header.html
```

The second checkout then changes the search button to “Find posts”. The script checks that the mounted file matches the new version before unmounting. The [debug recording](../recordings/wordpress-debug.cast) continues on the same branch with competing edits to the search block, concurrent writes, a two-parent merge, a rename, a deletion and recovery after an SSH failure.

Play either recording with `asciinema play`. To repeat the [walkthrough](../script/demo.sh) on Ubuntu 24.04 amd64, use a WordPress fork with an unmodified Twenty Twenty-Five theme, Git, FUSE 3, curl, tree and an SSH agent with write access to your fork. The install step checks the package hash and runs `apt-get install -y --reinstall ./gitfs.deb`. Skip it if GitFS 2.0.1 is installed.

```sh
sudo script/demo.sh --install
export GITFS_DEMO_WORK="$HOME/wp-demo-$(date +%s)"
script/demo.sh --wordpress YOUR_GITHUB_LOGIN
script/wordpress-debug.sh "$HOME/.ssh/id_ed25519"
```

The script leaves a new timestamped branch on your fork. Setting `GITFS_DEMO_WORK` to a new absolute directory retains both clones for the [debug run](../script/wordpress-debug.sh). That script temporarily removes the supplied key from its own private agent to interrupt synchronization, then restores it and checks the pushed file.

## Permissions and limits

The default branch is `main`. Specify `-o branch=other` for another existing branch. The mount point must be an empty directory. Use `allow_root=false` for an owner-only mount. Sharing through `allow_other` or `allow_root` may require `user_allow_other` in the host's FUSE configuration.

GitFS hides `.git` and empty-directory placeholders from working listings. It rejects writes to ignored paths and submodules. Git stores file contents, executable bits and symlink targets. Hard-link relationships, owners, timestamps and extended attributes do not round-trip through Git. Special device nodes and extended attributes are unsupported.

## Shutdown and recovery

After writers close, GitFS waits for the quiet period (five seconds by default), commits the batch, fetches and integrates upstream changes, then pushes. **Local content wins on conflicting files**, including local deletions. The merge commit keeps both parents.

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
