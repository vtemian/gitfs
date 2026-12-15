---
title: GitFS
linktitle: GitFS
description: Automatic Git commits and read-only snapshots through FUSE
---

GitFS exposes a branch through a writable working directory and a read-only history tree. The Rust executable connects to a local repository, SSH remote or HTTPS remote through libgit2.

- [Install and mount](usage.md)
- [Mount options](arguments.md)
- [How GitFS works](how-it-works.md)
