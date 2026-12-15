# GitFS

Mount a Git branch as a directory. Edit files in `current/` and GitFS commits and pushes your changes. Browse earlier versions in `history/` without switching branches.

Mount WordPress read-only on Linux. This requires a [build from main](docs/usage.md#linux-mount) with FUSE 3.

```sh
mkdir wp
sudo mount -t fuse.gitfs -o ro,allow_other,branch=gitfs-demo-search \
  https://github.com/vtemian/WordPress.git wp

ls wp/current
ls wp/history | head
sudo umount wp
```

The first mount clones the full history. For a private, writable mount, use a remote you can push to and `-o rw,branch=main`. With `sudo`, GitFS runs as root.

[Install GitFS](docs/usage.md#installation) · [Mount options](docs/arguments.md) · [Git LFS](docs/usage.md#git-lfs) · [SSH walkthrough](docs/usage.md#wordpress-on-github) · [Recovery](docs/usage.md#shutdown-and-recovery)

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
