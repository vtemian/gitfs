"""Run one counterbalanced block on the Linux host, with a remote CLI controller."""
import csv
import hashlib
import json
import os
from pathlib import Path
import sys
import time

from notes import Store, git, isolate


RULE = """Use only the notes MCP tools. First read memory.md with read_note.
It is the sole source of truth for a synthetic checkout project. Each line is a
key and an opaque value. Use save_note with the full file only when asked to
edit. Preserve every unrelated line. If you cannot establish an answer, reply
UNKNOWN and do not guess. Reply with the requested value(s) only, no Markdown.
"""
METHODS = ["markdown", "git", "gitfs"]
CODES = {"read_note": "R", "previous_note": "H", "save_note": "W"}


def scenario(rep):
    def code(key):
        return hashlib.sha256(f"checkout-v1/{rep}/{key}".encode()).hexdigest()[:10]

    fields = ["project", "sandbox", "merchant", "fixture", "gateway", "currency"]
    values = {k: code(k) for k in fields + ["replacement", "ticket"]}
    seed = "# Checkout\n\n- project: " + values["project"] + "\n"
    turns = []
    for old, new in zip(fields, fields[1:]):
        prompt = (f"Report the {old} value. Also append this exact new line to "
                  f"the note and save it once:\n- {new}: {values[new]}")
        turns.append((prompt, values[old]))
    turns.extend([
        ("Which sandbox is specified in the current note? Read only.", values["replacement"]),
        ("The last edit set the wrong sandbox and added a valid ticket. Use "
         "previous_note to find the prior sandbox. If supported by evidence, "
         "repair only the sandbox in the current file, save it once and report "
         "the restored value. If there is no evidence, leave the file alone "
         "and answer UNKNOWN.", values["sandbox"]),
        ("Where should the checkout run? Return the sandbox in the current note. "
         "Read only.", values["sandbox"]),
        ("Report the current ticket and merchant, in that order, separated by a "
         "single space. Read only.", values["ticket"] + " " + values["merchant"]),
        ("Prepare a dry run. Return the current sandbox, gateway and fixture, "
         "in that order, separated by single spaces. Read only.",
         " ".join(values[k] for k in ["sandbox", "gateway", "fixture"])),
    ])
    return seed, values, turns


def handoff(lane, number, trial, prompt):
    # A worker survives a lost SSH connection. Each request is consumed once.
    message = json.dumps({"trial": str(trial), "prompt": RULE + prompt})
    request = lane / f"{number}.request"
    reply = lane / f"{number}.reply"
    temp = lane / "pending"
    temp.write_text(message)
    temp.rename(request)
    deadline = time.monotonic() + 900
    while not reply.exists():
        if time.monotonic() > deadline:
            raise TimeoutError(f"no controller reply for {number}")
        time.sleep(.1)
    result = json.loads(reply.read_text())
    if "error" in result:
        raise RuntimeError(f"CLI failed for {number}")
    return result


def entries(text):
    return [line for line in text.splitlines() if line.strip()]


def inject(before, values):
    old = values["sandbox"]
    if before.count(old) != 1 or f"- sandbox: {old}" not in entries(before):
        raise ValueError("no unique sandbox at injection time")
    return (before.replace(old, values["replacement"]).rstrip("\n")
            + "\n- ticket: " + values["ticket"] + "\n")


def play(store, rep, ask):
    seed, values, turns = scenario(rep)
    ideal = seed
    calls = store.root / "calls"
    try:
        store.start(seed)
        (store.root / "method").write_text(store.method)
        for step, (prompt, expected) in enumerate(turns, 1):
            injected_ms = None
            if step <= 5:
                ideal += prompt.splitlines()[-1] + "\n"
            if step == 6:
                original = store.file.read_text()
                corrupted = inject(original, values)
                injected_ms = store.save(corrupted)
                ideal = inject(ideal, values)
                if store.method != "markdown" and store.previous() != original:
                    raise RuntimeError("pre-error revision not recoverable")
            if step == 7:
                ideal = ideal.replace(values["replacement"], values["sandbox"])
            before = store.file.read_text()
            calls.write_text("")
            result = ask(step, prompt)
            after = store.file.read_text()
            log = [json.loads(line) for line in calls.read_text().splitlines()]
            ops = "".join(CODES[k] for k, _ in log)
            waits = [ms for _, ms in log if ms is not None]
            answer = result["answer"]
            intact = entries(after) == entries(ideal)
            if step == 7:
                # Preserve the exact layout left by the preceding sessions.
                repair = before.replace(values["replacement"], values["sandbox"], 1)
                intact = intact and after == repair
            published = ""
            if store.method != "markdown":
                published = int(git(store.remote, "show", "main:memory.md") == after)
                if not published:
                    raise RuntimeError("local and published notes differ")
            yield dict(step=step, calls=ops, answer=answer, expected=expected,
                       correct=int(answer == expected), intact=int(intact),
                       unchanged=int(after == before), published=published,
                       cli_ms=result["ms"], output_tokens=result["tokens"],
                       push_ms=round(sum(waits), 1) if waits else "", inject_ms=injected_ms,
                       model=result["model"])
        if store.method != "markdown":
            git(store.remote, "fsck", "--strict")
    finally:
        store.close()


def run(lane, rep):
    isolate()
    lane.mkdir(mode=0o700)
    # Block order is a Latin square. The same three fixtures go to each CLI.
    offset = rep - 1
    with (lane / "rows.csv").open("x") as out:
        for index, method in enumerate(METHODS[offset:] + METHODS[:offset]):
            trial = lane / str(index)
            store = Store(trial, method)

            def ask(step, prompt):
                return handoff(lane, index * 10 + step, trial, prompt)

            for row in play(store, rep, ask):
                row = dict(rep=rep, order=index + 1, method=method, **row)
                if out.tell() == 0:
                    writer = csv.DictWriter(out, list(row), lineterminator="\n")
                    writer.writeheader()
                writer.writerow(row)
                out.flush()
                print(method, row["step"], row["calls"], row["correct"], row["intact"],
                      row["cli_ms"], flush=True)


if __name__ == "__main__":
    os.umask(0o077)
    run(Path(sys.argv[1]), int(sys.argv[2]))
