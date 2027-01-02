# Changelog

All notable changes to GitFS will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## Unreleased

- List every mount option in `gitfs --help` with its value form and, where they apply, its default, unit and platform. `gitfs -h` stays brief. A value option without a value, such as a bare `depth`, now names the expected form.

## 3.1.0 - 2027-01-02

- Restore deleted files from `history/` with `cp` on macOS. GitFS now writes the full contents and accepts the final read-only mode, including under `umask 077`. Use `chmod u+w` to edit the restored copy.
- Set [`branches`](docs/filesystem.md#several-branches-side-by-side) to mount several branches as sibling directories that share one Git object store. Each branch commits, fetches and pushes on its own. The single-branch layout stays the default.
- Preserve independent edits when another passage in the same text file conflicts. [Check both parents](docs/synchronization.md#two-writers) using the merge ID reported by `gitfs sync --wait` and `gitfs status`.
- On macOS 27 and later with FSKit cache notifications, retire old file identities before checkout. GitFS reschedules the update if the file is looked up again during invalidation. It still rejects stale handles before opening or truncating a replacement file.
- Show [startup progress](docs/arguments.md#startup-progress) on stderr when you mount from a terminal. GitFS reports fetching, checkout, history indexing and the moment the mount accepts requests. Scripted mounts stay quiet. Set `progress=true` or `progress=false` to override.
- Set [`fallback_url`](docs/synchronization.md#use-a-fallback-url) to retry sync over another transport when a connection fails. GitFS checks the remote tip before retrying an interrupted push.

## 3.0.0 - 2026-12-21

- **Breaking change on macOS.** GitFS now uses the [GitFS.app FSKit extension](docs/usage.md#macos) on macOS 26 or later. It no longer uses macFUSE. Enable the extension before mounting and remove positive `metadata_timeout` values and `allow_other` from macOS mount options.
- Enable [indexed search](docs/arguments.md#agent-search) on macOS and on writable Linux mounts. The shared Rust index updates incrementally after local edits and Git checkouts. Both platforms support `gitfs search --stdin`.
- Use `ioctl` by default for indexed search on writable Linux mounts. Set `search_transport=xattr` for older clients or direct attribute reads. Read-only Linux mounts continue to use `xattr`.
- Fix intermittent Linux shutdown aborts when libfuse cancels a blocked read during unmount.

## 2.5.0 - 2026-12-18

- Cache file attributes for one second by default on supported writable Linux mounts. Cache existing names when the kernel supports entry expiry. Use `metadata_timeout=0` to opt out. The macOS default stays at zero.
- Refresh cached history dates after local commits before `gitfs sync --wait` returns.
- Keep hard-link counts, sizes and permissions current across aliases. Disable writable metadata caching if libfuse lacks the required notification or custom I/O support.
- Add [WordPress benchmarks](benchmarks/writable/index.md) comparing the new default with GitFS 2.4.0 and Python 1.0.0.

## 2.4.0 - 2026-12-18

- Speed up repeated Linux index searches and large JSON replies. Keep up to four recent answers in memory and discard them on relevant checkout changes.
- Add the optional Linux `singlethread` mount flag for a dedicated reader. The default worker pool remains available for concurrent filesystem operations.
- Keep an indexed directory open with `gitfs search --stdin DIRECTORY` on Linux. Each input line returns a fresh JSON result.
- Add optional `search_index=DIR` and `gitfs search DIRECTORY QUERY` on read-only Linux mounts. Agents can query a bind-mounted directory without a Git client or control socket.
- Avoid reopening ordinary small files after checking for Git LFS pointers on Linux read-only mounts with zero-message opens. Recheck file identity before reusing data and clear results on checkout.
- Reuse sorted directory names across repeated scans on read-only Linux mounts with zero-message opens. Checkout evicts affected listings while open enumerations keep their original names.
- Keep names and attributes for up to 30 seconds by default on Linux read-only mounts with zero-message opens. Checkout also refreshes `history/` date metadata for commits that leave the working tree unchanged.
- Release the checkout lock on clean unmount even when a child process has inherited a duplicate descriptor.
- Return file attributes with directory listings on supported read-only Linux mounts. A scan can refresh expired metadata without a separate lookup for every file.
- Skip per-file FUSE open and close requests on read-only Linux mounts with zero-message open support. Git LFS downloads and backing file errors can now occur on the first read.
- Reuse kernel file pages across opens on supported read-only Linux mounts. A checkout invalidates changed files, including Git LFS objects. Reopen a changed file if an existing reader receives `ESTALE`.
- Cache existing directory entries on supported Linux mounts and expire changed names during checkout. Keep checking names on every lookup when the kernel or libfuse lacks entry expiry support.

## 2.3.0 - 2026-12-17

- Invalidate Linux kernel caches for changed checkout paths and their parents before sync completes. Cache attributes for one second by default on Linux read-only mounts and revalidate names on every lookup.
- Support [shallow clones and reusable checkouts](docs/mounts.md#shallow-clones-and-persistent-checkouts) with `depth`, `cache` and `cache_dir`. Keep full history and temporary storage by default.
- Display the checkout path, history mode and outstanding sync error in `gitfs status`. Report the failed operation, a safe troubleshooting hint and the retry delay in `gitfs sync --wait`.

## 2.2.0 - 2026-12-16

- Fetch incoming commits while files are open for writing. The checkout waits for writers to close. Local commits can proceed during a slow fetch.
- Add [`gitfs status` and `gitfs sync`](docs/mounts.md#checking-and-requesting-sync). Inspect pending paths, writers, incoming commits and retries. Use `gitfs sync --wait` to confirm synchronization.
- Release checkout reservations promptly after a failed clone, even if a child process inherited the directory descriptor.
- Include a [Linux FUSE benchmark](BENCHMARKS.md#background-fetching-during-writes) that measures detection and checkout visibility separately.

## 2.1.0 - 2026-12-16

- Add [Git LFS support](docs/mounts.md#git-lfs) in `current/` and `history/`. Fetch missing objects on demand and verify their size and SHA-256 before serving them.
- Store files tracked by `filter=lfs` as pointers and upload the objects before pushing Git commits. Retry failed transfers.
- Configure automatic transfers and a size threshold with [mount options](docs/arguments.md#git-lfs). The default 10 MiB write limit still applies. Raise `max_size` to write larger files.

## 2.0.2 - 2026-12-15

- Support Linux `mount -t fuse.gitfs` with the flags supplied by `mount.fuse`. Honor read-only mounts and retain the FUSE defaults for device files and setuid bits.
- Add optional kernel metadata caching with `metadata_timeout` up to one second. The default remains zero.
- Document the WordPress mount and publish the 2.0.1 FUSE benchmarks, recordings and reproduction scripts.

## 2.0.1 - 2026-12-15

- Honor append mode and file limits across concurrent handles. Keep unrelated checkout changes out of commits, including when a tracked hard link changes.
- Lock explicit checkouts before cloning. Protect case variants of reserved files and report the retained path on initialization failures.
- Send only fixed error categories to Sentry, allow a bounded shutdown flush and recover from failed log rotation.

## 2.0.0 - 2026-12-15

- **BREAKING** The native Rust executable replaces the Python package. Python imports and virtual environment entry points are no longer available.
- **BREAKING** Linux release binaries require FUSE 3 and OpenSSL 3. The macOS archives for this release bundled OpenSSL and required a separate FUSE runtime.
- Preserved the gitfs CLI, writable current tree, read-only snapshots and local conflict preference.
- Explicit checkouts persist and can be reopened after a clean shutdown. Failed final syncs retain local work.
- Invalid options are rejected. Directory removal requires an empty directory apart from its placeholder.
- Added a separate mounted round trip for FUSE-enabled hosts.

## [1.0.0] - 2025-08-11

### 🎉 Major Release

This is a major release of GitFS, marking a significant modernization of the codebase with updated dependencies, improved maintainability, and full Python 3 compatibility.

### Added
- Full **FUSE 3** support - migrated from FUSE 2 to FUSE 3 for compatibility with modern Linux distributions
- **uv** package manager integration for faster, more reliable dependency management
- Modern Python packaging with `pyproject.toml` configuration
- Comprehensive test coverage (>90%) with GitHub Actions CI/CD
- Claude AI agent configuration for automated development assistance
- Improved error handling and logging throughout the codebase

### Changed
- **BREAKING**: Now requires Python 3.11+ (dropped Python 2 support)
- **BREAKING**: Requires FUSE 3 instead of FUSE 2
- Migrated from `fusepy` to `mfusepy` for better FUSE 3 compatibility
- Updated to `pygit2` v1.18.0 with libgit2 v1.8.1
- Modernized build system using `pex` for executable generation
- Replaced legacy `setup.py` with modern `pyproject.toml`
- Improved test infrastructure with Vagrant for consistent testing environment
- Updated all GitHub workflows to use modern actions and Python 3.11

### Fixed
- Resolved all FUSE 3 compatibility issues
- Fixed deprecated FUSE mount options (removed `nonempty`)
- Corrected test failures related to FUSE version differences
- Various bug fixes and performance improvements

### Technical Improvements
- Clean, maintainable codebase with consistent formatting (ruff)
- Type hints and modern Python idioms throughout
- Simplified dependency management with uv
- Automated testing on Ubuntu 24.04 with FUSE 3
- Improved development workflow with Makefile targets

### Dependencies
- Python 3.11+
- mfusepy 3.0.0 (FUSE 3 compatible)
- pygit2 1.18.0
- libgit2 1.8.1
- FUSE 3.14+
- sentry-sdk 2.30.0

## [0.5.2] - Previous Release

### Changed
- Updated dependencies and minor bug fixes

## [0.4.5.1] - Historical

### Fixed
- Fix typo for max_open_files argument on mount

## [0.4.5] - Historical

### Added
- Add max_open_files mount option which allow to specify a files open hard and soft limit

## [0.4.4] - Historical

### Added
- Show a helpful message when trying to clone an empty repository #239
- Add sentry tags #244

### Changed
- Upgrade pygit2 to 0.24.1

### Fixed
- Log exception only on failed push #240

## [0.4.3] - Historical

### Changed
- Improve commit message thanks to @tusharmakkar08

## [0.4.2] - Historical

### Fixed
- Fix pending writers bug #223
- Cleanup code and error messages (thanks to @promulo and @ChristianAlexander)

## [0.4.1] - Historical

### Added
- Add credentials to push and fetch operations #226 (hotfix)

## [0.4.0] - Historical

### Added
- Retry mechanism for push #201
- Port to Python 3 thanks to @justuswilhelm #199
- Improve test running speed thanks to @rciorba
- Improve development using vagrant

### Fixed
- Delete directories on force checkout #221

### Changed
- Improve logging #222

[Previous versions omitted for brevity - see CHANGELOG.txt for complete history]
