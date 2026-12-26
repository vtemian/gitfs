import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from notes import Store, dispatch, git, isolate


class TestNotes(unittest.TestCase):
    @patch.dict(os.environ, GIT_CONFIG_COUNT="1", GIT_CONFIG_KEY_0="commit.gpgsign",
                GIT_CONFIG_VALUE_0="true", GIT_CONFIG_PARAMETERS="'commit.gpgsign=true'")
    def test_ignore_inherited_git_settings(self):
        isolate()
        self.assertEqual({k for k in os.environ if k.startswith("GIT_CONFIG")},
                         {"GIT_CONFIG_GLOBAL", "GIT_CONFIG_NOSYSTEM"})
        self.exercise("git")

    def exercise(self, method):
        isolate()
        with tempfile.TemporaryDirectory() as tmp:
            store = Store(Path(tmp) / "trial", method)
            try:
                store.start("original\n")
                self.assertIsNone(store.previous())
                request = {"method": "tools/call", "params": {"name": "save_note",
                           "arguments": {"text": "replacement\n"}}}
                self.assertNotIn("isError", dispatch(store, request))
                self.assertEqual(store.file.read_text(), "replacement\n")
                self.assertIsNone(store.save("replacement\n"))
                if method == "markdown":
                    self.assertIsNone(store.previous())
                    self.assertFalse(store.remote.exists())
                else:
                    self.assertEqual(store.previous(), "original\n")
                    self.assertGreater(store.save("original\n"), 0)
                    self.assertEqual(store.previous(), "replacement\n")
                    self.assertEqual(git(store.remote, "show", "main:memory.md"), "original\n")
                    self.assertEqual(git(store.remote, "rev-list", "--count", "main"), "3\n")
                    git(store.remote, "fsck", "--strict")
            finally:
                store.close()

    def test_plain(self):
        self.exercise("markdown")

    def test_git(self):
        self.exercise("git")

    @unittest.skipUnless(os.getenv("TEST_GITFS"), "needs a real mount")
    def test_gitfs(self):
        self.exercise("gitfs")

    def test_no_arbitrary_file_access(self):
        self.assertIsNone(dispatch(None, {"method": "tools/call", "params": {"name": "ls"}}))
        bad = {"name": "save_note", "arguments": {"text": "x" * 2049}}
        self.assertTrue(dispatch(None, {"method": "tools/call", "params": bad})["isError"])
