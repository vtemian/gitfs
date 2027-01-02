# Contributing to GitFS

Work on a branch. For site or documentation changes, run the [website checks](site/README.md) from the repository root. A pull request limited to the site, documentation or published benchmark data skips the Linux and macOS builds.

For code changes, use current stable Rust, rustfmt, Clippy, Git and the [platform dependencies](docs/usage.md#installation). Keep Cargo.lock in sync with Cargo.toml. Run these checks before opening a pull request.

```sh
make format
make verify-lint
make test
make all
```

The standard tests use disposable local repositories. They require no credentials or mount privileges. Add focused regression cases for changed behavior in the source module or `src/tests.rs`.

A new mount option needs an entry in `src/options.rs`, which feeds `gitfs --help`, and a row in the [mount options reference](docs/arguments.md). The parser rejects unlisted names and the tests compare both lists.

For mount changes run `make test-mount` on a host with FUSE 3 or the enabled FSKit extension. The tests in `tests/mount.rs` start the compiled executable in debug mode, verify both directions of synchronization, and check the final push on unmount. They need Git, Git LFS and either fusermount3 or umount. The LFS tests use a local bare remote, a separate Git LFS peer, historical reads, partial writes and a deliberate upload failure. A blocked mount is an unverified integration test.

On macOS 26 or later with Xcode 26 or later, run `make test-protocol`. It connects a Swift FSKit volume to a Rust checkout, exercises file operations and checks the final push against a local bare repository. A separate test runs `gitfs search` and `gitfs search --stdin` against the real control socket with a simulated mount directory. Use `make test-mount` with the signed GitFS extension enabled to test an actual FSKit mount as well.

Use `make macos-app-unsigned` to check packaging without an Apple account. The output is `target/macos/Build/Products/Release/GitFS.app` for the host architecture. The CLI lives in `Contents/Helpers/gitfs`. The app and extension need [development signing](docs/usage.md#macos) to mount. CI keeps unsigned builds as test artifacts. Public distribution requires a separate signing and notarization step.

The worker and mounted suites share the workflow in `src/workflow.rs`. It builds a Rust application with a local dependency, creates divergent commits, checks both merge parents and reads historical blobs. It also disconnects the remote, tests retry, reproduces a cross-file build failure and restores the missing function from history. All fixture builds run offline with their own target directories.

## GitHub end-to-end tests

Use an initialized, dedicated GitHub repository with a README on its default branch. The tests publish generated files and commit metadata. On a public repository these can remain visible after branch deletion. Only use trusted code and a sandbox whose writers you trust, since the tests build and execute a fixture cloned from GitHub.

To test the working tree from a Mac or Linux workstation, run the following command with the project's public sandbox.

```sh
make test-github-bastion GITFS_GITHUB_REPO=vtemian/gitfs-e2e
```

This requires jq and a local GitHub CLI login with permission to manage deploy keys, plus SSH access to `bastion`. Set `GITFS_TEST_HOST` to select another Linux SSH host. The runner needs Docker, OpenSSH, access to GitHub over SSH, and permission to use `/dev/fuse` with `SYS_ADMIN` and an unconfined AppArmor profile. The script uploads the build context, creates a temporary write-enabled deploy key on the runner and registers its public half with GitHub. On exit it stops the named container, revokes that key and removes the temporary directory and image tag. The GitHub CLI token stays on the workstation.

On a mount-capable host with an existing SSH setup, use the direct target instead. Verify GitHub's host keys in `~/.ssh/known_hosts` first. Use an agent or set `GITFS_GITHUB_KEY` to the absolute path of an unencrypted sandbox key for both Git and GitFS.

```sh
make test-github GITFS_GITHUB_REPO=owner/sandbox
```

Both targets run two kernel mounts in debug mode. Each creates a new `gitfs-e2e/*` branch with independent history. GitFS and the peer push directly to GitHub. A separate local mirror fetches the test branch for assertions.

- The round trip checks both sync directions, immutable snapshots and the final push on unmount.
- The merge test checks both parents, conflicting binary and text edits, a fresh clone and locked Cargo builds. It temporarily disconnects the worker, verifies recovery after retry, reproduces a missing function and restores it from history. Fetch errors and the expected E0425 diagnostic are part of this test.

Cleanup runs after success or a Rust assertion failure. It checks the remote commit before deleting each branch with a lease. An interrupted run, network failure or unexpected branch update can leave a branch behind. Inspect the exact ref printed in the test log before removing it. After a hard interruption also check the sandbox's deploy keys for the run's `gitfs-e2e:` tag.

## Vagrant and Docker

With Vagrant and VirtualBox installed, run the full suite including the live mount from the repository root.

```sh
make test-vagrant
```

Vagrant starts a separate Ubuntu 24.04 guest called `rust` with two CPUs and 4 GiB of RAM. It installs Docker in the guest and checks for `/dev/fuse`. The host needs network access to download the box on first use. The guest needs network access for package installation and image builds. The guest runs Docker and FUSE independently of the host.

The Make target uploads a small build archive with the Rust sources, tests, Cargo metadata and Docker configuration. No host directory or Docker socket is mounted into the container. The test container runs offline with access to the guest FUSE device and the SYS_ADMIN capability. The Ubuntu guest runs this container outside Docker's default AppArmor profile to allow mounts. Only run this with trusted code.

Each run rebuilds from the current sources and executes all tests even when Docker reuses the compiled image. The guest stays available for inspection with `vagrant ssh rust`. Stop it with `vagrant halt rust`.

On a Linux host with Docker and `/dev/fuse`, `make test-docker` runs the same image directly. Use an isolated runner whose policy permits FUSE mounts.

Document changes to mount options and recovery behavior. See [how GitFS works](docs/how-it-works.md) for the module boundaries.
