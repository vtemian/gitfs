"""Identical memory tasks for every store. Each case records timings and validated checks."""
import contextlib
import errno
import hashlib
import os
from pathlib import Path
import random
import re
import shutil
import signal
import statistics
import subprocess
import sys
import threading
import time

from stores import GUIDE, HERE, Transcript, World, git, read_tree, wait_for


END = "<!-- end of memory -->"
WORDS = ("retry checkout refund webhook ledger invoice settle capture void token "
         "cache queue batch audit limit region tenant fallback timeout schema").split()
FIELDS = ["scenario", "case", "method", "rep", "kind", "name", "value", "unit", "detail"]


def code(*parts):
    return hashlib.sha256("/".join(map(str, parts)).encode()).hexdigest()[:10]


class Doc:
    """A project memory note whose every value is derived from the repetition number."""

    def __init__(self, rep):
        self.rep = rep
        self.decisions = {k: code(rep, k) for k in ("sandbox", "gateway", "currency")}
        self.constraints = [
            f"- Never run the checkout against merchant {code(rep, 'merchant')}.",
            f"- Keep retries under 3 until ticket {code(rep, 'blocker')} closes.",
            f"- Fixtures live in bucket {code(rep, 'bucket')}.",
        ]
        self.log = []
        self.count = 0

    def ticket(self):
        self.count += 1
        pick = random.Random(f"{self.rep}/{self.count}")
        words = " ".join(pick.choice(WORDS) for _ in range(6))
        line = f"- T-{self.count:04d}: {words} {code(self.rep, 'ticket', self.count)}"
        self.log = (self.log + [line])[-40:]
        return line

    def text(self):
        parts = ["# Project memory", "", "## Decisions"]
        parts += [f"- {key}: {value}" for key, value in self.decisions.items()]
        if self.constraints:
            parts += ["", "## Constraints", *self.constraints]
        parts += ["", "## Log", *self.log, "", END, ""]
        return "\n".join(parts)


def topic(rep, number, version=0):
    lines = [f"# Topic {number}", ""]
    lines += [f"- {code(rep, 'topic', number, version, i)} " + " ".join(WORDS[i:i + 5])
              for i in range(8)]
    return "\n".join(lines) + "\n"


def history(rep, depth):
    """A long-running project: one ticket per save, with decisions and topics changing."""
    doc = Doc(rep)
    notes = {f"notes/topic-{n}.md": topic(rep, n) for n in range(6)}
    trees, gateways = [], {}
    for index in range(1, depth + 1):
        doc.ticket()
        if index % 9 == 0:
            doc.decisions["gateway"] = code(rep, "gateway", index)
        if index % 7 == 0:
            number = index % 6
            notes[f"notes/topic-{number}.md"] = topic(rep, number, index)
        gateways[doc.count] = doc.decisions["gateway"]
        trees.append({"memory.md": doc.text(), **notes})
    return trees, doc, gateways


def shared_doc(names, lead="none", status=None, sandbox="sb-original"):
    status = status or {}
    parts = ["# Shared memory", "", f"- sandbox: {sandbox}", f"- lead: {lead}"]
    for name in names:
        parts += ["", f"## Agent {name}", f"- status: {status.get(name, 'idle')}"]
    return "\n".join(parts + ["", END, ""])


def set_line(text, heading, key, value):
    """Replace one `- key: value` line, inside a section when a heading is given."""
    pattern = rf"^- {key}: .*$"
    if heading is None:
        return re.sub(pattern, f"- {key}: {value}", text, count=1, flags=re.M)
    head, mark, tail = text.partition(f"## {heading}\n")
    return head + mark + re.sub(pattern, f"- {key}: {value}", tail, count=1, flags=re.M)


class Recorder:
    def __init__(self, rows, **base):
        self.rows, self.base = rows, base

    def _add(self, kind, name, value, unit, detail=""):
        self.rows.append(dict(self.base, kind=kind, name=name, value=value, unit=unit,
                              detail=str(detail).replace("\n", " ")[:300]))

    def metric(self, name, value, unit):
        if value is not None:
            self._add("metric", name, round(value, 3) if isinstance(value, float) else value,
                      unit)

    def ms(self, name, seconds):
        if seconds is not None:
            self._add("metric", name, round(seconds * 1000, 2), "ms")

    def check(self, name, passed, detail=""):
        """Record a validated outcome. None marks a check that does not apply."""
        value = "" if passed is None else int(bool(passed))
        self._add("check", name, value, "bool", detail)

    def context(self, name, transcript):
        self.metric(f"{name}_calls", transcript.calls, "calls")
        self.metric(f"{name}_context_bytes", transcript.context, "bytes")


class Context:
    def __init__(self, root, method, rep, rows, options):
        self.root, self.method, self.rep, self.rows = Path(root), method, rep, rows
        self.options = options
        self.scenario = None

    @contextlib.contextmanager
    def case(self, name, revisions):
        """Seed a new world for one case. A failure becomes a recorded check."""
        rec = Recorder(self.rows, scenario=self.scenario, case=name, method=self.method,
                       rep=self.rep)
        root = self.root / f"{self.scenario}-{name}-{self.method}-{self.rep}"
        world = World(root, self.method, quiet=self.options.quiet, fetch=self.options.fetch,
                      gitfs=self.options.gitfs)
        broken = None
        try:
            try:
                world.seed(revisions)
            except Exception as error:  # The case body still has to run to its first step.
                broken = error
            yield world, rec
            if broken:
                raise broken
        except Exception as error:
            broken = broken or error
        except BaseException as error:
            # An interrupt still stops the stores below, then ends the run.
            broken = error
            raise
        finally:
            try:
                world.close()
            except Exception as error:
                # A store that cannot stop cleanly has not completed the case.
                broken = broken or error
            if broken:
                # Keep the machine's temporary paths out of the published results.
                message = str(broken).replace(str(self.root), "<work>")
                rec.check("completed", False, f"{type(broken).__name__}: {message}")
                print(f"  ! {self.scenario}/{name}/{self.method}: {broken}", file=sys.stderr)
            else:
                rec.check("completed", True)
            mounted = [e for e in world.endpoints.values()
                       if hasattr(e, "mounted") and e.mounted()]
            if mounted:
                print(f"  ! still mounted, keeping {root}", file=sys.stderr)
            elif not self.options.keep:
                shutil.rmtree(root, ignore_errors=True)

    def open(self, world, rec, name):
        start = time.monotonic()
        endpoint = world.endpoint(name)
        wait_for(lambda: (endpoint.cur / "memory.md").is_file(), 30)
        rec.ms("setup_ms", time.monotonic() - start)
        return endpoint


def ref(path):
    try:
        return path.read_text().strip()
    except OSError:
        return git(path.parents[3], "rev-parse", "main", check=False).strip()


class Watch(threading.Thread):
    """Timestamp the first change of the local branch and of the remote branch."""

    def __init__(self, world, endpoint):
        super().__init__(daemon=True)
        self.world, self.local = world, endpoint.local_head()
        self.before = ref(self.local), world.head()
        self.commit = self.remote = None
        self.done = threading.Event()

    def run(self):
        while not self.done.is_set() and (self.commit is None or self.remote is None):
            now = time.monotonic()
            if self.commit is None and ref(self.local) != self.before[0]:
                self.commit = now
            if self.remote is None and self.world.head() != self.before[1]:
                self.remote = now
            time.sleep(.0005)


def timed_save(world, endpoint, path, text, timeout=30):
    """Save once. Returns seconds to acknowledgement, local commit and remote branch."""
    watch = None
    if world.versioned:
        watch = Watch(world, endpoint)
        watch.start()
    start = time.monotonic()
    try:
        endpoint.write(path, text)
        ack = time.monotonic() - start
        if watch is None:
            return ack, None, None
        watch.join(timeout)
    finally:
        if watch is not None:
            watch.done.set()
            watch.join()
    commit = watch.commit - start if watch.commit else None
    remote = watch.remote - start if watch.remote else None
    if remote is not None and world.show(path) != text:
        remote = None
    return ack, commit, remote


def settle(world, endpoint, path, text, timeout=15):
    """Wait for the store's own schedule to publish a file. Returns seconds or None."""
    if not world.versioned:
        return 0.0
    return wait_for(lambda: world.show(path) == text, timeout, .01)


def published(world, endpoint, path, text):
    """Flush, then compare the remote and the local file with the expected text."""
    endpoint.flush()
    local = endpoint.read(path) == text
    if not world.versioned:
        return local
    return local and world.show(path) == text


# --- What an agent does to consult earlier versions ------------------------------------


class Revision:
    def __init__(self, family, where):
        self.family, self.where = family, where

    def cat(self, path):
        if self.family == "git":
            return f"git show {self.where}:{path}"
        return f"cat {self.where}/{path}"


def before_phrase(t, family, path, phrase):
    """Find the newest saved revision that predates a phrase now in the file."""
    if family == "git":
        found = t.sh(f"git log --format=%h -S'{phrase}' -- {path}").split()
        return Revision(family, found[-1] + "^") if found else None
    if family == "gitfs":
        found = t.sh(f"grep -L -- '{phrase}' history/*/*/{path} | tail -n 1").strip()
        return Revision(family, found[:-len(path) - 1]) if found else None
    t.sh("ls -a")
    return None


def first_with(t, family, path, phrase):
    """Find the oldest saved revision that contains a phrase."""
    if family == "git":
        found = t.sh(f"git log --reverse --format=%h -S'{phrase}' -- {path} | head -n 1").strip()
        return Revision(family, found) if found else None
    if family == "gitfs":
        found = t.sh(f"grep -l -- '{phrase}' history/*/*/{path} | head -n 1").strip()
        return Revision(family, found[:-len(path) - 1]) if found else None
    t.sh("ls -a")
    return None


def restore_deleted(t, family, path):
    if family == "git":
        found = t.sh(f"git log --format=%h --diff-filter=D -n 1 -- {path}").strip()
        if found:
            t.sh(f"git show {found}^:{path} > {path}")
    elif family == "gitfs":
        found = t.sh(f"ls history/*/*/{path} | tail -n 1").strip()
        if found:
            t.sh(f"cp {found} current/{path}")
    else:
        t.sh("ls -a notes")
        return False
    return bool(found)


def restore_complete(t, family, path):
    """Replace a torn file with the newest saved revision that ends with the marker."""
    t.sh(f"tail -n 1 {t.rel(path)}")
    if family == "git":
        t.sh("git status --short")
        choices = [f"git show {h}:{path}" for h in
                   t.sh(f"git log --format=%h -n 3 -- {path}").split()]
        target = path
    elif family == "gitfs":
        found = t.sh("ls -d history/*/* | tail -n 3").split()
        choices = [f"cat {snapshot}/{path}" for snapshot in reversed(found)]
        target = f"current/{path}"
    else:
        t.sh("ls -a")
        return False
    for choice in choices:
        if t.sh(f"{choice} | tail -n 1").strip() == END:
            t.sh(f"{choice} > {target}")
            return True
    return False


# --- Scenarios ---------------------------------------------------------------------------


def latency(ctx):
    """How long one save takes to return, to commit locally and to reach the remote."""
    trees, doc, _ = history(ctx.rep, 5)
    with ctx.case("sequential", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        base = len(world.commits()) if world.versioned else 0
        missed = 0
        for _ in range(ctx.options.saves):
            doc.ticket()
            ack, commit, remote = timed_save(world, endpoint, "memory.md", doc.text())
            rec.ms("ack_ms", ack)
            rec.ms("commit_ms", commit)
            rec.ms("remote_ms", remote)
            missed += world.versioned and remote is None
        rec.check("final-note-correct", published(world, endpoint, "memory.md", doc.text()))
        if world.versioned:
            rec.check("every-save-published", missed == 0, f"{missed} not seen in 30 s")
            new = len(world.commits()) - base
            rec.check("one-revision-per-save", new == ctx.options.saves, f"{new} revisions")
            rec.check("remote-fsck", world.fsck())

    trees, doc, _ = history(ctx.rep, 5)
    with ctx.case("burst", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        base = len(world.commits()) if world.versioned else 0
        texts = []
        for index in range(12):
            time.sleep(.25 if index else 0)
            doc.ticket()
            texts.append(doc.text())
            last = time.monotonic()
            endpoint.write("memory.md", texts[-1])
        if settle(world, endpoint, "memory.md", texts[-1]) is not None and world.versioned:
            rec.ms("last_save_to_remote_ms", time.monotonic() - last)
        rec.check("final-note-correct", published(world, endpoint, "memory.md", texts[-1]))
        kept = world.versions("memory.md") if world.versioned else {endpoint.read("memory.md")}
        rec.metric("versions_recoverable", len(kept & set(texts)), "of 12")
        if world.versioned:
            rec.metric("revisions", len(world.commits()) - base, "commits")


def overlap(ctx):
    """Two agents edit one note from their own copies of it."""
    names = ["a", "b"]
    seed = shared_doc(names)

    def pair(world, rec):
        return ctx.open(world, rec, "a"), ctx.open(world, rec, "b")

    def converge(world, a, b):
        for _ in range(3):
            a.flush(), b.flush(), a.refresh(), b.refresh()
        same = a.read("memory.md") == b.read("memory.md")
        return same and (not world.versioned or world.show("memory.md") == a.read("memory.md"))

    with ctx.case("disjoint-sections", [{"memory.md": seed}]) as (world, rec):
        a, b = pair(world, rec)
        mine, theirs = a.read("memory.md"), b.read("memory.md")
        a.write("memory.md", set_line(mine, "Agent a", "status", "a-done"))
        a.flush()
        b.write("memory.md", set_line(theirs, "Agent b", "status", "b-done"))
        rec.check("replicas-converged", converge(world, a, b))
        want = shared_doc(names, status={"a": "a-done", "b": "b-done"})
        got = b.read("memory.md")
        rec.check("both-edits-kept", got == want,
                  "" if got == want else "agent a's edit is missing")

    with ctx.case("same-line", [{"memory.md": seed}]) as (world, rec):
        a, b = pair(world, rec)
        mine, theirs = a.read("memory.md"), b.read("memory.md")
        a.write("memory.md", set_line(mine, None, "sandbox", "sb-from-a"))
        a.flush()
        b.write("memory.md", set_line(theirs, None, "sandbox", "sb-from-b"))
        rec.check("replicas-converged", converge(world, a, b))
        final = b.read("memory.md")
        options = {v: shared_doc(names, sandbox=v) for v in ("sb-from-a", "sb-from-b")}
        winner = [v for v, text in options.items() if text == final]
        rec.check("one-value-won-cleanly", len(winner) == 1, final.splitlines()[2])
        kept = world.versions("memory.md") if world.versioned else {final}
        rec.check("losing-value-recoverable", set(options.values()) <= kept)
        told = bool(a.reported_conflicts or b.reported_conflicts)
        rec.check("writer-told-of-conflict", told,
                  "reported by save or sync" if told else "nothing returned to the writer")

    with ctx.case("stale-rewrite", [{"memory.md": seed}]) as (world, rec):
        a, b = pair(world, rec)
        stale = b.read("memory.md")
        a.write("memory.md", set_line(a.read("memory.md"), "Agent a", "status", "a-done"))
        a.flush(), b.refresh()
        # Agent b rewrites the whole note from what it read before a's save arrived.
        b.write("memory.md", set_line(stale, "Agent b", "status", "b-done"))
        rec.check("replicas-converged", converge(world, a, b))
        reverted = "- status: a-done" not in b.read("memory.md")
        rec.check("overwrite-happened", reverted, "the stale rewrite removed agent a's line")
        t = Transcript(b)
        start = time.monotonic()
        t.read("memory.md")
        found = first_with(t, world.family, "memory.md", "- status: a-done")
        if found:
            line = t.sh(found.cat("memory.md") + " | grep -A1 '^## Agent a' | tail -n 1")
            t.edit("memory.md", "## Agent a\n- status: idle", "## Agent a\n" + line.strip())
        rec.ms("recover_ms", time.monotonic() - start)
        rec.context("recover", t)
        want = shared_doc(names, status={"a": "a-done", "b": "b-done"})
        rec.check("lost-edit-restored", published(world, b, "memory.md", want))


def overwrite(ctx):
    """A bad save changes a decision, deletes a section and adds a valid line."""
    for depth in ctx.options.depths:
        trees, doc, gateways = history(ctx.rep, depth)
        with ctx.case(f"selective@{depth}", trees) as (world, rec):
            endpoint = ctx.open(world, rec, "a")
            notes = {k: v for k, v in trees[-1].items() if k != "memory.md"}
            good = doc.decisions["sandbox"]
            constraints = doc.constraints
            doc.decisions["sandbox"] = bad = code(ctx.rep, "wrong")
            doc.constraints = []
            doc.ticket()
            endpoint.write("memory.md", doc.text())
            endpoint.flush()
            for step in range(4):
                time.sleep(1.1)
                doc.ticket()
                endpoint.write("memory.md", doc.text())
                if step == 1:
                    (endpoint.cur / "notes/topic-3.md").unlink()
                    endpoint.publish()
                endpoint.flush()
            time.sleep(1.1)

            t = Transcript(endpoint)
            start = time.monotonic()
            t.read("memory.md")
            found = before_phrase(t, world.family, "memory.md", f"- sandbox: {bad}")
            if found:
                line = t.sh(found.cat("memory.md") + " | grep '^- sandbox:'").strip()
                t.edit("memory.md", f"- sandbox: {bad}", line)
                block = t.sh(found.cat("memory.md") + " | sed -n '/^## Constraints$/,/^$/p'")
                t.edit("memory.md", "## Log\n", block + "## Log\n")
            restore_deleted(t, world.family, "notes/topic-3.md") and endpoint.publish()
            rec.ms("recover_ms", time.monotonic() - start)
            rec.context("recover", t)

            doc.decisions["sandbox"], doc.constraints = good, constraints
            want = {"memory.md": doc.text(), **notes}
            endpoint.flush()
            got = read_tree(endpoint.cur)
            rec.check("decision-restored", f"- sandbox: {good}\n" in got.get("memory.md", ""))
            rec.check("section-restored", "\n".join(constraints) in got.get("memory.md", ""))
            rec.check("deleted-file-restored",
                      got.get("notes/topic-3.md") == notes["notes/topic-3.md"])
            rec.check("later-saves-kept", doc.log[-1] in got.get("memory.md", ""))
            rec.check("exact-state-local", got == want)
            if world.versioned:
                rec.check("exact-state-fresh-clone", world.tree() == want)
                rec.check("remote-fsck", world.fsck())

            # A question about the past: which gateway applied when a ticket was first logged?
            number = max(1, doc.count - depth // 2 - 5)
            t = Transcript(endpoint)
            start = time.monotonic()
            found = first_with(t, world.family, "memory.md", f"T-{number:04d}:")
            answer = t.sh(found.cat("memory.md") + " | grep '^- gateway:'") if found else ""
            rec.ms("asof_ms", time.monotonic() - start)
            rec.context("asof", t)
            rec.check("past-value-answered", answer.strip() == f"- gateway: {gateways[number]}",
                      f"ticket {number} of {doc.count}")

    trees, doc, _ = history(ctx.rep, 5)
    with ctx.case("rapid", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        doc.decisions["sandbox"] = good = code(ctx.rep, "fresh")
        endpoint.write("memory.md", doc.text())
        time.sleep(.3)
        doc.decisions["sandbox"] = bad = code(ctx.rep, "wrong")
        endpoint.write("memory.md", doc.text())
        settle(world, endpoint, "memory.md", doc.text())
        endpoint.flush()
        time.sleep(1.1)
        t = Transcript(endpoint)
        t.read("memory.md")
        found = before_phrase(t, world.family, "memory.md", f"- sandbox: {bad}")
        line = t.sh(found.cat("memory.md") + " | grep '^- sandbox:'").strip() if found else ""
        rec.check("value-saved-0.3s-before-overwrite-recoverable",
                  line == f"- sandbox: {good}", line or "no earlier revision")


WRITER = """
import os, sys, time
path, text, mode = sys.argv[1], sys.stdin.read(), sys.argv[2]
if mode == "torn":
    with open(path, "w") as out:
        out.write(text[:len(text) * 2 // 5])
        out.flush()
        print("ready", flush=True)
        time.sleep(60)
with open(path + ".new", "w") as out:
    out.write(text)
print("ready", flush=True)
time.sleep(60)
os.replace(path + ".new", path)
"""


def killed_writer(endpoint, path, text, mode):
    """Start a save in another process and kill it before the save completes."""
    writer = subprocess.Popen([sys.executable, "-c", WRITER, str(endpoint.cur / path), mode],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    writer.stdin.write(text)
    writer.stdin.close()
    if writer.stdout.readline().strip() != "ready":
        raise RuntimeError("the writer did not start")
    writer.send_signal(signal.SIGKILL)
    writer.wait(timeout=10)


def interrupted(ctx):
    """A save or the sync component dies part way through."""
    trees, doc, _ = history(ctx.rep, 8)
    old = doc.text()
    doc.ticket()
    new = doc.text()

    with ctx.case("torn-write", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        killed_writer(endpoint, "memory.md", new, "torn")
        time.sleep(world.quiet + 1.5)
        endpoint.flush()
        torn = endpoint.read("memory.md")
        rec.check("note-left-incomplete", torn not in (old, new), f"{len(torn)} bytes left")
        if world.versioned:
            rec.metric("torn_note_published", int(world.show("memory.md") == torn), "bool")
        t = Transcript(endpoint)
        start = time.monotonic()
        restore_complete(t, world.family, "memory.md") and endpoint.publish()
        rec.ms("recover_ms", time.monotonic() - start)
        rec.context("recover", t)
        rec.check("last-complete-note-restored", published(world, endpoint, "memory.md", old))

    with ctx.case("killed-before-rename", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        killed_writer(endpoint, "memory.md", new, "rename")
        time.sleep(world.quiet + 1.5)
        rec.check("note-stays-complete", published(world, endpoint, "memory.md", old))
        if world.versioned:
            rec.metric("temporary_file_published", int("memory.md.new" in world.tree()), "bool")

    if ctx.options.no_kill:
        return
    with ctx.case("sync-component-killed", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        endpoint.raw_write("memory.md", new)
        if world.method == "git-save":
            # What a killed `git commit` leaves behind.
            (endpoint.cur / ".git" / "index.lock").touch()
        endpoint.crash()
        start = time.monotonic()
        steps = endpoint.recover()
        endpoint.publish()
        seen = settle(world, endpoint, "memory.md", new)
        rec.ms("recover_ms", time.monotonic() - start)
        rec.metric("manual_steps", len(steps), "steps")
        rec.check("unpublished-save-survived", seen is not None and endpoint.read("memory.md") == new,
                  "; ".join(steps))
        doc.ticket()
        endpoint.write("memory.md", doc.text())
        rec.check("service-restored", published(world, endpoint, "memory.md", doc.text()))


def review(ctx, world, rec, doc, added):
    """Start from the remote alone, then look at what the last sessions changed."""
    start = time.monotonic()
    endpoint = world.endpoint("b")
    text = endpoint.read("memory.md")
    rec.ms("ready_ms", time.monotonic() - start)
    rec.check("state-recovered", text == doc.text())
    t = Transcript(endpoint)
    start = time.monotonic()
    t.read("memory.md")
    if world.family == "git":
        seen = t.sh("git log -n 3 -p --format='%h %ad' --date=short -- memory.md")
    else:
        found = t.sh("ls -d history/*/* | tail -n 4").split()
        seen = "".join(t.sh(f"diff {a}/memory.md {b}/memory.md")
                       for a, b in zip(found, found[1:]))
    rec.ms("review_ms", time.monotonic() - start)
    rec.context("review", t)
    rec.check("last-three-changes-found", all(f"+{line}" in seen or f"> {line}" in seen
                                              for line in added))


def fresh(ctx):
    """A new session with an empty context, on the same machine or after losing it."""
    trees, doc, _ = history(ctx.rep, 40)
    with ctx.case("machine-loss", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        rec.metric("guide_bytes", len(GUIDE[world.family].encode()), "bytes")
        rec.metric("note_bytes", len(endpoint.read("memory.md").encode()), "bytes")
        added = []
        for _ in range(3):
            added.append(doc.ticket())
            endpoint.write("memory.md", doc.text())
            endpoint.flush()
            time.sleep(1.1)
        if not ctx.options.no_kill:
            endpoint.destroy()
        else:
            endpoint.close()
            shutil.rmtree(endpoint.storage if not world.versioned else endpoint.home)
        if not world.versioned:
            rec.check("state-recovered", False, "the only copy was on the lost machine")
        else:
            review(ctx, world, rec, doc, added)

    if ctx.options.no_kill:
        return

    trees, doc, _ = history(ctx.rep, 5)
    with ctx.case("loss-window", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        saved = []
        for gap in (1.5, 1.5, 1.5, 1.5, 1.5, .3, .3, 0):
            saved.append(doc.ticket())
            endpoint.write("memory.md", doc.text())
            time.sleep(gap)
        endpoint.destroy()
        text = world.show("memory.md") or "" if world.versioned else ""
        rec.metric("saves_lost", sum(line not in text for line in saved), "of 8")
        rec.check("newest-save-survived", saved[-1] in text)


def remount(ctx):
    """Stop cleanly with an unpublished save, start again, repeat."""
    trees, doc, _ = history(ctx.rep, 40)
    with ctx.case("stop-with-pending-save", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        kept = same = True
        for _ in range(5):
            doc.ticket()
            endpoint.write("memory.md", doc.text())
            start = time.monotonic()
            endpoint.close()
            rec.ms("stop_ms", time.monotonic() - start)
            if world.versioned:
                kept &= world.show("memory.md") == doc.text()
            start = time.monotonic()
            endpoint.start()
            same &= endpoint.read("memory.md") == doc.text()
            rec.ms("restart_ms", time.monotonic() - start)
        rec.check("note-kept-across-restarts", same)
        rec.check("pending-save-published-by-stop", kept if world.versioned else None)
        rec.check("final-note-correct", published(world, endpoint, "memory.md", doc.text()))
        if world.versioned:
            other = ctx.open(world, rec, "b")
            rec.check("fresh-copy-matches", other.read("memory.md") == doc.text())
            rec.check("remote-fsck", world.fsck())


def syncfail(ctx):
    """The remote disappears, comes back, or moves on while a writer was cut off."""
    trees, doc, _ = history(ctx.rep, 8)
    with ctx.case("offline-saves", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        world.offline()
        texts = []
        for _ in range(5):
            doc.ticket()
            texts.append(doc.text())
            endpoint.write("memory.md", texts[-1])
            time.sleep(1.2)
        rec.check("saves-kept-locally", endpoint.read("memory.md") == texts[-1])
        world.online()
        # GitFS backs off for at most 32 s after repeated failures.
        seen = settle(world, endpoint, "memory.md", texts[-1], 45)
        rec.ms("unaided_recovery_ms", seen if world.versioned else None)
        rec.check("published-without-help", None if not world.versioned else seen is not None,
                  "" if seen is not None else "nothing retried in 45 s without a new save")
        rec.check("final-note-correct", published(world, endpoint, "memory.md", texts[-1]))
        if world.versioned:
            kept = world.versions("memory.md")
            rec.metric("versions_recoverable", len(kept & set(texts)), "of 5")
            rec.check("remote-fsck", world.fsck())

    names = ["a", "b"]
    seed = shared_doc(names)
    if ctx.method != "markdown":
        with ctx.case("diverged-while-offline", [{"memory.md": seed}]) as (world, rec):
            endpoint = ctx.open(world, rec, "a")
            world.offline()
            text = set_line(seed, "Agent a", "status", "a-done")
            endpoint.write("memory.md", set_line(text, None, "sandbox", "sb-from-a"))
            time.sleep(world.quiet + .5)

            def peer(work):
                theirs = set_line(seed, "Agent b", "status", "b-done")
                (work / "memory.md").write_text(set_line(theirs, None, "sandbox", "sb-from-b"))

            world.peer_push(peer)
            world.online()
            endpoint.flush(), endpoint.refresh()
            final = endpoint.read("memory.md")
            rec.check("replica-matches-remote", world.show("memory.md") == final)
            options = {v: shared_doc(names, sandbox=v, status={"a": "a-done", "b": "b-done"})
                       for v in ("sb-from-a", "sb-from-b")}
            rec.check("disjoint-edits-merged", final in options.values(),
                      "" if final in options.values() else "one writer's section was dropped")
            kept = "\n".join(world.versions("memory.md"))
            rec.check("losing-value-recoverable",
                      "sb-from-a" in kept and "sb-from-b" in kept and "b-done" in kept)
            told = bool(endpoint.reported_conflicts)
            rec.check("writer-told-of-conflict", told,
                      "reported by save or sync" if told else "nothing returned to the writer")
            rec.check("remote-fsck", world.fsck())

    trees, doc, _ = history(ctx.rep, 8)
    with ctx.case("stop-while-offline", trees) as (world, rec):
        endpoint = ctx.open(world, rec, "a")
        world.offline()
        doc.ticket()
        endpoint.write("memory.md", doc.text())
        with contextlib.suppress(Exception):
            endpoint.close()
        world.online()
        start = time.monotonic()
        steps = []
        try:
            endpoint.start()
        except RuntimeError:
            steps = endpoint.recover()
        endpoint.flush()
        rec.ms("recover_ms", time.monotonic() - start)
        rec.metric("manual_steps", len(steps), "steps")
        rec.check("save-survived-and-published", published(world, endpoint, "memory.md", doc.text()),
                  "; ".join(steps))


def percentile(values, share):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(len(ordered) * share))]


def edit_shared(endpoint, heading, key, value, retries=None):
    """Only repeat idempotent field assignments. Always read a fresh copy."""
    delays = iter((.025, .05, .1))
    while True:
        try:
            text = set_line(endpoint.read("memory.md"), heading, key, value)
            endpoint.raw_write("memory.md", text)
            break
        except OSError as error:
            delay = next(delays, None)
            if error.errno != errno.ESTALE or retries is None or delay is None:
                raise
            retries.append(value)
            time.sleep(delay)
    endpoint.publish()


def concurrent(ctx):
    """Several agents journal and update one shared note at a realistic pace."""
    for fleet in ctx.options.fleets:
        names = [f"a{i}" for i in range(fleet)]
        seed = {"memory.md": shared_doc(names),
                **{f"agents/{n}.md": f"# Journal of {n}\n\n" for n in names}}
        with ctx.case(f"agents-{fleet}", [seed]) as (world, rec):
            endpoints = [ctx.open(world, rec, name) for name in names]
            base = len(world.commits()) if world.versioned else 0
            seen, stop = [], threading.Event()
            ops, journals, status, leads = [], {n: [] for n in names}, {}, {"none"}
            retries = [] if ctx.options.retry_stale else None
            lock = threading.Lock()
            failures = []

            def observe():
                last = world.head()
                while not stop.is_set():
                    head = world.head()
                    if head != last:
                        seen.append((time.monotonic(), head))
                        last = head
                    time.sleep(.002)

            def agent(endpoint, name):
                try:
                    work(endpoint, name)
                except Exception as error:
                    failures.append(error)

            def work(endpoint, name):
                pick = random.Random(f"{ctx.rep}/{fleet}/{name}")
                for step in range(ctx.options.ops):
                    if stop.wait(pick.uniform(*ctx.options.think)):
                        return
                    roll, value = pick.random(), f"{name}/{step}"
                    start = time.monotonic()
                    if roll < .6:
                        path = f"agents/{name}.md"
                        endpoint.write(path, endpoint.read(path) + f"- {value}\n")
                        journals[name].append((value, start))
                    elif roll < .85:
                        edit_shared(endpoint, f"Agent {name}", "status", value, retries)
                        status[name] = value
                    else:
                        edit_shared(endpoint, None, "lead", value, retries)
                        with lock:
                            leads.add(value)
                    with lock:
                        ops.append(time.monotonic() - start)

            observer = threading.Thread(target=observe, daemon=True)
            if world.versioned:
                observer.start()
            workers = [threading.Thread(target=agent, args=pair) for pair in zip(endpoints, names)]
            before = time.monotonic()
            for worker in workers:
                worker.start()
            try:
                for worker in workers:
                    worker.join()
            except BaseException:
                # An interrupted run stops its agents before their stores are closed.
                stop.set()
                for worker in workers:
                    worker.join()
                raise
            if retries is not None:
                rec.metric("shared_edits_retried", len(set(retries)), "edits")
                rec.metric("stale_retries", len(retries), "retries")
            if failures:
                stop.set()
                raise failures[0]
            done = time.monotonic()
            rec.ms("workload_ms", done - before)

            def converged():
                """Equal branch tips can hide a save that a batching store has yet to commit."""
                if not world.versioned:
                    return True
                head = world.head()
                if any(ref(e.local_head()) != head for e in endpoints):
                    return False
                published = world.tree()
                return all(read_tree(e.cur) == published for e in endpoints)

            unaided = wait_for(converged, world.quiet + 2 * world.fetch + 3, .05)
            rec.check("converged-without-help", unaided is not None,
                      "" if unaided is not None else "replicas differed until an explicit sync")
            rounds = 0
            while not converged() and rounds < 8:
                rounds += 1
                for endpoint in endpoints:
                    endpoint.flush()
                for endpoint in endpoints:
                    endpoint.refresh()
            rec.ms("converge_ms", time.monotonic() - done)
            rec.metric("sync_rounds_needed", rounds, "rounds")
            time.sleep(.1)
            stop.set()
            if world.versioned:
                observer.join()

            final = world.tree() if world.versioned else read_tree(world.shared)
            rec.check("replicas-match-published-state",
                      all(read_tree(e.cur) == final for e in endpoints))
            lost = {}
            for name in names:
                have = final.get(f"agents/{name}.md", "").splitlines()[2:]
                want = [f"- {value}" for value, _ in journals[name]]
                if have != want:
                    lost[name] = len([line for line in want if line not in have])
            rec.metric("journal_lines_lost", sum(lost.values()), "lines")
            rec.check("journals-complete", not lost,
                      " ".join(f"{n}: {count} missing" for n, count in lost.items()))
            memory = final.get("memory.md", "")
            stale = [n for n, value in status.items()
                     if f"## Agent {n}\n- status: {value}\n" not in memory]
            rec.metric("status_updates_lost", len(stale), "agents")
            rec.check("own-status-updates-kept", not stale, " ".join(stale))
            lead = re.search(r"^- lead: (.*)$", memory, re.M)
            rec.check("shared-line-valid", bool(lead) and lead.group(1) in leads)
            rec.check("note-well-formed", memory.endswith(END + "\n")
                      and memory.count("## Agent ") == fleet)

            rec.ms("ack_p50_ms", statistics.median(ops))
            rec.ms("ack_p95_ms", percentile(ops, .95))
            rec.ms("ack_max_ms", max(ops))
            if world.versioned:
                arrival = []
                counts = {n: 0 for n in names}
                for moment, head in seen:
                    for name in names:
                        text = world.show(f"agents/{name}.md", head) or ""
                        have = len(text.splitlines()) - 2
                        arrival += [moment - start for _, start in journals[name][counts[name]:have]]
                        counts[name] = max(counts[name], have)
                if arrival:
                    rec.ms("remote_p50_ms", statistics.median(arrival))
                    rec.ms("remote_p95_ms", percentile(arrival, .95))
                    rec.ms("remote_max_ms", max(arrival))
                rec.metric("journal_saves_timed", len(arrival), "saves")
                log = git(world.remote, "rev-list", "--parents", "main").splitlines()
                rec.metric("revisions", len(log) - base, "commits")
                rec.metric("merge_commits", sum(len(line.split()) > 2 for line in log), "commits")
                rec.metric("conflicts_reported", sum(e.reported_conflicts for e in endpoints), "files")
                rec.check("remote-fsck", world.fsck())
            rec.metric("saves", len(ops), "saves")
            if sys.platform == "linux":
                rec.metric("sync_cpu_ms", sum(e.cpu_ms() for e in endpoints), "ms")


def upkeep(ctx):
    """What the store costs when nothing happens, and what it leaves on disk."""
    for depth in ctx.options.depths:
        trees, _, _ = history(ctx.rep, depth)
        with ctx.case(f"idle@{depth}", trees) as (world, rec):
            endpoint = ctx.open(world, rec, "a")
            used = endpoint.cpu_ms()
            time.sleep(ctx.options.idle)
            if sys.platform == "linux":
                rec.metric("idle_cpu_ms_per_min",
                           (endpoint.cpu_ms() - used) * 60 / ctx.options.idle, "ms")
            size = sum(p.stat().st_size for p in endpoint.storage.rglob("*") if p.is_file())
            rec.metric("local_bytes", size, "bytes")
            processes = {"markdown": 0, "git-save": 0}.get(world.method, 1)
            rec.metric("resident_processes", processes, "processes")
            glue = 0
            if world.family == "git":
                glue = sum(1 for line in (HERE / "gitflow.py").read_text().splitlines()
                           if line.strip() and not line.strip().startswith(("#", '"""')))
            rec.metric("workflow_code_lines", glue, "lines")


SCENARIOS = dict(latency=latency, overlap=overlap, overwrite=overwrite,
                 interrupted=interrupted, fresh=fresh, remount=remount, syncfail=syncfail,
                 concurrent=concurrent, upkeep=upkeep)
