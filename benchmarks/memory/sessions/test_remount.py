"""Independent storage check on macOS (FSKit) or Linux (FUSE), no model calls."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from notes import Store, git, isolate
from study import inject, scenario


def unmount(store):
    if sys.platform == "darwin" and store.mount.is_mount():
        subprocess.run(["umount", store.mount], check=True, timeout=30)
    else:
        store.close()


@unittest.skipUnless(os.getenv("TEST_REMOUNT"), "needs two real mounts")
class TestRemount(unittest.TestCase):
    def cleanup(self, temp, mount):
        self.assertFalse(mount.is_mount(), f"still mounted, keeping {temp}")
        shutil.rmtree(temp)

    def test_selective_repair_survives_fresh_checkout(self):
        isolate()
        seed, values, turns = scenario(1)
        original = seed + "".join(prompt.splitlines()[-1] + "\n" for prompt, _ in turns[:5])
        damaged = inject(original, values)
        repaired = original + "- ticket: " + values["ticket"] + "\n"
        temp = Path(tempfile.mkdtemp(prefix="note-remount-"))
        store = Store(temp / "trial", "gitfs")
        self.addCleanup(self.cleanup, temp, store.mount)
        try:
            store.start(original)
            store.save(damaged)
            self.assertEqual(store.previous(), original)
            store.save(repaired)
            self.assertEqual(store.previous(), damaged)
        finally:
            unmount(store)

        self.assertFalse(store.mount.is_mount())
        try:
            subprocess.run(["gitfs", store.remote, store.mount, "-o",
                            f"allow_root=false,branch=main,repo_path={store.root}/fresh"],
                           check=True, timeout=30)
            self.assertEqual(store.file.read_text(), repaired)
            self.assertEqual(store.previous(), damaged)
            self.assertEqual(git(store.remote, "show", "main~2:memory.md"), original)
        finally:
            unmount(store)
