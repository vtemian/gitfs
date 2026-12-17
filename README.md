# GitFS

Mount a Git branch as a directory. Edit files in `current/` and GitFS commits and pushes your changes. Browse earlier versions in `history/` without switching branches.

Mount WordPress read-only on Linux with [GitFS 2.0.2 or later](docs/usage.md#installation) and FUSE 3.

```sh
mkdir wp
sudo mount -t fuse.gitfs -o ro,allow_other,branch=gitfs-demo-search \
  https://github.com/vtemian/WordPress.git wp

ls wp/current
ls wp/history | head
sudo umount wp
```

GitFS clones full history by default. **On the development branch**, add [`depth=1,cache=true`](docs/usage.md#shallow-clones-and-persistent-checkouts) for a faster first mount and checkout reuse. These options require a build newer than 2.2.0.

For a private, writable mount, use a remote you can push to and `-o rw,branch=main`. With `sudo`, GitFS runs as root.

With [GitFS 2.2.0](docs/usage.md#checking-and-requesting-sync), run `sudo gitfs status wp` before unmounting to see incoming commits. On a writable mount, close your files and run `gitfs sync --wait MOUNT` as the mounting user to confirm the push.

[Git LFS](docs/usage.md#git-lfs) is enabled by default since GitFS 2.1.0. Use `max_size=512` for writes up to 512 MiB. The default is 10 MiB.

The Linux development build supports [optional agent search](docs/arguments.md#agent-search). With [the same index on 1,000 notes](benchmarks/memory/paired-index.md), a warm search took 1.28 ms through GitFS and 1.25 ms on a plain checkout with a separate index service.

[Install GitFS](docs/usage.md#installation) · [Mount options](docs/arguments.md) · [SSH walkthrough](docs/usage.md#wordpress-on-github) · [Recovery](docs/usage.md#shutdown-and-recovery)

[![Watch the 90-second GitFS 2.0.1 demo on WordPress](recordings/gitfs-2.0.1.png)](recordings/GitFS-2.0.1.mp4?raw=true)

## WordPress benchmarks

Medians from 10 paired Linux FUSE trials with a local Git remote, 55,162 commits and 5,359 files.

| Workload | Python 1.0.0 | Rust 2.0.1 | Rust vs. Python |
|---|---:|---:|---:|
| Read 12 historical versions | 333.22 ms | 10.39 ms | **32.07× faster** |
| Read 32 MiB sequentially, warm cache | 336.52 ms | 93.48 ms | 3.60× faster |
| Edit two theme files, commit and push | 2,831.62 ms | 480.98 ms | 5.89× faster |
| Look up metadata for 1,024 files | 215.49 ms | 389.87 ms | 1.81× as long |

[Full results and methodology](BENCHMARKS.md) · [Chart](benchmarks/WordPress.png) · [Raw data](benchmarks/wordpress.csv)

Originally developed by [Presslabs](https://www.presslabs.com/). [Contributing](CONTRIBUTING.md) · [Apache 2.0](LICENSE)
