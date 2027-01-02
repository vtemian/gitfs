# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Git Workflow Requirements

**Always follow these practices BEFORE each commit:**
1. Create a new branch for each feature/fix: `git checkout -b feature/description`
2. Use conventional commits: `type(scope): description`
3. **Run `make format`** to ensure code formatting compliance
4. **Run `make test`** to verify all integration tests pass
5. **Write comprehensive integration tests** for all new features
6. Never commit directly to main branch

### Pre-Commit Checklist
Before every commit, ensure you have run:
```bash
make format  # Fix all formatting and linting issues
make test    # Verify all tests pass
```
**Do not commit if either command fails or shows errors.**

### Post-Commit Workflow
After a successful commit, push to the current branch:
```bash
git push -u origin HEAD  # Push current branch to remote
```

### Commit Types
- `feat`: New feature
- `fix`: Bug fix
- `docs`: Documentation
- `refactor`: Code refactoring
- `test`: Tests
- `chore`: Maintenance


## Project Overview

GitFS is a Rust filesystem for a writable Git branch and historical snapshots. See [the architecture notes](docs/how-it-works.md) and [contributor workflow](CONTRIBUTING.md).

## Development commands

- `make format` runs rustfmt.
- `make verify-lint` checks formatting and runs Clippy with warnings denied.
- `make test` runs Rust tests against temporary repositories without kernel privileges.
- `make test-mount` mounts a disposable repository using FUSE 3 on Linux or the signed, enabled GitFS extension on macOS.
- `make test-protocol` exercises the Swift FSKit volume and Rust sync engine on macOS without a system mount.
- `make all` builds `target/release/gitfs`.
- `make docs` builds private module documentation with rustdoc.

## Code map

- `src/config.rs` and `src/logging.rs` handle CLI options and diagnostics.
- `src/options.rs` lists every mount option for `gitfs --help`. Keep it in step with the parser and `docs/arguments.md`.
- `src/fuse.rs` owns the Linux FUSE 3 callbacks.
- `src/fskit.rs` manages macOS mounts and the connection to the Swift extension in `macos/Extension/`.
- `src/fs.rs` handles path routing, metadata, handles, and working tree mutations.
- `src/branches.rs` routes the optional `branches` layout to one sync worker per branch. The first branch uses the checkout and each later one a linked worktree.
- `src/history.rs` indexes reachable commits and reads immutable Git trees.
- `src/repository.rs` handles transport, checkout, staging, commits, and conflict resolution.
- `src/worker.rs` schedules sync and coordinates shutdown.
- `src/tests.rs` exercises filesystem and Git behavior. `tests/mount.rs` tests the CLI and the actual mount.

Use an isolated local bare repository for integration work. Avoid logging credentials. Keep network operations outside the filesystem mutex and retain the checkout when a final push fails.
