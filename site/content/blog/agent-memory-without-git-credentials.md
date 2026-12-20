---
title: How to save agent memory without giving the agent Git credentials
description: A file-only process updates next.md. A separate host publishes the change. See exactly which paths and permissions each side needs.
date: 2026-12-20
topic: Permissions
weight: 6
---

Our test agent had no Git executable, no SSH key and no access to the repository’s `.git` directory. It could still change what the next session read.

The host owned the checkout and ran the sync process. It shared one subdirectory with the agent. Writing there gave the agent a specific power worth spelling out **before** choosing the directory. It could publish changes to anything in that folder, including deletions.

## What each process sees

Suppose you [mount a dedicated notes repository](/docs/agent-memory/) at `/srv/notes` on the host. Put your two files in a subdirectory called `memory` in the repository.

| Process | Files visible in the experiment |
|---|---|
| Host | `/srv/notes/current/memory/`, the rest of the mount and the private checkout |
| Writer | `/memory/preferences.md` and `/memory/next.md` in a writable directory |
| Reader | The same names on a separate mount, shared read-only |

On Linux the host used a bind mount to give the writer this view. The writer created `/memory/.draft` and renamed it to `/memory/next.md`. That’s why it needed permission to create files in the directory. Sharing just the existing file would break this save pattern.

We stopped the writer as soon as it closed the note. The host kept running. Here’s what the next process read after sync, from the [recorded run](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/results/demo.txt).

```diff
- Triage the payment issue
+ Reproduce the failed checkout with an expired card
```

The preference stayed the same. We also [ran the test with a shell script](/blog/gitfs-vs-git-script-for-agent-memory/) managing a regular checkout. The important choice here is which directory the host shares.

## Where the boundary belongs

For a private GitHub repository, the host needs an identity that can push to that repository. Keep the key, agent socket, tokens, checkout and host home directory outside the worker’s environment. A process running as you with access to your home directory may already have access to those credentials.

Choose a directory whose **entire contents** the worker may change. In our example the writer could also replace `preferences.md`. If preferences are policy, provide them separately as read-only input. If notes need review before publication, use a separate branch and review changes before merging.

## Reproduce the file handoff

The [test runner](https://github.com/vtemian/gitfs/tree/main/benchmarks/memory) uses synthetic notes, a local bare remote and a deterministic program. It doesn’t contact GitHub. From a trusted copy of the GitFS source in a disposable Linux VM with GitFS, FUSE 3, Git and a Rust compiler with static linking support, run this from the repository root.

```sh
sudo benchmarks/memory/run demo
```

The [host code](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/lab.rs) uses private mount and network namespaces and clears the worker’s environment. The [worker](https://github.com/vtemian/gitfs/blob/main/benchmarks/memory/agent.rs) runs as UID 65534 and checks that `/memory/.git` is absent.

This test exercises file access and synchronization with trusted code. [Linux documents the limits of chroot](https://man7.org/linux/man-pages/man2/chroot.2.html). For an agent that runs untrusted commands, enforce the directory and credential restrictions in the sandbox or VM that runs it.
