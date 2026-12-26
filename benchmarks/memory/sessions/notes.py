"""A single, disposable Markdown note served to one CLI session at a time."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time


def git(repo, *args):
    return subprocess.check_output(["git", "-C", repo, *args], text=True, timeout=15)


class Store:
    def __init__(self, path, method):
        self.root = Path(path).resolve()
        self.method = method
        self.remote = self.root / "remote.git"
        self.mount = self.root / "mnt"
        self.checkout = self.root / "checkout"
        parent = self.mount / "current" if method == "gitfs" else self.checkout
        self.file = parent / "memory.md"

    def start(self, seed):
        self.root.mkdir(mode=0o700)
        self.checkout.mkdir()
        if self.method == "markdown":
            self.file.write_text(seed)
            return
        git(self.remote.parent, "init", "-q", "--bare", "-b", "main", self.remote)
        git(self.checkout, "init", "-q", "-b", "main")
        git(self.checkout, "config", "user.name", "Note lab")
        git(self.checkout, "config", "user.email", "lab@example.test")
        (self.checkout / "memory.md").write_text(seed)
        self.commit()
        if self.method == "gitfs":
            self.mount.mkdir()
            opts = ("allow_root=false,branch=main,merge_timeout=1,"
                    f"repo_path={self.root}/cache,committer_name=Lab,"
                    "committer_email=lab@example.test")
            subprocess.run(["gitfs", self.remote, self.mount, "-o", opts],
                           check=True, stdout=subprocess.DEVNULL, timeout=30)
            for _ in range(200):
                if self.file.is_file() and self.file.read_text() == seed:
                    return
                time.sleep(.05)
            raise TimeoutError("GitFS did not expose the seed")

    def close(self):
        if self.method == "gitfs" and self.mount.is_mount():
            subprocess.run(["fusermount3", "-u", self.mount], check=True, timeout=10)

    def commit(self):
        git(self.checkout, "add", "memory.md")
        git(self.checkout, "commit", "-q", "-m", "Save note")
        git(self.checkout, "push", "-q", self.remote, "HEAD:main")

    def previous(self):
        if self.method == "markdown":
            return None
        if git(self.remote, "rev-list", "--count", "main").strip() == "1":
            return None
        if self.method == "git":
            return git(self.checkout, "show", "HEAD^:memory.md")
        sha = git(self.remote, "rev-parse", "main^").strip()
        snapshot, = (self.mount / "history").glob(f"*/*-{sha[:10]}/memory.md")
        return snapshot.read_text()

    def save(self, text):
        """Close the file, then confirm exactly one new revision on the remote."""
        if text == self.file.read_text():
            return None
        versioned = self.method != "markdown"
        if versioned:
            old = git(self.remote, "rev-parse", "main").strip()
        self.file.write_text(text)
        start = time.monotonic()
        if self.file.read_text() != text:
            raise RuntimeError("local readback mismatch")
        if not versioned:
            return None
        if self.method == "git":
            self.commit()
        while git(self.remote, "rev-parse", "main").strip() == old:
            if time.monotonic() - start > 20:
                raise TimeoutError("push not confirmed")
            time.sleep(.02)
        if (git(self.remote, "show", "main:memory.md") != text
                or git(self.remote, "rev-parse", "main^").strip() != old):
            raise RuntimeError("unexpected published note or parent")
        return round((time.monotonic() - start) * 1000, 1)


def tools():
    for name, description in (
        ("read_note", "Read the current memory.md file."),
        ("previous_note", "Read the revision immediately before the current file, if available."),
        ("save_note", "Replace memory.md with the supplied complete Markdown text."),
    ):
        schema = {"type": "object", "properties": {}, "additionalProperties": False}
        if name == "save_note":
            schema.update(properties={"text": {"type": "string", "maxLength": 2048}},
                          required=["text"])
        yield {"name": name, "description": description, "inputSchema": schema}


def dispatch(store, request):
    method = request["method"]
    params = request.get("params", {})
    if method == "initialize":
        return {"protocolVersion": params["protocolVersion"],
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "notes", "version": "1.0"}}
    if method == "tools/list":
        return {"tools": list(tools())}
    if method == "ping":
        return {}
    if method != "tools/call":
        return None

    name = params["name"]
    latency = None
    if name == "read_note":
        text = store.file.read_text()
    elif name == "previous_note":
        text = store.previous()
        if text is None:
            text = "No previous revision available."
    elif name == "save_note":
        value = params.get("arguments", {}).get("text")
        if not isinstance(value, str) or len(value) > 2048 or "\r" in value:
            return {"isError": True, "content": [{"type": "text", "text": "Invalid text"}]}
        latency = store.save(value)
        text = "Saved."
    else:
        return None
    with (store.root / "calls").open("a") as log:
        print(json.dumps([name, latency]), file=log)
    return {"content": [{"type": "text", "text": text}]}


def isolate():
    for key in list(os.environ):
        if key == "GIT_CONFIG" or key.startswith("GIT_CONFIG_"):
            del os.environ[key]
    os.environ.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
                      GIT_TERMINAL_PROMPT="0")
    for key in ("GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE", "SENTRY_DSN"):
        os.environ.pop(key, None)


if __name__ == "__main__":
    isolate()
    root = Path(sys.argv[1])
    store = Store(root, (root / "method").read_text().strip())
    for line in sys.stdin:
        request = json.loads(line)
        if "id" not in request:
            continue
        result = dispatch(store, request)
        response = {"jsonrpc": "2.0", "id": request["id"]}
        if result is None:
            response["error"] = {"code": -32601, "message": "Method not found"}
        else:
            response["result"] = result
        print(json.dumps(response), flush=True)
