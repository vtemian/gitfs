import json
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from client import parse, session


class TestController(unittest.TestCase):
    def test_codex_final_message(self):
        def message(value):
            return {"type": "item.completed", "item": {"type": "agent_message", "text": value}}
        events = [message("checking"), message("UNKNOWN"),
                  {"type": "turn.completed", "usage": {"output_tokens": 13}}]
        lines = list(map(json.dumps, events))
        self.assertEqual(parse("codex", "\n".join(lines))[:2], ("UNKNOWN", 13))
        self.assertRaises(ValueError, parse, "codex", lines[0])

    @patch("client.subprocess.run")
    def test_only_export_codes(self, run):
        model = "claude-sonnet-5-6"
        for value in ("abcdef1234", "abcdef1234 9999999999", "UNKNOWN", "unrelated text"):
            stdout = json.dumps(dict(is_error=False, subtype="success", result=value,
                                     modelUsage={model: {}}, usage={"output_tokens": 8}))
            run.return_value = SimpleNamespace(returncode=0, stdout=stdout)
            result = session("claude", "example", "/tmp/task", dict(trial="a/0", prompt="read"))
            self.assertEqual(result["answer"], "OTHER" if "text" in value else value)
            self.assertEqual(result["model"], model)
            self.assertNotIn("OPENAI_API_KEY", run.call_args.kwargs["env"])
            self.assertNotIn("ANTHROPIC_API_KEY", run.call_args.kwargs["env"])
