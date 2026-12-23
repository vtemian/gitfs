"""Lightweight controller. Run from a machine with signed-in CLIs and SSH access."""
import argparse
import json
import os
import re
import subprocess
import tempfile
import time


def command(agent, host, root, trial):
    args = ["-T", "-o", "BatchMode=yes", "-o", "ForwardAgent=no", host,
            "python3", "-B", root + "/src/notes.py", root + "/" + trial]
    if agent == "claude":
        config = {"mcpServers": {"notes": {"command": "/usr/bin/ssh", "args": args}}}
        return ["claude", "-p", "--model", "sonnet", "--effort", "low",
                "--restricted", "--no-chrome", "--no-session-persistence",
                "--disable-slash-commands", "--strict-mcp-config", "--tools", "",
                "--settings", '{"autoMemoryEnabled":false}', "--permission-mode", "dontAsk",
                "--permission-prompts", "none", "--mcp-config", json.dumps(config),
                "--allowedTools", "mcp__notes__read_note,mcp__notes__save_note,mcp__notes__previous_note",
                "--output-format", "json"]
    config = ('mcp_servers.notes={command="/usr/bin/ssh",args=' + json.dumps(args)
              + ',env_vars=["SSH_AUTH_SOCK"],required=true}')
    cmd = ["codex", "--no-daemon", "exec", "--ephemeral",
           "--ignore-user-config", "--no-subagents", "--skip-git-repo-check",
           "-s", "read-only", "-m", "gpt-6.3-astra", "--json",
           "-c", 'model_reasoning_effort="low"', "-c", 'web_search="disabled"',
           "-c", "project_doc_max_bytes=0", "-c", 'approval_policy="on-request"',
           "-c", 'approvals_reviewer="auto_review"', "-c", config]
    for feature in ("apps", "plugins", "hooks", "memories", "shell_tool", "browser_use",
                    "computer_use", "unified_exec", "multi_agent", "multi_agent_v2",
                    "image_generation", "image_generation_animation"):
        cmd += ["--disable", feature]
    return cmd + ["-"]


def parse(agent, output):
    if agent == "claude":
        response = json.loads(output)
        if response["is_error"] or response["subtype"] != "success":
            raise ValueError("Claude session failed")
        model, = response["modelUsage"]
        return response["result"], response["usage"]["output_tokens"], model
    events = [json.loads(line) for line in output.splitlines() if line.strip()]
    messages = [e["item"]["text"] for e in events if e["type"] == "item.completed"
                and e["item"]["type"] == "agent_message"]
    if not messages or events[-1]["type"] != "turn.completed":
        raise ValueError("Codex session did not finish")
    return messages[-1], events[-1]["usage"]["output_tokens"], "gpt-6.3-astra"


def session(agent, host, root, request):
    env = {k: os.environ[k] for k in ("USER", "PATH", "HOME", "TMPDIR", "SSH_AUTH_SOCK", "LANG")
           if k in os.environ}
    command_line = command(agent, host, root, request["trial"])
    with tempfile.TemporaryDirectory() as tmp:
        start = time.monotonic()
        result = subprocess.run(command_line, input=request["prompt"], cwd=tmp, env=env,
                                text=True, capture_output=True, timeout=180)
        ms = round((time.monotonic() - start) * 1000)
    if result.returncode:
        raise RuntimeError(f"{agent} exited with status {result.returncode}")
    answer, tokens, model = parse(agent, result.stdout)
    answer = answer.strip()
    # Do not export transcripts, unsolicited prose or tool arguments.
    if not re.fullmatch(r"UNKNOWN|[0-9a-f]{10}( [0-9a-f]{10}){0,2}", answer):
        answer = "OTHER"
    return dict(answer=answer, ms=ms, tokens=tokens, model=model)


def run(agent, host, root, lane):
    if not (re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]*", host)
            and re.fullmatch(r"/[a-zA-Z0-9_./-]+", root)
            and re.fullmatch(r"[a-zA-Z0-9_-]+", lane)):
        raise ValueError("use a simple SSH alias, absolute job path and lane name")
    ssh = ["ssh", "-T", "-o", "BatchMode=yes", "-o", "ForwardAgent=no", host]
    for number in range(1, 31):
        path = f"{root}/{lane}/{number}"
        read = (f"for n in $(seq 1 300); do if test -f {path}.request; then "
                f"test ! -f {path}.reply || exit 3; cat {path}.request; exit; fi; "
                "sleep .2; done; exit 4")
        request = json.loads(subprocess.check_output(ssh + [read], timeout=80))
        if request["trial"] != f"{lane}/{(number - 1) // 10}":
            raise ValueError("invalid trial path")
        write = (f"umask 077; cat > {path}.tmp && mv {path}.tmp {path}.reply")
        try:
            result = session(agent, host, root, request)
        except Exception:
            subprocess.run(ssh + [write], input=b'{"error":true}', timeout=20)
            raise
        subprocess.run(ssh + [write], input=json.dumps(result).encode(), timeout=20, check=True)
        print(agent, lane, number, result["model"], result["ms"], flush=True)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("agent", choices=["claude", "codex"])
    cli.add_argument("host")
    cli.add_argument("root")
    cli.add_argument("lane")
    run(**vars(cli.parse_args()))
