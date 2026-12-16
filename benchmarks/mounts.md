# Shallow mounts and checkout reuse on Bastion

[Raw CSV](mounts.csv) · [Rust harness](mounts.rs) · [PNG chart](WordPress-mounts.png)

## WordPress from GitHub

With `depth=1`, the median time to the first verified read on a new GitHub mount fell from **84.57 s to 8.06 s** (10.50× faster). Reusing the checkout took **0.55 s**, compared with **1.17 s** for 2.2.0 using its existing `repo_path` feature. These comparisons change the amount of history downloaded and indexed. They do not measure a speedup from automatic cache naming alone.

The fork was [vtemian/WordPress at d8026a8](https://github.com/vtemian/WordPress/commit/d8026a8a7300480ec87d7924526d171bd87125b6), branch `gitfs-220`. Both versions checked out the same tree with 5,363 tracked files. The full mount exposed 55,171 snapshots and the shallow mount exposed one. No benchmark wrote to GitHub.

## Results

All times are in milliseconds. “Ratio” divides the 2.2.0 median by that row’s median, matching source and phase. A ratio below 1 means a longer wait. The history column times the first listing of the history root. Unmount includes process exit. Checkout size is apparent MiB from `du -sb`, including Git data and working files. The table shows medians except for the p95 column.

| Source | Mode | Phase | Mount | Mount p95 | Ratio | History | Unmount | MiB |
|---|---|---|---:|---:|---:|---:|---:|---:|
| GitHub | baseline | fresh | 84,574.95 | 90,741.51 | 1.00× | 42.40 | 126.68 | 842.3 |
| GitHub | baseline | reuse | 1,172.90 | 1,266.98 | 1.00× | 43.28 | 124.06 | 842.3 |
| GitHub | shallow | fresh | 8,057.63 | 8,541.88 | 10.50× | 0.20 | 14.27 | 223.2 |
| GitHub | shallow | reuse | 552.61 | 569.26 | 2.12× | 0.14 | 6.11 | 223.2 |
| local | baseline | fresh | 2,982.98 | 3,095.13 | 1.00× | 43.86 | 143.77 | 843.9 |
| local | baseline | reuse | 794.53 | 1,020.26 | 1.00× | 42.62 | 130.15 | 843.9 |
| local | full | fresh | 2,972.55 | 3,117.24 | 1.00× | 47.28 | 134.11 | 843.9 |
| local | full | reuse | 849.74 | 939.35 | 0.94× | 37.32 | 116.06 | 843.9 |
| local | shallow | fresh | 5,849.35 | 6,417.33 | 0.51× | 0.19 | 13.69 | 223.2 |
| local | shallow | reuse | 77.65 | 100.33 | 10.23× | 0.19 | 4.67 | 223.2 |

**Local tradeoff.** A first shallow mount against the bare copy took 5.85 s, about 1.96× as long as the package’s 2.98 s. On this filesystem the full clone could hard-link its existing 701 MB pack. The source and destination had the same inode and link count two. A shallow clone has to select and repack the objects needed for the requested depth. The apparent sizes above count hard-linked files in each checkout. They do not measure additional disk allocation or network traffic.

With full history on both sides, fresh local mounts were close (2.98 s versus 2.97 s). The development build’s full remount median was about 7% slower (850 ms versus 795 ms). The ranges overlap on this shared host. Reusing the shallow checkout took 78 ms locally. Prefer the default full clone for a one-off mount of a local repository.

## Procedure and limits

- Bastion ran Ubuntu 24.04.2, Linux 6.8.0-60-generic x86_64, FUSE 3.14.0, Git 2.43.0 and rustc 1.94.0 on ext4 with an AMD Ryzen 5 3600 (6 cores, 12 threads) and about 63 GiB RAM. This was a shared host. OS and GitHub caches were left intact. Other activity, including builds and tests during the GitHub series, may affect the times.
- **baseline** used the installed Ubuntu package `2.2.0-1~ppa81~ubuntu24.04` with `repo_path`. **full** used the development build with `cache_dir` and all available history. **shallow** used `cache_dir,depth=1`. The two development modes use the same private checkout selection and reuse checks. The local series includes all three modes. The GitHub series compares the package with the shallow option only.
- Each trial mounted a fresh checkout, unmounted, and mounted the same checkout again. The harness verifies that the lock inode survives reuse. Both runs start new processes, use read-only kernel mounts with foreground mode and set active and idle polling to 600 seconds. Reuse includes a fetch. No offline or zero-network remount is claimed.
- Round zero is a warmup for each configuration, retained in the CSV and excluded from summaries. Five GitHub pairs alternated which build ran first. Six local rounds used each ordering of the three modes once. The p95 is the nearest rank, which is the maximum for both small samples. It is a poor estimate of tail latency.
- Time starts before spawning GitFS and ends after reading `current/wp-settings.php`, polling for readiness every 2 ms. The harness compares those bytes against Git, checks `fuse.gitfs` in mountinfo, verifies the expected tip, history count and shallow marker, enumerates every snapshot and compares the tip snapshot’s file against Git. It checks status for a matching upstream and a clean exit on unmount. Validation and the first history listing are outside mount time.
- The live series used the shallow implementation before the final diagnostics and status changes. The local suite used the build at `4549d0c`. Both use Git for shallow clone and fetch and libgit2 for checkout. Earlier exploratory libgit2 shallow trials were discarded after a separate smart HTTP integration test found a missing shallow boundary on fetch. Only the corrected transport is represented here. After the diagnostics changes, the final build also passed two direct GitHub mounts with `mount -t fuse.gitfs`, `cache=true,depth=1`, byte comparisons, `status`, `sync --wait` and `git fsck` on the reused checkout. Those checks are outside the timing series.

## Reproduce

Use a disposable Linux directory on a FUSE-capable host with Git, Rust, the Ubuntu 2.2.0 package at `/usr/bin/gitfs` and this development checkout. The GitHub series transfers several GiB. If the branch changes, the fixture and results will differ.

```sh
cargo build --release --locked
root=$PWD
work=$(mktemp -d)
rustc --edition 2024 -O benchmarks/mounts.rs -o "$work/mounts"
cd "$work"
git clone --bare --single-branch -b gitfs-220 https://github.com/vtemian/WordPress.git wp.git
test "$(git -C wp.git rev-parse HEAD)" = d8026a8a7300480ec87d7924526d171bd87125b6 || exit 1
./mounts --series /usr/bin/gitfs "$root/target/release/gitfs" wp.git github > github.csv
./mounts --series /usr/bin/gitfs "$root/target/release/gitfs" wp.git local > local.csv
```
