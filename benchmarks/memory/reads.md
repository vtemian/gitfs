# Why scanning small files costs more through GitFS

These results describe the first read optimizations through `c07aad2`. The [checkout invalidation rerun](invalidation.md) covers the subsequent Linux cache changes.

On Bastion, the installed 2.2.0 package took **41.8×** as long as a plain checkout to scan 1,000 notes. The Linux read changes reduced median scan time by **22.9%** against the preceding development build with identical defaults. The remaining gap was **31.8×**. Most of the time goes into opening and checking individual files through FUSE. The reader performs no Git operations to search the text.

## Same-machine comparison

Median and nearest-rank p95 in milliseconds, lower is better. The scan reads 1,000 separate 1 KiB Markdown files. The TSV contains the same records padded to the same total length. Every search verifies 1,024,000 bytes and all ten matching IDs.

| Reader | Scan median | Scan p95 | Notes/s at median | Two named files median | One TSV median |
|---|---:|---:|---:|---:|---:|
| Plain checkout | 7.72 | 8.57 | 129,550 | 1.59 | 2.35 |
| Ubuntu 2.2.0 | 322.89 | 378.97 | 3,097 | 2.08 | 3.38 |
| Before, default | 318.23 | 365.48 | 3,142 | 2.15 | 3.30 |
| Patched, default | 245.39 | 273.19 | 4,075 | 2.03 | 3.48 |
| Before, 10 ms metadata cache | 116.44 | 138.28 | 8,588 | 1.95 | 3.14 |
| Patched, 10 ms metadata cache | 91.42 | 105.15 | 10,938 | 1.78 | 3.17 |

The patch won all 24 paired scans at both cache settings. With a 10 ms cache the code change alone saved 21.5%. The single TSV read was slightly slower at defaults, up 0.19 ms in the median. The experiment includes process startup and has considerable timing variation on this shared host.

**Cache settings on that build.** The default `metadata_timeout=0` preserved immediate visibility of remote checkouts. Setting `-o metadata_timeout=0.01` allowed briefly stale permissions, sizes and directory entries and enabled the 91 ms result. The gap there was still 11.8×. For frequent full-text scans, a generated index is much faster than reopening every note.

## What changed

Separate [FUSE debug and strace counts](results/reads/trace.csv) include a preference read alongside the 1,000 notes. Tracing was off during timings. The FUSE counts cover mount readiness through the first scan. The backing system calls cover the scan itself.

| Operation | Before | Patched | Reason |
|---|---:|---:|---|
| FUSE LOOKUP + GETATTR | 8,029 | 8,029 | Default zero metadata lifetime requires repeated kernel checks on the directory and file paths. |
| FUSE FLUSH | 1,001 | 0 | Read-only handles skip a no-op flush. All 1,001 releases still ran. Writable handles keep their flush. |
| Backing getdents64 | 86 | 2 | Linux libfuse paginates one sorted directory listing across 43 READDIRPLUS requests. |
| Backing openat | 6,044 | 4,002 | Ordinary read handles use descriptor metadata where the kernel supplies a handle. |
| Backing pread64 | 7,001 | 5,001 | Each 1 KiB note is a possible LFS pointer. Repeated handle checks previously reopened and reread it. |

Linux now retains the directory listing for pagination on the open directory handle. This can use more memory for large open directories. The macOS build tested here used explicit offsets because zero-offset mode split an entry in the small-buffer protocol test. LFS objects and historical snapshots keep their virtual attributes. No file content cache was added.

The largest remaining cost is the number of kernel round trips. The 10 ms cache reduced the patched trace to 1,029 LOOKUP + GETATTR requests. Even then every file still required OPEN, READ and RELEASE.

## Original memory suite rerun

The original two-reader suite also ran with the patched binary and default settings. Its ten measured rounds have a different mix of host load and competing readers than the six-reader comparison above. The p95 here is the maximum.

| Median / p95 in ms | Patched | Git script |
|---|---:|---:|
| [Automatic handoff](results/reads/handoff.csv) | 1,551.99 / 1,881.16 | 1,017.21 / 1,630.80 |
| [Explicit handoff](results/reads/flush.csv) | 13.60 / 15.75 | 45.25 / 48.34 |
| [Separate notes](results/reads/search.csv) | 225.79 / 279.85 | 7.77 / 8.81 |
| [One TSV](results/reads/search.csv) | 3.39 / 4.10 | 2.27 / 2.71 |

All 30 [failure probes](results/reads/probes.csv) matched the original outcomes and commit counts. I verified the tips, saved notes, preferences and Git object integrity in all 74 handoff and probe repositories, including warmups. The [idle CPU sample](results/reads/idle.csv) totaled 20 ms for GitFS and 270 ms for the script in 15 seconds per pair, with 10 ms accounting resolution.

## Reproduce

December 16, 2026 on the [same Bastion host and fixture](README.md#reproduction-and-limits). The before and patched executables used Cargo release builds with rustc 1.91.1, the same lockfile and the same host libraries. The agent and runner used rustc 1.75.0. The installed package stayed at `2.2.0-1~ppa81~ubuntu24.04`. The two builds differ in their read paths and tests. The benchmark uses local bare Git remotes, warm OS caches and a fresh unprivileged process per query.

The [comparison CSV](results/reads/compare.csv) has one excluded warmup and 24 measured rounds per reader. The runner rotates all six readers, reverses direction every six rounds and alternates the order of TSV and individual-file searches. The p95 is the 23rd sorted value. Host load varied between runs. Use paired measurements from this CSV to estimate the effect of the patch.

From the repository root on a disposable Linux host with `/usr/bin/gitfs` installed and the [runner prerequisites](README.md#reproduction-and-limits), build both revisions outside the checkout.

```sh
set -eu
work=$(mktemp -d)
for rev in b50af3e c07aad2; do
    mkdir "$work/$rev"
    git archive "$rev" Cargo.toml Cargo.lock src | tar -xf - -C "$work/$rev"
    cargo build --locked --release --manifest-path "$work/$rev/Cargo.toml" --target-dir "$work/$rev/target"
done
sudo benchmarks/memory/run compare "$work/b50af3e/target/release/gitfs" "$work/c07aad2/target/release/gitfs" > "$work/compare.csv"
for mode in search handoff flush probes idle; do
    sudo env PATH="$work/c07aad2/target/release:$PATH" benchmarks/memory/run "$mode" > "$work/$mode.csv"
done
```
