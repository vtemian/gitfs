"""A Git commit workflow for agent memory: one checkpoint call, or a debounced watcher.

`checkpoint` stages every change, commits, pushes and integrates a competing
push. `watch` calls it after a quiet period, on a fetch timer and at SIGTERM.
"""
import argparse
import contextlib
import fcntl
import os
from pathlib import Path
import signal
import subprocess
import threading
import time


_cpu = threading.local()


def cpu_ms():
    """CPU time of the Git children the calling thread has reaped."""
    return round(getattr(_cpu, "seconds", 0.0) * 1000, 1)


def run(repo, *args, check=True):
    """Run one Git command and account for its CPU time."""
    proc = subprocess.Popen(["git", "-C", str(repo), *args], stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True)
    out = proc.stdout.read()
    proc.stdout.close()
    # Reap the child here to read its resource usage.
    _, status, usage = os.wait4(proc.pid, 0)
    proc.returncode = os.waitstatus_to_exitcode(status)
    _cpu.seconds = getattr(_cpu, "seconds", 0.0) + usage.ru_utime + usage.ru_stime
    if check and proc.returncode:
        raise RuntimeError(f"git {' '.join(args)}: {out.strip()}")
    return proc.returncode, out


@contextlib.contextmanager
def locked(repo):
    """Serialise every checkpoint on one checkout, across processes."""
    with open(Path(repo) / ".git" / "memory.lock", "w") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        yield


def _keep_local(repo):
    """Finish a merge that -X ours could not, such as an edit against a deletion."""
    _, names = run(repo, "diff", "--name-only", "--diff-filter=U")
    for name in names.splitlines():
        if run(repo, "checkout", "--ours", "--", name, check=False)[0] == 0:
            run(repo, "add", "--", name)
        else:
            run(repo, "rm", "-q", "--", name, check=False)
    run(repo, "commit", "-q", "--no-edit")


def _integrate(repo, live):
    """Bring in origin/main. Returns the files both sides changed, or None when put off.

    A synchronous save owns the checkout, so its commits are replayed for a
    linear history. A watcher shares the checkout with a writer and must not
    rewind files the writer may be reading, so it merges and never stashes.
    """
    if not live:
        if run(repo, "rebase", "-q", "origin/main", check=False)[0] == 0:
            return []
        run(repo, "rebase", "--abort", check=False)
    _, base = run(repo, "merge-base", "HEAD", "origin/main")
    base = base.strip()
    mine = set(run(repo, "diff", "--name-only", base, "HEAD")[1].split("\n"))
    theirs = set(run(repo, "diff", "--name-only", base, "origin/main")[1].split("\n"))
    message = "Merge origin/main, keeping local lines where both sides changed"
    if run(repo, "merge", "-q", "-X", "ours", "-m", message, "origin/main", check=False)[0] != 0:
        if not (Path(repo) / ".git" / "MERGE_HEAD").exists():
            # Git refused to touch a file with a newer unsaved edit. Try again later.
            return None
        _keep_local(repo)
    return sorted((mine & theirs) - {""})


def checkpoint(repo, message="Save memory", pull=False, live=False):
    """Commit and publish the working tree.

    Returns `status` (clean, pushed or deferred), the number of push `retries`,
    whether remote commits were `integrated` and the `conflicts` resolved in
    favour of local lines. A deferred commit stays local until a later call succeeds.
    Pass `live` when another process may write to the checkout during the call.
    """
    repo = Path(repo)
    result = dict(status="clean", retries=0, conflicts=[], unlocked=0, integrated=False)
    with locked(repo):
        stale = repo / ".git" / "index.lock"
        if stale.exists():
            # Every writer holds memory.lock, so this lock belongs to a dead process.
            stale.unlink()
            result["unlocked"] = 1
        run(repo, "add", "-A")
        code, said = run(repo, "commit", "-q", "-m", message, check=False)
        committed = code == 0
        if not committed and run(repo, "diff", "--cached", "--quiet", check=False)[0] != 0:
            # Git refused staged changes, which is different from having nothing to commit.
            raise RuntimeError(f"git commit: {said.strip()}")
        for attempt in range(6):
            fetched = pull or attempt > 0
            if fetched:
                if run(repo, "fetch", "-q", "origin", "main", check=False)[0] != 0:
                    break
                code, behind = run(repo, "rev-list", "--count", "HEAD..origin/main", check=False)
                if code == 0 and behind.strip() != "0":
                    conflicts = _integrate(repo, live)
                    if conflicts is None:
                        break
                    result["conflicts"] += conflicts
                    result["integrated"] = True
            if fetched or not committed:
                # An empty remote has no origin/main until the first push.
                code, heads = run(repo, "rev-parse", "HEAD", "origin/main", check=False)
                if code == 0 and len(set(heads.split())) == 1:
                    result["status"] = "pushed" if committed or attempt else "clean"
                    return result
            if run(repo, "push", "-q", "origin", "HEAD:main", check=False)[0] == 0:
                result["status"] = "pushed"
                return result
            result["retries"] = attempt + 1
        result["status"] = "deferred"
        return result


def signature(repo):
    """Sizes and modification times of the working tree, without starting Git."""
    seen = []
    stack = [str(repo)]
    while stack:
        with os.scandir(stack.pop()) as entries:
            for entry in entries:
                if entry.name == ".git":
                    continue
                if entry.is_dir(follow_symlinks=False):
                    stack.append(entry.path)
                info = entry.stat(follow_symlinks=False)
                seen.append((entry.path, info.st_size, info.st_mtime_ns))
    return sorted(seen)


def watch(repo, quiet, fetch):
    """Checkpoint after `quiet` seconds without changes. Poll every `fetch` seconds when idle."""
    stop = threading.Event()
    signal.signal(signal.SIGTERM, lambda *_: stop.set())
    print("ready", flush=True)
    saved = current = signature(repo)
    changed = polled = time.monotonic()
    deferred = False
    while not stop.wait(.05):
        now = time.monotonic()
        latest = signature(repo)
        if latest != current:
            current, changed = latest, now
        pending = current != saved
        due = now - polled >= fetch
        # Like GitFS, leave the checkout alone until pending edits have settled.
        if pending and now - changed < quiet or not (pending or due):
            continue
        with contextlib.suppress(RuntimeError):
            result = checkpoint(repo, pull=due or deferred, live=True)
            deferred = result["status"] == "deferred"
            after = signature(repo)
            if not result["integrated"]:
                # Git left the files alone, so any difference is a newer edit.
                saved = current
                current = after
            elif run(repo, "status", "--porcelain")[1].strip():
                saved, current = None, after
            else:
                saved = current = after
            changed = time.monotonic()
        if due:
            polled = time.monotonic()
    with contextlib.suppress(RuntimeError):
        checkpoint(repo, live=True)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("command", choices=["checkpoint", "watch"])
    cli.add_argument("repo", type=Path)
    cli.add_argument("--quiet", type=float, default=1.0)
    cli.add_argument("--fetch", type=float, default=30.0)
    options = cli.parse_args()
    if options.command == "watch":
        watch(options.repo, options.quiet, options.fetch)
    else:
        print(checkpoint(options.repo, pull=True)["status"])
