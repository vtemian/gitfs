import os
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import verified_merge


class VerifiedMergeTests(unittest.TestCase):
    def setUp(self):
        self.pr = {
            "number": 23, "merged_at": "2026-12-23", "merge_commit_sha": "merge",
            "base": {"ref": "main", "sha": "before"}, "head": {"sha": "branch"},
        }
        self.run_info = {"id": 42, "conclusion": "success"}
        self.artifact = {"name": "gitfs-pr-23-tree-ubuntu-22.04", "expired": False}
        self.responses = {
            "commits/merge/pulls": [self.pr],
            "actions/workflows/ci.yml/runs?event=pull_request&head_sha=branch&per_page=1":
                {"workflow_runs": [self.run_info]},
            "actions/runs/42/artifacts": {"artifacts": [self.artifact]},
        }

    def check(self, before="before", tree="tree"):
        return verified_merge.verified_run(self.responses.__getitem__, before, "merge", tree)

    def test_exact_merge_tree(self):
        self.assertEqual(self.check(), 42)
        self.assertIsNone(self.check(tree="changed"))
        self.assertIsNone(self.check(before="different-push-base"))

    def test_direct_push_or_unrelated_pr(self):
        for field, value in (("merged_at", None), ("merge_commit_sha", "other"),
                             ("base", {"ref": "other", "sha": "before"}), ("number", 24)):
            with self.subTest(field=field), patch.dict(self.pr, {field: value}):
                self.assertIsNone(self.check())
        self.responses["commits/merge/pulls"] = []
        self.assertIsNone(self.check())

    def test_only_successful_rust_builds(self):
        for conclusion in (None, "cancelled", "failure", "skipped"):
            with self.subTest(conclusion=conclusion), patch.dict(self.run_info, conclusion=conclusion):
                self.assertIsNone(self.check())
        self.artifact["expired"] = True
        self.assertIsNone(self.check())
        self.responses["actions/runs/42/artifacts"]["artifacts"] = []
        self.assertIsNone(self.check())

    def output(self, get):
        with tempfile.NamedTemporaryFile() as output, patch.dict(
            os.environ, BEFORE="before", GITHUB_SHA="merge", GITHUB_OUTPUT=output.name
        ), patch.object(verified_merge, "api", side_effect=get), patch(
            "subprocess.check_output", return_value="tree\n"
        ), patch("sys.stdout"):
            verified_merge.main()
            return output.read()

    def test_only_confirmed_merge_sets_output(self):
        self.assertEqual(self.output(self.responses.__getitem__), b"verified=true\n")
        self.assertEqual(self.output(subprocess.TimeoutExpired("gh", 15)), b"")
        self.assertEqual(self.output(lambda _: []), b"")
