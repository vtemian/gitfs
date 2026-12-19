---
title: Synchronization
description: Check a push, handle competing edits and recover work when the remote is unavailable.
---

Saving a file changes `current/` immediately. The remote only sees the change after GitFS makes a commit and pushes it.

## When does GitFS push?

By default, GitFS waits for five seconds without edits and for the last writable file to close. An editor holding any file open for writing can delay the whole batch. If the tree has not changed, GitFS skips the commit.

While the mount is active, GitFS fetches every 30 seconds. When idle, it checks every 30 minutes. [Polling and batching](arguments.md#synchronization-and-identity) can be tuned separately.

## Check a push

Run the commands as the user who mounted the branch. For a mount created with `sudo mount`, use `sudo` here too.

| Command | What it tells you |
| --- | --- |
| `gitfs status` | The local state and the last fetched remote state. No network request. |
| `gitfs sync` | A sync request was queued. |
| `gitfs sync --wait` | The result of a fresh fetch, integration and any required push. |

Give the mount point after the command when outside the mount. Close writers before requesting a sync. The waiting client gives up after 120 seconds. The worker continues running.

In `status`, **Pending paths** counts uncommitted changes. **Open writers** explains a delayed commit. **Origin** shows how many commits the local branch is ahead or behind. A fetched commit can appear here while an open writer still prevents checkout.

## Two writers

Start in `gitfs-demo/` after the [local example](usage.md#local-example). Use Bash. The clone named `writer` plays the part of a second person. Bring it up to date and mount the same branch.

```sh
git -C writer pull --ff-only
gitfs "$PWD/origin.git" notes -o allow_root=false
```

Keep the file open on descriptor 3 while the other person pushes a different meeting place.

```sh
exec 3>notes/current/plan.txt
printf 'Meet at the station\n' >&3
printf 'Meet at the library\n' > writer/plan.txt
git -C writer commit -am 'Change the meeting place'
git -C writer push origin main
gitfs status notes
```

Look for `Open writers: 1`. Close the file, wait for the merge and read each parent's version from the remote.

```sh
exec 3>&-
gitfs sync --wait notes
git -C origin.git show main:plan.txt
git -C origin.git show main^1:plan.txt
git -C origin.git show main^2:plan.txt
fusermount3 -u notes
```

```text
Meet at the station
Meet at the station
Meet at the library
```

**On a conflict, the entire local file wins.** A local deletion wins too. GitFS combines changes that merge cleanly. The merge commit keeps both parents, so you can [recover the other version](filesystem.md#restore-a-deleted-file) from its snapshot. GitFS never force-pushes.

## When the remote is unavailable

GitFS retries failed transfers with increasing delays, up to 32 seconds. Read **Last error** and **Retry** in `gitfs status`. Check the URL, credentials and network. After fixing the problem, request another sync.

Try this only in the disposable `gitfs-demo/` directory with `notes` unmounted. Rename the local remote to simulate an outage. The first sync is expected to fail. If you have enabled `set -e`, run this interactively in a fresh shell instead.

```sh
gitfs "$PWD/origin.git" notes -o allow_root=false
mv origin.git offline.git
printf 'Bring a map\n' > notes/current/packing.txt
gitfs sync --wait notes
gitfs status notes
```

GitFS reports `fetch failed`. The file is already in a local commit, so `status` shows one commit ahead and zero pending paths. Put the remote back and verify the missing file arrived.

```sh
mv offline.git origin.git
gitfs sync --wait notes
git -C origin.git show main:packing.txt
fusermount3 -u notes
```

## After a failed unmount

On shutdown GitFS makes a final attempt to commit and push. If it fails, GitFS keeps the checkout and logs its path. Copy that directory, including `.git/`, to safe storage before troubleshooting. The OS can remove temporary directories.

In the saved copy, inspect `git status --short` and `git diff HEAD` for edits. Use `git log --oneline --branches --not --remotes` to find unpublished commits. Check the remote before pushing. If you use Git LFS, upload the [LFS objects](arguments.md#git-lfs) first.

A persistent checkout must be clean, unlocked and fully pushed before GitFS can reuse it. Keep the saved copy until you have checked the files on the remote.
