# GitFS

[![CI](https://github.com/vtemian/gitfs/workflows/CI/badge.svg)](https://github.com/vtemian/gitfs/actions)

GitFS mounts a Git branch as a filesystem. Edit files under `current/` to create commits and push them to the remote. Browse read-only snapshots under `history/` without switching branches.

The application and tests are written in Rust. Git operations use the `git2` bindings to libgit2. Mounting uses the system FUSE runtime. The original implementation was developed by [Presslabs](https://www.presslabs.com/).

## Build and install

Download the archive for your CPU and OS from [GitHub Releases](https://github.com/vtemian/gitfs/releases) and verify it against `SHA256SUMS`. Linux builds require FUSE 3 and OpenSSL 3. macOS builds require macFUSE and are not notarized. Extract the archive and install `gitfs` on your PATH.

Ubuntu packages are maintained in [gitfs-builder](https://github.com/vtemian/gitfs-builder). Check `apt-cache policy gitfs` for a 2.x candidate when upgrading from the Python implementation.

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

## Try it

Use a repository that has at least one commit on the selected branch. A local bare repository also works. Edits are automatically pushed, so start with a test remote.

```sh
mkdir -p "$HOME/mnt/project"
gitfs git@example.org:team/project.git "$HOME/mnt/project" \
  -o branch=main,foreground=true,allow_root=false,log=-,log_level=info
```

In another terminal

```sh
cd "$HOME/mnt/project"
ls current
ls history
printf 'first draft\n' > current/notes.txt
```

Close writers and wait for the quiet period, five seconds by default. The worker commits the batch, fetches upstream, integrates incoming changes, and pushes. **Local content wins on conflicting files**, including local deletions. The merge commit keeps both parents.

To unmount, leave the mount directory in every shell and press Ctrl-C in foreground mode. For background mounts use `fusermount3 -u "$HOME/mnt/project"` on Linux or `umount "$HOME/mnt/project"` on macOS.

### WordPress on GitHub

The [terminal recording](recordings/wordpress.cast) shows GitFS 2.0.1 mounting a [WordPress fork](https://github.com/vtemian/WordPress/tree/gitfs-demo-tree), editing files, checking the pushed commits, reading the first draft through history and receiving a peer edit. It includes the full initial clone. The mount command in that session was

```sh
mkdir wp
gitfs git@github.com:vtemian/WordPress.git wp \
  -o branch=gitfs-demo-tree,repo_path=checkout,fetch_timeout=5 \
  -o merge_timeout=1,committer_name=GitFS,committer_email=gitfs@example.org
```

GitFS cloned the full WordPress history. The separate verification peer used a shallow clone. At 2m50s the recording walks the date directories back to April 2003, lists four revisions on the demo date and opens the WordPress tree at the first demo commit.

```sh
cd wp
tree -d -L 1 history | sed -n '1,6p;$p'
tree -L 1 history/2026-12-15
tree -L 1 history/2026-12-15/17-58-57-83d8121625
cat history/2026-12-15/17-58-57-83d8121625/notes.md
```

The [debug recording](recordings/wordpress-debug.cast) continues on that branch. It shows a two-parent conflict merge, concurrent writes, rename, delete, an SSH authentication failure and automatic recovery.

Play either file locally with `asciinema play`. To reproduce the sessions on Linux, use a WordPress fork you can push to, SSH access, GitFS 2.0.1 and the `tree` package. The [walkthrough](script/demo.sh) creates a fresh gitfs-demo branch with a timestamp and leaves it on the fork. Set GITFS_DEMO_WORK to a new absolute directory to retain the checkout for the [debug run](script/wordpress-debug.sh). The debug script starts a private SSH agent with the supplied key and removes the identity from that agent temporarily. The examples below assume the key is already available to your regular agent for the first run.

```sh
export GITFS_DEMO_WORK="$HOME/wp-demo-$(date +%s)"
script/demo.sh --wordpress YOUR_GITHUB_LOGIN
script/wordpress-debug.sh "$HOME/.ssh/id_ed25519"
```

On Ubuntu 24.04 amd64 the optional `--install` prefix verifies and installs the published package via APT as root. The script also supports a disposable local remote without GitHub for automated testing.

## Linux performance

Ten paired trials on the same host used a 1,536-document fixture with 96 commits and a local bare remote. These are medians, including the 300 ms quiet period for pushes.

| Workload | Python 1.0.0 | Rust 2.0.1 |
|---|---:|---:|
| Clone and mount | 277.04 ms | 161.65 ms |
| Sequential reads, 32 MiB warm | 400.07 ms | 47.76 ms |
| Read 12 historical versions | 6.34 ms | 2.78 ms |
| 1,024 metadata lookups | 90.22 ms | 152.85 ms |
| Create, commit and push 64 files | 967.57 ms | 954.23 ms |
| Peak resident memory | 44.04 MiB | 19.25 MiB |

Warm sequential reads were 8.38× faster and historical reads were 2.28× faster. Metadata lookup took 1.69× as long with the Rust release’s zero kernel cache lifetimes. See [all sizes, p95, throughput, controls and limitations](BENCHMARKS.md) and the [Rust harness](benchmarks/fuse.rs).

## Recovery

By default GitFS creates a temporary checkout and removes it after clean shutdown. With `-o repo_path=/path/to/checkout` the checkout persists and can be reused. Reserve it for GitFS. If the final sync fails, the error reports the recovery path. Inspect the worktree and unpushed commits before remounting. For important data, choose a persistent path outside temporary storage.

## Development

```sh
make format
make verify-lint
make test
make test-mount
make all
```

The standard tests exercise local repositories, FUSE callbacks and offline Cargo builds. On macOS, `make test-protocol` sends requests through macFUSE 2.9 in debug mode over an in-memory channel. The separate `make test-mount` suite needs Git, FUSE, and permission to mount. Linux CI runs it against isolated bare repositories.

To run both debug mounts over SSH against a dedicated GitHub repository, use `make test-github GITFS_GITHUB_REPO=owner/sandbox`. For a remote Linux runner, see [GitHub end-to-end tests](CONTRIBUTING.md#github-end-to-end-tests).

Run `make test-vagrant` to test inside Docker on an Ubuntu VirtualBox guest. This includes the live FUSE mount and requires only Vagrant, VirtualBox, Make and tar on the host. See [the test setup](CONTRIBUTING.md#vagrant-and-docker).

See [usage and recovery](docs/usage.md), [options](docs/arguments.md), [internals](docs/how-it-works.md), and [contributing](CONTRIBUTING.md).

## License

[Apache License 2.0](LICENSE)
