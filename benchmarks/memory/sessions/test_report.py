from pathlib import Path
import tempfile
import unittest

from report import AGENTS, REPS, collect, summary, validate
from study import METHODS, scenario


class TestReport(unittest.TestCase):
    def test_require_complete_balanced_sample(self):
        rows = []
        for agent in AGENTS:
            for rep in REPS:
                for order, method in enumerate(METHODS[rep - 1:] + METHODS[:rep - 1], 1):
                    for step, (_, expected) in enumerate(scenario(rep)[2], 1):
                        rows.append(dict(agent=agent, rep=rep, method=method, order=order,
                                         step=step, answer=expected, expected=expected,
                                         correct="1", published="" if method == "markdown" else "1"))
        validate(rows)
        self.assertRaises(ValueError, validate, rows[:-1])
        self.assertRaises(ValueError, validate, rows[:-1] + rows[:1])
        self.assertRaises(ValueError, validate, [*rows[:-1], dict(rows[-1], answer="OTHER")])

    def test_reject_failed_worker(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "claude1.status").write_text("1")
            with self.assertRaisesRegex(ValueError, "worker failed"):
                list(collect(root))

    def test_recovery_requires_evidence_and_selective_write(self):
        row = dict(step="7", answer="a", calls="RHW", correct="1", intact="1",
                   unchanged="0", cli_ms="30", output_tokens="8", push_ms="12.2")
        self.assertEqual(summary([row])["repaired"], 1)
        for override in (dict(intact="0"), dict(calls="RW"), dict(unchanged="1")):
            self.assertEqual(summary([dict(row, **override)])["repaired"], 0)

        unknown = dict(row, calls="RH", answer="UNKNOWN", unchanged="1", correct="0",
                       intact="0", push_ms="")
        result = summary([unknown, dict(unknown, step="9", correct="1")])
        self.assertEqual(result["abstained"], 1)
        self.assertEqual(result["repaired"], 0)
        self.assertEqual(result["read9"], 1)
        self.assertEqual(result["median_push_ms"], "")
