"""Five ways to keep an agent's Markdown memory, behind one endpoint interface."""
import contextlib
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import time

import gitflow


METHODS = ["markdown", "git-save", "git-batch", "gitfs", "gitfs-sync"]
FAMILY = {"markdown": "plain", "git-save": "git", "git-batch": "git",
          "gitfs": "gitfs", "gitfs-sync": "gitfs"}
HERE = Path(__file__).resolve().parent

# The standing instructions an agent needs to use each kind of store.
GUIDE = {
    "plain": (
        "Your memory is the Markdown files in this directory. Read memory.md when a "
        "session starts. Save by rewriting a file. Earlier versions are not kept, so "
        "a changed or deleted line cannot be recovered from here.\n"),
    "git": (
        "Your memory is the Markdown files in this directory. Read memory.md when a "
        "session starts. Save by rewriting a file. The host commits and pushes your "
        "saves, so never run git add, commit, push, reset or checkout yourself. To "
        "look at earlier versions use read-only Git commands: `git log --oneline -- "
        "FILE` lists saves, `git log -S'text' -- FILE` finds the saves that added or "
        "removed a phrase, and `git show REV:FILE` prints a file at a save.\n"),
    "gitfs": (
        "Your memory is the Markdown files in current/. Read current/memory.md when a "
        "session starts. Save by rewriting a file there. history/DATE/TIME-COMMIT/ "
        "holds a read-only copy of every file at each save, and sorted paths run from "
        "oldest to newest. To find the saves that contain a phrase use `grep -l 'text' "
        "history/*/*/FILE`. Restore by copying from history/ into current/.\n"),
}


def isolate():
    """Give every Git child the same identity and no user or system configuration."""
    for key in list(os.environ):
        if key.startswith("GIT_"):
            del os.environ[key]
    os.environ.pop("SENTRY_DSN", None)
    os.environ.update(
        GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0",
        GIT_AUTHOR_NAME="Memory lab", GIT_AUTHOR_EMAIL="lab@example.test",
        GIT_COMMITTER_NAME="Memory lab", GIT_COMMITTER_EMAIL="lab@example.test",
        LC_ALL="C", TZ="UTC")


def git(repo, *args, check=True, env=None):
    result = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True,
                            timeout=120, env=env)
    if check and result.returncode:
        raise RuntimeError(f"git {' '.join(args)}: {result.stderr.strip()}")
    return result.stdout


def wait_for(condition, timeout, interval=.001):
    """Poll until the condition holds. Returns elapsed seconds, or None on timeout."""
    start = time.monotonic()
    while True:
        if condition():
            return time.monotonic() - start
        if time.monotonic() - start > timeout:
            return None
        time.sleep(interval)


def write_tree(root, tree):
    """Make the directory hold exactly these files, leaving .git alone."""
    root = Path(root)
    for path in sorted(p for p in root.rglob("*") if p.is_file() and ".git" not in p.parts):
        if str(path.relative_to(root)) not in tree:
            path.unlink()
    for name, text in tree.items():
        target = root / name
        target.parent.mkdir(parents=True, exist_ok=True)
        if not target.is_file() or target.read_text() != text:
            target.write_text(text)


def read_tree(root):
    root = Path(root)
    return {str(p.relative_to(root)): p.read_text() for p in sorted(root.rglob("*"))
            if p.is_file() and ".git" not in p.parts}


class World:
    """One memory shared by named endpoints: a bare remote, or a directory for plain files."""

    def __init__(self, root, method, quiet=1.0, fetch=2.0, gitfs="gitfs"):
        self.root = Path(root).resolve()
        self.method = method
        self.family = FAMILY[method]
        self.versioned = self.family != "plain"
        self.quiet, self.fetch, self.gitfs = quiet, fetch, gitfs
        self.url = self.root / "remote.git"
        self.parked = self.root / "remote.offline"
        self.shared = self.root / "shared"
        self.endpoints = {}
        self.root.mkdir(parents=True)

    @property
    def remote(self):
        """Where the bare repository is right now, reachable or not."""
        return self.url if self.url.exists() else self.parked

    def seed(self, revisions, spacing=600):
        """Publish full-tree revisions as dated commits. Plain files keep only the last."""
        if not self.versioned:
            self.shared.mkdir()
            write_tree(self.shared, revisions[-1])
            return
        git(self.root, "init", "-q", "--bare", "-b", "main", self.url)
        work = self.root / "seed"
        git(self.root, "init", "-q", "-b", "main", work)
        start = int(time.time()) - (len(revisions) + 1) * spacing
        for index, tree in enumerate(revisions):
            write_tree(work, tree)
            stamp = f"{start + index * spacing} +0000"
            env = dict(os.environ, GIT_AUTHOR_DATE=stamp, GIT_COMMITTER_DATE=stamp)
            git(work, "add", "-A")
            git(work, "commit", "-q", "-m", f"Save memory {index}", env=env)
        git(work, "push", "-q", self.url, "HEAD:main")
        shutil.rmtree(work)

    def endpoint(self, name):
        kind = {"plain": PlainEndpoint, "git": GitEndpoint, "gitfs": GitfsEndpoint}[self.family]
        self.endpoints[name] = endpoint = kind(self, name)
        endpoint.start()
        return endpoint

    def offline(self):
        if self.versioned:
            self.url.rename(self.parked)

    def online(self):
        if self.versioned and self.parked.exists():
            self.parked.rename(self.url)

    def head(self):
        """Read the branch tip without starting a process when the ref is loose."""
        try:
            return (self.remote / "refs" / "heads" / "main").read_text().strip()
        except OSError:
            return git(self.remote, "rev-parse", "main", check=False).strip()

    def show(self, path, rev="main"):
        result = subprocess.run(["git", "-C", str(self.remote), "show", f"{rev}:{path}"],
                                capture_output=True, text=True, timeout=60)
        return result.stdout if result.returncode == 0 else None

    def commits(self):
        return git(self.remote, "rev-list", "main").split()

    def versions(self, path):
        """Every distinct content of one file reachable from the branch."""
        seen = set()
        for blob in set(git(self.remote, "log", "--format=", "--raw", "--no-abbrev", "-m",
                            "main", "--", path).split()):
            if len(blob) == 40 and set(blob) != {"0"}:
                text = git(self.remote, "cat-file", "-p", blob, check=False)
                seen.add(text)
        return seen

    def tree(self):
        """The published files, read from a fresh clone."""
        clone = self.root / f"verify-{time.monotonic_ns()}"
        git(self.root, "clone", "-q", self.remote, clone)
        try:
            return read_tree(clone)
        finally:
            shutil.rmtree(clone)

    def fsck(self):
        result = subprocess.run(["git", "-C", str(self.remote), "fsck", "--strict"],
                                capture_output=True, text=True, timeout=120)
        return result.returncode == 0

    def peer_push(self, edit, message="Peer edit"):
        """Another writer changes the remote directly, wherever it is parked."""
        work = self.root / f"peer-{time.monotonic_ns()}"
        git(self.root, "clone", "-q", self.remote, work)
        edit(work)
        git(work, "add", "-A")
        git(work, "commit", "-q", "-m", message)
        git(work, "push", "-q", "origin", "HEAD:main")
        shutil.rmtree(work)

    def close(self):
        errors = []
        for endpoint in self.endpoints.values():
            try:
                endpoint.close()
            except Exception as error:  # Keep unmounting the others.
                errors.append(error)
        self.online()
        if errors:
            raise errors[0]


class Endpoint:
    """One agent's place to read and write the shared memory."""

    def __init__(self, world, name):
        self.world, self.name = world, name
        self.home = world.root / "endpoints" / name
        self.reported_conflicts = 0

    def read(self, path):
        return (self.cur / path).read_text()

    def raw_write(self, path, text):
        target = self.cur / path
        try:
            target.write_text(text)
        except FileNotFoundError:
            target.parent.mkdir(parents=True)
            target.write_text(text)

    def write(self, path, text):
        """Save a complete file the way an agent's write tool does, then publish."""
        self.raw_write(path, text)
        return self.publish()

    def publish(self):
        """The step this method runs synchronously after a save. Returns its status."""
        return ""

    def flush(self):
        """Ask for everything saved so far to reach the remote now."""
        return True

    def refresh(self):
        """Ask for other writers' published changes now."""
        return True

    def local_head(self):
        return None

    def cpu_ms(self):
        return 0.0

    def close(self):
        pass

    def crash(self):
        """Kill the sync component without warning. Local files stay."""

    def recover(self):
        """Run the operator's recovery procedure. Returns the manual steps taken."""
        return []

    def destroy(self):
        """Lose the machine: the component dies and local storage is gone."""
        self.crash()
        shutil.rmtree(self.home, ignore_errors=True)


class PlainEndpoint(Endpoint):
    def start(self):
        self.view = self.cur = self.storage = self.world.shared

    def destroy(self):
        shutil.rmtree(self.world.shared, ignore_errors=True)


class GitEndpoint(Endpoint):
    def start(self):
        self.view = self.cur = self.storage = self.home / "checkout"
        self.batch = self.world.method == "git-batch"
        self.daemon = None
        self.spent = 0.0
        if not self.cur.exists():
            self.home.mkdir(parents=True, exist_ok=True)
            git(self.home, "clone", "-q", self.world.url, self.cur)
        if self.batch:
            self.daemon = subprocess.Popen(
                [sys.executable, "-B", str(HERE / "gitflow.py"), "watch", str(self.cur),
                 "--quiet", str(self.world.quiet), "--fetch", str(self.world.fetch)],
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
            # The watcher can only flush on SIGTERM once its handler is installed.
            if self.daemon.stdout.readline().strip() != "ready":
                raise RuntimeError("the watcher did not start")

    def _checkpoint(self, pull=False):
        before = gitflow.cpu_ms()
        result = gitflow.checkpoint(self.cur, pull=pull, live=self.batch)
        self.spent += gitflow.cpu_ms() - before
        self.reported_conflicts += len(result["conflicts"])
        return result["status"]

    def publish(self):
        return "" if self.batch else self._checkpoint()

    def flush(self):
        return self._checkpoint() != "deferred"

    def refresh(self):
        return self._checkpoint(pull=True) != "deferred"

    def local_head(self):
        return self.cur / ".git" / "refs" / "heads" / "main"

    def cpu_ms(self):
        return round(self.spent + process_cpu_ms(self.daemon.pid if self.daemon else None), 1)

    def _stop(self, signal_number, timeout):
        if self.daemon:
            if self.daemon.poll() is None:
                self.daemon.send_signal(signal_number)
                self.daemon.wait(timeout=timeout)
            self.daemon.stdout.close()
        self.daemon = None

    def close(self):
        """The watcher makes one last checkpoint on SIGTERM."""
        self._stop(signal.SIGTERM, 60)

    def crash(self):
        self._stop(signal.SIGKILL, 10)

    def recover(self):
        if not self.batch:
            return []
        self.start()
        return ["restart the watcher"]


class GitfsEndpoint(Endpoint):
    def start(self):
        self.view = self.home / "mnt"
        self.cur = self.view / "current"
        self.cache = self.storage = self.home / "cache"
        self.log = self.home / "gitfs.log"
        self.sync = self.world.method == "gitfs-sync"
        self.view.mkdir(parents=True, exist_ok=True)
        options = (f"branch=main,merge_timeout={self.world.quiet},"
                   f"fetch_timeout={self.world.fetch},idle_fetch_timeout={self.world.fetch},"
                   f"repo_path={self.cache},"
                   "committer_name=Memory lab,committer_email=lab@example.test,"
                   f"log={self.log},log_level=info")
        if sys.platform != "darwin":
            options = "allow_root=false," + options
        result = subprocess.run([self.world.gitfs, str(self.world.url), str(self.view),
                                 "-o", options], capture_output=True, text=True, timeout=120)
        if result.returncode:
            raise RuntimeError(f"gitfs mount failed: {result.stderr.strip()}")
        if wait_for(self.cur.is_dir, 30, .005) is None:
            raise TimeoutError("GitFS did not expose current/")
        self.pid = self._pid()

    def _pid(self):
        found = subprocess.run(["pgrep", "-f", f"{self.view} -o"], capture_output=True, text=True)
        pids = [int(p) for p in found.stdout.split()]
        return max(pids) if pids else None

    def _sync(self):
        result = subprocess.run([self.world.gitfs, "sync", "--wait", str(self.view)],
                                capture_output=True, text=True, timeout=120)
        # A later clean refresh must not erase the notice from the first wait.
        if result.returncode == 0:
            notice = re.search(r"^Conflicts resolved: ([0-9]+)$", result.stdout, re.M)
            if notice:
                self.reported_conflicts += int(notice[1])
        return result.returncode == 0

    def publish(self):
        if not self.sync:
            return ""
        return "pushed" if self._sync() else "deferred"

    def flush(self):
        return self._sync()

    refresh = flush

    def local_head(self):
        return self.cache / ".git" / "refs" / "heads" / "main"

    def cpu_ms(self):
        return process_cpu_ms(self.pid)

    def mounted(self):
        return os.path.ismount(self.view)

    def _unmount(self):
        command = ["umount"] if sys.platform == "darwin" else ["fusermount3", "-u"]
        return subprocess.run(command + [str(self.view)], capture_output=True, text=True,
                              timeout=120)

    def close(self):
        """Unmount and wait for the process, which makes one last sync attempt."""
        if not self.mounted():
            return
        result = self._unmount()
        if result.returncode:
            raise RuntimeError(f"unmount failed: {result.stderr.strip()}")
        pid = self.pid
        if pid and wait_for(lambda: not alive(pid), 60, .005) is None:
            raise TimeoutError("GitFS kept running after unmount")
        self.pid = None

    def crash(self):
        if self.pid and alive(self.pid):
            os.kill(self.pid, signal.SIGKILL)
            wait_for(lambda: not alive(self.pid), 10)
        self.pid = None

    def recover(self):
        """Follow docs/mounts.md: clear a dead mount, publish the retained checkout, remount."""
        steps = []
        if os.path.ismount(self.view) or not _reachable(self.view):
            self._unmount()
            steps.append("unmount the dead mount point")
        if git(self.cache, "status", "--porcelain").strip():
            git(self.cache, "add", "-A")
            git(self.cache, "commit", "-q", "-m", "Recover pending memory")
            steps.append("commit pending files in the retained checkout")
        if git(self.cache, "rev-list", "--count", "origin/main..HEAD").strip() != "0":
            git(self.cache, "push", "-q", "origin", "HEAD:main")
            steps.append("push the retained checkout")
        self.start()
        return steps + ["mount again"]

    def destroy(self):
        self.crash()
        if os.path.ismount(self.view) or not _reachable(self.view):
            self._unmount()
        shutil.rmtree(self.home, ignore_errors=True)


def _reachable(path):
    try:
        os.stat(path)
        return True
    except OSError:
        return False


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    with contextlib.suppress(OSError):
        # A zombie has exited. Its parent has not collected it yet.
        return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0] != "Z"
    return True


def process_cpu_ms(pid):
    """User and system time of a process and its reaped children. Linux only."""
    if pid is None:
        return 0.0
    try:
        fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    except OSError:
        return 0.0
    ticks = sum(int(fields[i]) for i in (11, 12, 13, 14))
    return round(ticks * 1000 / os.sysconf("SC_CLK_TCK"), 1)


class Transcript:
    """Run an agent's shell commands and count what enters its context."""

    def __init__(self, endpoint):
        self.endpoint = endpoint
        self.calls = self.sent = self.received = 0

    def sh(self, command):
        result = subprocess.run(["sh", "-c", command], cwd=self.endpoint.view,
                                capture_output=True, text=True, timeout=120)
        output = result.stdout + result.stderr
        self.calls += 1
        self.sent += len(command.encode())
        self.received += len(output.encode())
        return result.stdout

    def read(self, path):
        """Read a current memory file. The path depends on the store."""
        return self.sh(f"cat {self.rel(path)}")

    def rel(self, path):
        return str((self.endpoint.cur / path).relative_to(self.endpoint.view))

    def edit(self, path, old, new):
        """Replace one exact passage, as an edit tool call would, then publish."""
        text = self.endpoint.read(path)
        if text.count(old) != 1:
            raise ValueError("the passage to replace is missing or ambiguous")
        self.calls += 1
        self.sent += len((self.rel(path) + old + new).encode())
        return self.endpoint.write(path, text.replace(old, new))

    @property
    def context(self):
        return self.sent + self.received
