---
title: Install and use GitFS
linktitle: Install GitFS
menu:
  global:
    weight: 2
---

## Installation

Download the [GitFS 2.5.0 archive](https://github.com/vtemian/gitfs/releases/tag/v2.5.0) for your CPU and OS and verify it against `SHA256SUMS`. Linux builds require FUSE 3 and OpenSSL 3. macOS builds require macFUSE and are not notarized. Extract the archive and install `gitfs` on your PATH.

On x86-64 Ubuntu 22.04, 24.04 or 26.04, install from the [GitFS PPA](https://launchpad.net/~vladtemian/+archive/ubuntu/gitfs).

```sh
sudo add-apt-repository ppa:vladtemian/gitfs
sudo apt-get update
sudo apt-get install gitfs
gitfs --version
```

If `add-apt-repository` is missing, install `software-properties-common` first. For ARM64 or a manual x86-64 install, download the [GitFS 2.5.0 Ubuntu packages and checksums](https://github.com/vtemian/gitfs-builder/releases/tag/v2.5.0-ppa84).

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

### Agent memory

After [installing GitFS](#installation), start the [local example](#local-example) above. Keep its mount running. In the second shell, use the same `work` directory to try a handoff without an AI model.

The first agent writes two Markdown files. The host waits for GitFS to push the changes before starting the next session.

```sh
printf '%s\n' 'Use bullet points. Include the failing test.' > "$work/mount/current/prefs.md"
printf '%s\n' 'Reproduce checkout with an expired card.' > "$work/mount/current/next.md"
gitfs sync --wait "$work/mount"
```

Once [sync succeeds](#checking-and-requesting-sync), verify the handoff in a fresh checkout. The second agent needs only the files to recover the preference and the next step.

```sh
git clone --quiet "$work/remote.git" "$work/session-b"
cat "$work/session-b/prefs.md" "$work/session-b/next.md"
# Use bullet points. Include the failing test.
# Reproduce checkout with an expired card.
```

Give your coding agent access to the mounted `current/` directory. Try this startup prompt from that directory.

> Read prefs.md and next.md at the start of each session. Before exiting, update next.md with what you tried and the next concrete step.

GitFS versions the files the agent writes. You can browse older notes in `history/` or [replay two scripted sessions](#replay-the-linux-kernel-demo) with separate checkouts.

## Shallow clones and persistent checkouts

These options require GitFS 2.3.0 or later. The Ubuntu 2.2.0 package supports `repo_path` for full checkouts. Install the new binary on the mount helper’s system path before using the new options.

For a quick look at the WordPress fork, start with the latest commit and reuse the checkout on the next mount.

```sh
mkdir -p wp
sudo mount -t fuse.gitfs -o ro,allow_other,branch=gitfs-220,depth=1,cache=true \
  https://github.com/vtemian/WordPress.git wp
sudo gitfs status wp
ls wp/current
ls wp/history
sudo umount wp
```

- **Depth** controls how far back Git fetches initially. `depth=1` still checks out every tracked file at the tip. Use `depth=50` for recent history or omit it for the complete history available on the remote. A merge can bring in more than one commit at a given depth. Later commits extend the history. GitFS keeps the original boundary so incoming changes and local edits retain their common ancestor. A shallow local source can supply only its available history. Shallow transfers require Git on the mounting user’s PATH.
- **Storage** is temporary by default. `cache=true` creates a private directory under `$XDG_CACHE_HOME/gitfs` or `$HOME/.cache/gitfs` for the mounting user. With sudo this is normally root. Use `cache_dir=/private/path` instead to select a dedicated private directory. GitFS keys the checkout by remote, branch and requested depth. Changing depth selects a different checkout. For an explicit `repo_path`, always use the original depth.
- **Reuse** requires an unlocked, clean GitFS checkout with no unpushed commits. GitFS fetches on remount and checks for rewritten upstream history. Remote access is still required. One checkout can serve one active mount. Give parallel jobs different branches or cache directories. Never share a cache between trust domains. Use a credential helper or SSH agent instead of embedding credentials in a remote URL that Git stores on disk.
- **Recovery** starts with the checkout path printed by `gitfs status` or the failed remount. Preserve dirty or unpublished work and follow [shutdown and recovery](#shutdown-and-recovery). There is no automatic eviction. Remove a checkout only after unmounting and confirming that its data, including any local LFS objects, is safe to discard.

## Checking and requesting sync

Available in GitFS 2.2.0 and later. Use the same user that mounted the branch. For the WordPress mount created with `sudo mount`, run `sudo gitfs status wp`. Inside a mount you can omit the path.

```sh
gitfs status "$work/mount"
gitfs sync --wait "$work/mount"
```

`status` shows pending paths, open writers, local and last fetched commit IDs, commits ahead and behind, network activity, retry timing and the last push by this mount. GitFS keeps fetching while you write. New versions become visible once all writers close and the batch settles.

`sync` requests an immediate attempt and returns once queued. `sync --wait` skips the quiet period and waits for a fresh fetch, integration and any required push. Both require closed writers. The waiting command exits with an error on failure or after 120 seconds. A client timeout leaves the worker running. Normal retries continue after a network failure. The [LFS upload setting](#git-lfs) still applies.

Since GitFS 2.3.0, `status` also shows the checkout path, whether storage persists, the history mode and the last sync failure. `sync --wait` reports the failed operation, a troubleshooting hint and the scheduled retry delay. A successful sync clears the error. For example, an LFS upload rejection can leave a local commit ahead of the remote. Check LFS access before retrying. GitFS uses fixed diagnostic text to keep credentials and signed URLs out of error reports.

Use `./sync` or `./status` as the remote argument when mounting a local repository named after one of the commands.

## Replay the Linux kernel demo

The [video](../recordings/GitFS-Linux.mp4?raw=true) and [terminal recording](../recordings/linux-240.cast) follow two scripted shell sessions on Bastion. Both use ordinary file commands and `tree`. Neither shell has Git, GitFS tools, credentials or network access.

1. The [first session](../script/linux/first.sh) looks for Rust in Linux 6.0, reads the 6.1 sample and compares lists of `.rs` files under `drivers/` in 6.1 and 6.12. It leaves the lists and a question in `/notes`.
2. After a fresh checkout, the [second session](../script/linux/second.sh) adds 6.18 and finds two more directories containing Rust files, `android` and `cpufreq`. It writes a report, deletes the task and reads it again from `/history/handoff`.

The report counts **files**. A driver can span several files. The totals under `drivers/` were 0 in 6.1, 4 in 6.12 and 63 in 6.18.

To replay from the GitFS repository root on Ubuntu 24.04 with GitFS 2.4.0, Git, FUSE 3, tree, diffutils and util-linux, run

```sh
sudo bash script/linux/demo.sh </dev/null
```

The [host script](../script/linux/demo.sh) needs mount and network namespace privileges and space for five kernel checkouts. It fetches four pinned tags from [torvalds/linux](https://github.com/torvalds/linux), mounts each release read-only and lets GitFS push notes to a disposable local branch based on 6.18. It checks the lists against the Git trees and verifies the handoff, report and deletion before cleaning up.

## WordPress for a coding agent

How did the theme directories in [this WordPress fork](https://github.com/vtemian/WordPress/tree/gitfs-demo-search) change over 16 years? The [Bastion recording](../recordings/wordpress-240.cast) follows two shell sessions. Neither shell has Git, GitFS commands, credentials or external network access.

1. The [first session](../script/agent-queries.sh) browses 2010 and 2015 snapshots with `tree`, saves two lists under `/notes/themes` and compares them with `diff`. It writes a task to `/notes/todo` and exits.
2. After an unmount and a fresh checkout, the [second session](../script/history-queries.sh) reads the task, adds the 2026 list and writes a report. It renames the draft with `mv` and deletes `todo` with `rm`. A recursive diff shows what changed, and `cat` reads the deleted task from the previous snapshot.

The [host](../script/wordpress-240.sh) mounts the GitHub branch read-only at `/wp` with `depth=1` and a persistent cache. A separate full copy of the fork supplies read-only snapshots at `/history` and a writable directory at `/notes`. GitFS pushes notes to a disposable local remote. The public fork stays unchanged.

Codex ran both shells over SSH on the same day. To replay their commands without a model, use Ubuntu 24.04 with GitFS 2.4.0, Git, FUSE 3, tree, diffutils and util-linux. From the repository root, run

```sh
sudo bash script/wordpress-240.sh </dev/null
```

The host needs mount and network namespace privileges. It verifies the lists against the original commits and checks the report and deletion on the local remote before removing the temporary repositories.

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

## Git LFS

GitFS 2.1.0 and later use Git and `git-lfs` for LFS transfers. The Ubuntu package installs both. For other installations, make sure `git lfs version` works as the user running the mount. Test authentication with an ordinary clone first. Configure an SSH agent, `ssh_key` or a Git credential helper. The LFS client does not receive GitFS’s `password` option.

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

GitFS recognizes three-line SHA-256 v1 pointers, including the legacy Hawser URL. It reports the payload size in both views and normally fetches missing data on first open. On Linux read-only mounts using [zero-message opens](arguments.md#kernel-cache-behavior), the first read triggers the download. GitFS verifies the size and SHA-256 before serving cached data. A missing or corrupt object fails the read. Set `lfs_enabled=false` to work directly with the stored Git blobs. Empty files and Git control files stay in ordinary Git.

The worker writes objects to the checkout’s `.git/lfs/objects` directory and publishes them before pushing the Git branch. If transfer fails, it retries. If the mount stops before recovery, keep the checkout and its LFS directory together. After restoring access, run `git lfs push origin HEAD` in the checkout before pushing pending Git commits.

**Manual uploads.** With `lfs_auto_push=false`, Git commits still travel to the remote. Other clients can encounter missing data until you upload the objects. This mode requires a persistent `repo_path` or a persistent cache enabled with `cache=true`. After unmounting, run `git lfs push --all origin main` from that checkout, substituting your branch name. Use `lfs_auto_fetch=false` to read only locally cached payloads.

## Permissions and limits

The default branch is `main`. Specify `-o branch=other` for another existing branch. The mount point must be an empty directory. Use `allow_root=false` for an owner-only mount. Sharing through `allow_other` or `allow_root` may require `user_allow_other` in the host's FUSE configuration.

GitFS hides `.git` and empty-directory placeholders from working listings. It rejects writes to ignored paths and submodules. Git stores file contents, executable bits and symlink targets. Hard-link relationships, owners, timestamps and extended attributes do not round-trip through Git. Special device nodes and extended attributes are unsupported.

## Shutdown and recovery

After writers close, GitFS waits for the quiet period (five seconds by default), commits the batch, integrates fetched changes and pushes. **Local content wins on conflicting files**, including local deletions. The merge commit keeps both parents.

Close open files and leave the mount point. Use Ctrl-C in the foreground, `fusermount3 -u MOUNT` on Linux, or `umount MOUNT` on macOS. Shutdown waits for a final synchronization. A file's successful close or fsync does not guarantee a completed push.

If the final push or commit fails, inspect the path in the error or log. Preserve a copy before resolving divergent histories. These commands show pending work, including any edits that did not reach a commit.

```sh
checkout="$work/checkout"
git -C "$checkout" status --short
git -C "$checkout" diff HEAD
git -C "$checkout" log --oneline --branches --not --remotes
```

An explicit `repo_path` stays on disk. A later mount requires the same remote, branch and depth, an unlocked GitFS checkout, a clean worktree, and no outstanding local commits. Recover pending work first or point the next mount at an empty directory. The default temporary checkout may be cleared by the OS.

See [mount options](arguments.md) for authentication and timing.
