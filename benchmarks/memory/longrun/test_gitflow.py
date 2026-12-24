"""The Git workflow on disposable repositories. No mount or network is needed."""
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest

import gitflow
from stores import git, isolate


class TestCheckpoint(unittest.TestCase):
    def setUp(self):
        isolate()
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.remote = self.root / "remote.git"
        git(self.root, "init", "-q", "--bare", "-b", "main", self.remote)
        self.a = self.clone("a")
        (self.a / "memory.md").write_text("# Memory\n\n- one: 1\n\n## Notes\n\n- two: 2\n")
        self.assertEqual(gitflow.checkpoint(self.a)["status"], "pushed")
        self.b = self.clone("b")

    def clone(self, name):
        git(self.root, "clone", "-q", self.remote, self.root / name)
        return self.root / name

    def edit(self, repo, old, new):
        path = repo / "memory.md"
        path.write_text(path.read_text().replace(old, new))

    def published(self):
        return git(self.remote, "show", "main:memory.md")

    def test_nothing_to_do_is_clean(self):
        self.assertEqual(gitflow.checkpoint(self.a)["status"], "clean")
        self.assertEqual(git(self.remote, "rev-list", "--count", "main").strip(), "1")

    def test_disjoint_edits_are_replayed_without_a_merge_commit(self):
        self.edit(self.a, "one: 1", "one: changed")
        gitflow.checkpoint(self.a)
        self.edit(self.b, "two: 2", "two: changed")
        result = gitflow.checkpoint(self.b)
        self.assertEqual((result["status"], result["retries"], result["conflicts"]),
                         ("pushed", 1, []))
        self.assertIn("one: changed", self.published())
        self.assertIn("two: changed", self.published())
        self.assertEqual(git(self.remote, "rev-list", "--merges", "main"), "")

    def test_same_line_keeps_local_reports_it_and_keeps_the_other_in_history(self):
        self.edit(self.a, "one: 1", "one: from-a")
        gitflow.checkpoint(self.a)
        self.edit(self.b, "one: 1", "one: from-b")
        self.edit(self.b, "two: 2", "two: from-b")
        result = gitflow.checkpoint(self.b)
        self.assertEqual(result["conflicts"], ["memory.md"])
        self.assertIn("one: from-b", self.published())
        self.assertIn("one: from-a", git(self.remote, "show", "main^2:memory.md"))

    def test_edit_against_a_remote_deletion_keeps_the_local_file(self):
        (self.a / "memory.md").unlink()
        (self.a / "other.md").write_text("kept\n")
        gitflow.checkpoint(self.a)
        self.edit(self.b, "one: 1", "one: from-b")
        self.assertEqual(gitflow.checkpoint(self.b)["status"], "pushed")
        self.assertIn("one: from-b", self.published())
        self.assertEqual(git(self.remote, "show", "main:other.md"), "kept\n")

    def test_live_checkout_merges_without_rewinding_or_stashing(self):
        self.edit(self.a, "one: 1", "one: changed")
        gitflow.checkpoint(self.a)
        self.edit(self.b, "two: 2", "two: changed")
        self.assertEqual(gitflow.checkpoint(self.b, live=True)["status"], "pushed")
        self.assertIn("one: changed", self.published())
        self.assertIn("two: changed", self.published())
        self.assertEqual(len(git(self.remote, "rev-list", "--merges", "main").split()), 1)

    def test_live_checkout_puts_off_a_merge_over_an_unsaved_edit(self):
        self.edit(self.a, "one: 1", "one: changed")
        gitflow.checkpoint(self.a)
        (self.b / "other.md").write_text("local\n")
        git(self.b, "add", "-A")
        git(self.b, "commit", "-q", "-m", "Local save")
        self.edit(self.b, "two: 2", "two: unsaved")
        original = gitflow.run

        def after_staging(repo, *args, **options):
            result = original(repo, *args, **options)
            if args[0] == "commit":
                # The writer saves again between the commit and the merge.
                self.edit(self.b, "two: unsaved", "two: newer unsaved")
            return result

        gitflow.run = after_staging
        self.addCleanup(setattr, gitflow, "run", original)
        result = gitflow.checkpoint(self.b, pull=True, live=True)
        self.assertEqual(result["status"], "deferred")
        self.assertIn("two: newer unsaved", (self.b / "memory.md").read_text())
        self.assertEqual(git(self.b, "stash", "list"), "")
        gitflow.run = original
        self.assertEqual(gitflow.checkpoint(self.b, pull=True, live=True)["status"], "pushed")
        self.assertIn("two: newer unsaved", self.published())
        self.assertIn("one: changed", self.published())

    def test_offline_commit_is_deferred_then_published(self):
        parked = self.root / "parked.git"
        self.remote.rename(parked)
        self.edit(self.a, "one: 1", "one: offline")
        self.assertEqual(gitflow.checkpoint(self.a)["status"], "deferred")
        parked.rename(self.remote)
        self.assertEqual(gitflow.checkpoint(self.a)["status"], "pushed")
        self.assertIn("one: offline", self.published())

    def test_stale_index_lock_is_removed(self):
        (self.a / ".git" / "index.lock").touch()
        self.edit(self.a, "one: 1", "one: after-crash")
        result = gitflow.checkpoint(self.a)
        self.assertEqual((result["status"], result["unlocked"]), ("pushed", 1))

    def test_git_cpu_time_is_counted(self):
        before = gitflow.cpu_ms()
        self.edit(self.a, "one: 1", "one: again")
        gitflow.checkpoint(self.a)
        self.assertGreater(gitflow.cpu_ms(), before)

    def test_git_cpu_time_is_counted_per_thread(self):
        seen = []
        self.edit(self.a, "one: 1", "one: again")
        gitflow.checkpoint(self.a)
        thread = threading.Thread(target=lambda: seen.append(gitflow.cpu_ms()))
        thread.start()
        thread.join()
        self.assertEqual(seen, [0.0])

    def test_refused_commit_is_an_error_instead_of_clean(self):
        hook = self.a / ".git" / "hooks" / "pre-commit"
        hook.parent.mkdir(exist_ok=True)
        hook.write_text("#!/bin/sh\nexit 1\n")
        hook.chmod(0o755)
        self.edit(self.a, "one: 1", "one: refused")
        with self.assertRaises(RuntimeError):
            gitflow.checkpoint(self.a)


class TestWatch(unittest.TestCase):
    def test_waits_for_quiet_then_flushes_on_sigterm(self):
        isolate()
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            git(root, "init", "-q", "--bare", "-b", "main", root / "remote.git")
            git(root, "clone", "-q", root / "remote.git", root / "a")
            (root / "a" / "memory.md").write_text("seed\n")
            gitflow.checkpoint(root / "a")
            watcher = subprocess.Popen(
                [sys.executable, "-B", gitflow.__file__, "watch", str(root / "a"),
                 "--quiet", "0.4", "--fetch", "60"], stdout=subprocess.PIPE, text=True)
            try:
                self.assertEqual(watcher.stdout.readline().strip(), "ready")
                for number in range(4):
                    (root / "a" / "memory.md").write_text(f"draft {number}\n")
                    time.sleep(.1)
                count = git(root / "remote.git", "rev-list", "--count", "main").strip()
                self.assertEqual(count, "1", "published before the edits settled")
                deadline = time.monotonic() + 10
                while git(root / "remote.git", "show", "main:memory.md") != "draft 3\n":
                    self.assertLess(time.monotonic(), deadline)
                    time.sleep(.05)
                self.assertEqual(git(root / "remote.git", "rev-list", "--count", "main").strip(), "2")
                (root / "a" / "memory.md").write_text("last words\n")
            finally:
                watcher.terminate()
                watcher.wait(timeout=20)
                watcher.stdout.close()
            self.assertEqual(git(root / "remote.git", "show", "main:memory.md"), "last words\n")


if __name__ == "__main__":
    unittest.main()
