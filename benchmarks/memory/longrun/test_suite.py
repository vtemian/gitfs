"""The harness itself: fixtures, scoring and the report. GitFS cases need TEST_GITFS."""
import argparse
import errno
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import Mock, patch

import report
from scenarios import (END, FIELDS, SCENARIOS, Context, Doc, Transcript, edit_shared, history, set_line,
                       shared_doc)
from stores import GitfsEndpoint, World, isolate


def options(**changes):
    values = dict(quiet=.4, fetch=1.0, gitfs=os.getenv("TEST_GITFS", "gitfs"), saves=2, ops=4,
                  think=(.05, .2), fleets=[2], depths=[12], idle=.2, no_kill=False, keep=False,
                  retry_stale=False)
    return argparse.Namespace(**{**values, **changes})


def play(test, scenario, method, **changes):
    """Run one scenario and return its checks as {(case, name): value}."""
    isolate()
    temp = tempfile.mkdtemp(prefix="longrun-test-")
    test.addCleanup(shutil.rmtree, temp, True)
    rows = []
    context = Context(temp, method, 1, rows, options(**changes))
    context.scenario = scenario
    SCENARIOS[scenario](context)
    test.assertEqual(os.listdir(temp), [], "a case left files or a mount behind")
    for row in rows:
        test.assertEqual(list(row), FIELDS)
    return {(r["case"], r["name"]): r["value"] for r in rows if r["kind"] == "check"}, rows


class TestFixtures(unittest.TestCase):
    def test_history_is_deterministic_and_bounded(self):
        first, doc, gateways = history(1, 60)
        again, _, _ = history(1, 60)
        other, _, _ = history(2, 60)
        self.assertEqual(first, again)
        self.assertNotEqual(first[-1], other[-1])
        self.assertEqual(len(doc.log), 40)
        self.assertTrue(first[-1]["memory.md"].endswith(END + "\n"))
        self.assertEqual(len(set(gateways.values())), 7)

    def test_set_line_touches_one_section(self):
        text = shared_doc(["a", "b"])
        changed = set_line(text, "Agent b", "status", "done")
        self.assertEqual(changed, shared_doc(["a", "b"], status={"b": "done"}))
        self.assertEqual(set_line(text, None, "sandbox", "x"), shared_doc(["a", "b"], sandbox="x"))

    def test_seeded_world_keeps_every_version(self):
        isolate()
        with tempfile.TemporaryDirectory() as temp:
            trees, _, _ = history(1, 6)
            world = World(Path(temp) / "w", "git-save")
            world.seed(trees)
            self.assertEqual(len(world.commits()), 6)
            self.assertEqual(world.versions("memory.md"), {t["memory.md"] for t in trees})
            self.assertEqual(world.tree(), trees[-1])
            self.assertTrue(world.fsck())
            endpoint = world.endpoint("a")
            transcript = Transcript(endpoint)
            self.assertEqual(transcript.read("memory.md"), trees[-1]["memory.md"])
            self.assertEqual(transcript.context,
                             len("cat memory.md") + len(trees[-1]["memory.md"].encode()))
            world.close()


class TestScoring(unittest.TestCase):
    @patch("scenarios.time.sleep")
    def test_retry_reapplies_the_edit_to_a_fresh_note(self, sleep):
        endpoint = Mock()
        endpoint.read.side_effect = [shared_doc(["a"]), shared_doc(["a"], lead="peer")]
        endpoint.raw_write.side_effect = [OSError(errno.ESTALE, "stale"), None]
        retries = []
        edit_shared(endpoint, "Agent a", "status", "done", retries)
        self.assertEqual(retries, ["done"])
        sleep.assert_called_once_with(.025)
        expected = shared_doc(["a"], lead="peer", status={"a": "done"})
        self.assertEqual(endpoint.raw_write.call_args.args, ("memory.md", expected))
        endpoint.publish.assert_called_once_with()

    @patch("scenarios.time.sleep")
    def test_retries_are_opt_in_bounded_and_only_for_stale_edits(self, sleep):
        for error, retries, reads in [(errno.ESTALE, None, 1), (errno.EIO, [], 1),
                                      (errno.ESTALE, [], 4)]:
            endpoint = Mock()
            endpoint.read.side_effect = OSError(error, "failure")
            with self.assertRaises(OSError):
                edit_shared(endpoint, None, "lead", "a", retries)
            self.assertEqual(endpoint.read.call_count, reads)
            endpoint.raw_write.assert_not_called()
        endpoint = Mock()
        endpoint.read.return_value = shared_doc(["a"])
        endpoint.publish.side_effect = OSError(errno.ESTALE, "stale")
        with self.assertRaises(OSError):
            edit_shared(endpoint, None, "lead", "a", [])
        self.assertEqual(endpoint.raw_write.call_count, 1)

    @patch("stores.subprocess.run")
    def test_only_successful_sync_notices_count_across_refreshes(self, run):
        endpoint = GitfsEndpoint(argparse.Namespace(root=Path("."), gitfs="gitfs"), "a")
        endpoint.view = Path("mnt")
        run.return_value.returncode = 0
        run.return_value.stdout = "synchronized\nConflicts resolved: 2\nLast conflicting merge: abc\n"
        endpoint.flush()
        run.return_value.returncode = 1
        endpoint.flush()
        run.return_value.returncode = 0
        run.return_value.stdout = "synchronized\n"
        endpoint.refresh()
        self.assertEqual(endpoint.reported_conflicts, 2)

    @unittest.skipUnless(os.getenv("TEST_GITFS"), "needs a GitFS executable and a mount")
    def test_gitfs_reports_same_line_conflict(self):
        # Both endpoints refresh explicitly. A background fetch between
        # the writes would turn this conflict into a sequential overwrite.
        checks, _ = play(self, "overlap", "gitfs-sync", fetch=60)
        for name in ("completed", "writer-told-of-conflict", "losing-value-recoverable",
                     "one-value-won-cleanly"):
            self.assertEqual(checks["same-line", name], 1, name)

    def test_plain_files_lose_what_git_keeps(self):
        plain, _ = play(self, "overlap", "markdown")
        versioned, _ = play(self, "overlap", "git-save")
        for checks in (plain, versioned):
            self.assertTrue(all(v == 1 for (_, name), v in checks.items() if name == "completed"))
        self.assertEqual(plain["disjoint-sections", "both-edits-kept"], 0)
        self.assertEqual(versioned["disjoint-sections", "both-edits-kept"], 1)
        self.assertEqual(plain["stale-rewrite", "lost-edit-restored"], 0)
        self.assertEqual(versioned["stale-rewrite", "lost-edit-restored"], 1)
        self.assertEqual(versioned["same-line", "writer-told-of-conflict"], 1)

    def test_selective_recovery_is_exact_for_git_and_fails_for_plain_files(self):
        checks, rows = play(self, "overwrite", "git-save")
        self.assertEqual(checks["selective@12", "exact-state-fresh-clone"], 1)
        self.assertEqual(checks["selective@12", "past-value-answered"], 1)
        self.assertEqual(checks["rapid", "value-saved-0.3s-before-overwrite-recoverable"], 1)
        report.validate([{k: str(v) for k, v in row.items()} for row in rows], reps=1)
        plain, _ = play(self, "overwrite", "markdown")
        self.assertEqual(plain["selective@12", "exact-state-local"], 0)
        self.assertEqual(plain["selective@12", "later-saves-kept"], 1)

    def test_batching_drops_a_version_that_was_overwritten_before_it_settled(self):
        checks, _ = play(self, "overwrite", "git-batch")
        self.assertEqual(checks["rapid", "value-saved-0.3s-before-overwrite-recoverable"], 0)
        self.assertEqual(checks["selective@12", "exact-state-fresh-clone"], 1)

    def test_concurrent_agents_wait_for_a_pending_batched_save(self):
        checks, rows = play(self, "concurrent", "git-batch", quiet=1.0, ops=3, think=(.01, .05))
        for name in ("replicas-match-published-state", "journals-complete",
                     "own-status-updates-kept", "completed"):
            self.assertEqual(checks["agents-2", name], 1, name)
        wait, = [r["value"] for r in rows if r["name"] == "converge_ms"]
        self.assertGreater(wait, 900, "declared convergence before the quiet period ended")

    def test_a_failing_case_is_recorded_and_cleaned_up(self):
        checks, _ = play(self, "remount", "gitfs", gitfs="/nonexistent/gitfs")
        self.assertEqual(checks["stop-with-pending-save", "completed"], 0)

    def test_a_failed_setup_is_recorded_with_its_own_error(self):
        original = World.seed
        self.addCleanup(setattr, World, "seed", original)

        def full_disk(world, revisions, spacing=600):
            raise OSError("No space left on device")

        World.seed = full_disk
        _, rows = play(self, "remount", "git-save")
        done, = [r for r in rows if r["name"] == "completed"]
        self.assertEqual((done["value"], done["detail"]), (0, "OSError: No space left on device"))

    @unittest.skipUnless(os.getenv("TEST_GITFS"), "needs a GitFS executable and a mount")
    def test_gitfs_recovers_exactly_and_remounts(self):
        checks, _ = play(self, "overwrite", "gitfs")
        self.assertEqual(checks["selective@12", "exact-state-fresh-clone"], 1)
        self.assertEqual(checks["rapid", "value-saved-0.3s-before-overwrite-recoverable"], 0)
        checks, _ = play(self, "remount", "gitfs")
        self.assertEqual(checks["stop-with-pending-save", "pending-save-published-by-stop"], 1)


class TestReport(unittest.TestCase):
    def row(self, **changes):
        base = dict(scenario="latency", case="sequential", method="git-save", rep="1",
                    kind="check", name="completed", value="1", unit="bool", detail="")
        return {**base, **changes}

    def test_rejects_bad_rows_and_missing_completion(self):
        report.validate([self.row()], reps=1)
        for bad in (dict(value="2"), dict(method="svn"), dict(kind="guess"), dict(rep="0")):
            with self.assertRaises(ValueError):
                report.validate([self.row(**bad)])
        metric = self.row(kind="metric", name="ack_ms", value="1.5", unit="ms")
        with self.assertRaises(ValueError):
            report.validate([metric])
        with self.assertRaises(ValueError):
            report.validate([self.row(), metric, self.row(kind="metric", value="-1", unit="ms")])
        for reps in (0, 2):
            with self.assertRaises(ValueError):
                report.validate([self.row()], reps=reps)
        with self.assertRaises(ValueError):
            report.validate([self.row(value="")])

    def test_tables_count_passes_and_show_spread(self):
        rows = [self.row(), self.row(rep="2", value="0"), self.row(rep="3", value=""),
                self.row(kind="metric", name="ack_ms", value="2", unit="ms"),
                self.row(rep="2", kind="metric", name="ack_ms", value="1500", unit="ms")]
        methods, checks, metrics = report.tables(rows)
        self.assertEqual(methods, ["git-save"])
        self.assertEqual(checks, [["latency/sequential", "completed", "1/2"]])
        self.assertEqual(metrics, [["latency/sequential", "ack_ms", "751 (2–1,500)", "ms", "2"]])


if __name__ == "__main__":
    unittest.main()
