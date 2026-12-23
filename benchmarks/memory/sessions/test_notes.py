import os
from pathlib import Path
import tempfile
import unittest

from notes import Store, dispatch, git, isolate


class TestNotes(unittest.TestCase):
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
