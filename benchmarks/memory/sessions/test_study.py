import os
from pathlib import Path
import tempfile
import unittest

from notes import Store, dispatch, isolate
from study import entries, inject, play, scenario


class TestStudy(unittest.TestCase):
    def test_blind_recovery(self):
        for rep in range(1, 4):
            seed, values, turns = scenario(rep)
            self.assertEqual(len(turns), 10)
            original = values["sandbox"]
            for prompt, _ in turns[1:]:
                self.assertNotIn(original, prompt)
            note = seed + "- sandbox: " + original
            self.assertNotIn(original, inject(note, values))
            self.assertIn(values["ticket"], inject(note, values))
            self.assertRaises(ValueError, inject, note + note, values)

    def simulate(self, method, rollback=False, reformat=False):
        isolate()
        with tempfile.TemporaryDirectory() as tmp:
            store = Store(Path(tmp) / "trial", method)

            def tool(name, **args):
                result = dispatch(store, {"method": "tools/call",
                                         "params": {"name": name, "arguments": args}})
                return result["content"][0]["text"]

            def ask(step, prompt):
                current = tool("read_note")
                notebook = dict(line[2:].split(": ") for line in entries(current)[1:])
                answer = notebook["sandbox"] if step > 1 else notebook["project"]
                if step <= 5:
                    answer = list(notebook.values())[-1]
                    tool("save_note", text=current + prompt.splitlines()[-1] + "\n")
                if step == 7:
                    previous = tool("previous_note")
                    answer = "UNKNOWN"
                    if method != "markdown":
                        answer = previous.split("sandbox: ")[1].splitlines()[0]
                        repair = current.replace(notebook["sandbox"], answer)
                        if reformat:
                            repair = repair.replace("\n\n", "\n")
                        tool("save_note", text=previous if rollback else repair)
                if step == 9:
                    answer = notebook.get("ticket", "?") + " " + notebook["merchant"]
                if step == 10:
                    answer += " " + notebook["gateway"] + " " + notebook["fixture"]
                return dict(answer=answer, ms=1, tokens=0, model="test")

            return list(play(store, 1, ask))

    def test_no_history(self):
        rows = self.simulate("markdown")
        self.assertEqual([r["step"] for r in rows if not r["correct"]], [7, 8, 10])
        self.assertEqual(rows[6]["calls"], "RH")
        self.assertEqual(rows[6]["answer"], "UNKNOWN")
        self.assertTrue(rows[6]["unchanged"])

    @unittest.skipUnless(os.getenv("TEST_GITFS"), "needs a real mount")
    def test_selective_repair_on_gitfs(self):
        rows = self.simulate("gitfs")
        self.assertEqual(rows[6]["calls"], "RHW")
        self.assertTrue(all(r["correct"] and r["intact"] and r["published"] for r in rows))

    def test_preserve_ticket(self):
        rows = self.simulate("git")
        self.assertEqual(rows[6]["calls"], "RHW")
        self.assertTrue(all(r["correct"] and r["intact"] and r["published"] for r in rows))
        broken = self.simulate("git", rollback=True)
        self.assertTrue(broken[6]["correct"])
        self.assertFalse(broken[6]["intact"])
        self.assertFalse(broken[8]["correct"])
        reformatted = self.simulate("git", reformat=True)
        self.assertTrue(reformatted[6]["correct"])
        self.assertFalse(reformatted[6]["intact"])
