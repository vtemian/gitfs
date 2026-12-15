# GitFS

[![CI](https://github.com/vtemian/gitfs/workflows/CI/badge.svg)](https://github.com/vtemian/gitfs/actions)

GitFS mounts a Git branch as a filesystem. Edit files under `current/` to create commits and push them to the remote. Browse read-only snapshots under `history/` without switching branches.

The application and tests are written in Rust. Git operations use the `git2` bindings to libgit2. Mounting uses the system FUSE runtime. The original implementation was developed by [Presslabs](https://www.presslabs.com/).

[![Watch GitFS 2.0.1 mount WordPress and push a theme edit to GitHub (90 seconds)](recordings/gitfs-2.0.1.png)](recordings/GitFS-2.0.1.mp4?raw=true)

[Watch the release video](recordings/GitFS-2.0.1.mp4?raw=true) · [Full terminal recording](recordings/wordpress.cast) · [WordPress commits](https://github.com/vtemian/WordPress/commits/gitfs-demo-search/)

The 90-second video opens with the benchmarks. At **0:30**, GitFS mounts WordPress from GitHub. At **0:49**, a second checkout verifies the two commits that added a search block to Twenty Twenty-Five. At **0:57**, the demo walks the `history/` tree and reads the original header.

## WordPress benchmarks

GitFS 2.0.1 read 12 historical versions of `wp-includes/version.php` **32.07× faster** than the Python release. Metadata lookups took **1.81× as long** with the Rust release’s zero entry and attribute cache timeouts.

| Workload | Python 1.0.0 | Rust 2.0.1 | Rust vs. Python |
|---|---:|---:|---:|
| Read 12 historical versions | 333.22 ms | 10.39 ms | **32.07× faster** |
| Read 32 MiB sequentially, warm cache | 336.52 ms | 93.48 ms | 3.60× faster |
| Edit two theme files, commit and push locally | 2,831.62 ms | 480.98 ms | 5.89× faster |
| Clone and mount through first read | 3,635.58 ms | 3,056.15 ms | 1.19× faster |
| Unmount through process exit | 747.46 ms | 421.45 ms | 1.77× faster |
| Peak resident memory | 262.15 MiB | 208.09 MiB | 21% less |
| Look up metadata for 1,024 files | 215.49 ms | 389.87 ms | **1.81× as long** |

These medians come from ten alternating pairs of Linux FUSE mounts on one Ubuntu host. Each run used a fresh local copy of the same WordPress repository with **55,162 commits and 5,359 files**. The push includes a 300 ms quiet period. The demo uses GitHub, while the timed runs use local Git remotes to exclude network latency.

[Benchmark chart (PNG)](benchmarks/WordPress.png) · [Raw trials (CSV)](benchmarks/wordpress.csv) · [Methodology, p95 and throughput](BENCHMARKS.md) · [Rust harness](benchmarks/fuse.rs)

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

## WordPress on GitHub

The [recorded session](recordings/wordpress.cast) installs the published Ubuntu package, mounts [the WordPress fork](https://github.com/vtemian/WordPress/tree/gitfs-demo-search) and adds a search block to Twenty Twenty-Five. The full mount command appears at 1m34s.

```sh
mkdir wp
gitfs git@github.com:vtemian/WordPress.git wp \
  -o branch=gitfs-demo-search,repo_path=checkout,fetch_timeout=5 \
  -o merge_timeout=1,committer_name=GitFS,committer_email=gitfs@example.org
```

GitFS committed [search.html](https://github.com/vtemian/WordPress/commit/6396d8e8abcd94175c84b91a26bb17fd553696ff) and [header.html](https://github.com/vtemian/WordPress/commit/2aed8fe8c7ff2f4fe3c427467ed071948bf2d428) separately. At 4m02s a second full checkout fetches the GitHub branch and verifies the commits with `git log` and `git show`. At 4m14s the session explores the dates back to April 2003, lists the WordPress root and reads the header from before both edits.

```sh
cd wp
tree -n -d -L 1 history | sed -n '1,6p;$p'
tree -n -L 1 history/2026-12-15
cd history/2026-12-15/17-17-51-aa85e6640d
tree -n -L 1
cd wp-content/themes/twentytwentyfive/parts
tree -n
cat header.html
```

The second checkout then changes the search button to “Find posts”. The script checks that the mounted file matches the new version before unmounting. The [debug recording](recordings/wordpress-debug.cast) continues on the same branch with competing edits to the search block, concurrent writes, a two-parent merge, a rename, a deletion and recovery after an SSH failure.

Play either recording with `asciinema play`. To repeat the [walkthrough](script/demo.sh) on Ubuntu 24.04 amd64, use a WordPress fork with an unmodified Twenty Twenty-Five theme, Git, FUSE 3, curl, tree and an SSH agent with write access to your fork. The install step checks the package hash and runs `apt-get install -y --reinstall ./gitfs.deb`. Skip it if GitFS 2.0.1 is installed.

```sh
sudo script/demo.sh --install
export GITFS_DEMO_WORK="$HOME/wp-demo-$(date +%s)"
script/demo.sh --wordpress YOUR_GITHUB_LOGIN
script/wordpress-debug.sh "$HOME/.ssh/id_ed25519"
```

The script leaves a new timestamped branch on your fork. Setting `GITFS_DEMO_WORK` to a new absolute directory retains both clones for the [debug run](script/wordpress-debug.sh). That script temporarily removes the supplied key from its own private agent to interrupt synchronization, then restores it and checks the pushed file.

## Git LFS

Source builds after 2.0.1 support Git LFS in both `current/` and `history/`. Install `git-lfs` for transfers and commit your `.gitattributes` tracking rules. GitFS fetches payloads on demand, verifies their SHA-256 hashes and uploads new objects before pushing commits.

The default write limit is 10 MiB. For files up to 512 MiB and selection by tracking rules alone, add `-o max_size=512,lfs_size_threshold=0`. See [LFS setup and recovery](docs/usage.md#git-lfs) and [all four options](docs/arguments.md#git-lfs).

## Synchronization and recovery

After writers close, GitFS waits for the quiet period (five seconds by default), commits the batch, fetches and integrates upstream changes, then pushes. **Local content wins on conflicting files**, including local deletions. The merge commit keeps both parents. To unmount, leave the mount directory in every shell. Use Ctrl-C in foreground mode, or run `fusermount3 -u wp` on Linux or `umount wp` on macOS for background mounts.

By default GitFS creates a temporary checkout and removes it after clean shutdown. With `-o repo_path=/path/to/checkout` the checkout persists and can be reused. Reserve it for GitFS. If the final sync fails, the error reports the recovery path. Inspect the worktree and unpushed commits before remounting. For important data, choose a persistent path outside temporary storage.

## Development

```sh
make format
make verify-lint
make test
make test-mount
make all
```

The standard tests exercise local repositories, FUSE callbacks and offline Cargo builds. On macOS, `make test-protocol` sends requests through macFUSE 2.9 in debug mode over an in-memory channel. The separate `make test-mount` suite needs Git, Git LFS, FUSE, and permission to mount. Linux CI runs it against isolated bare repositories.

To run both debug mounts over SSH against a dedicated GitHub repository, use `make test-github GITFS_GITHUB_REPO=owner/sandbox`. For a remote Linux runner, see [GitHub end-to-end tests](CONTRIBUTING.md#github-end-to-end-tests).

Run `make test-vagrant` to test inside Docker on an Ubuntu VirtualBox guest. This includes the live FUSE mount and requires only Vagrant, VirtualBox, Make and tar on the host. See [the test setup](CONTRIBUTING.md#vagrant-and-docker).

See [usage and recovery](docs/usage.md), [options](docs/arguments.md), [internals](docs/how-it-works.md), and [contributing](CONTRIBUTING.md).

## License

[Apache License 2.0](LICENSE)
