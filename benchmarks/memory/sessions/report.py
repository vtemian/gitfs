"""Collect the six worker CSVs, or print a summary of one combined CSV."""
import argparse
import csv
import math
from pathlib import Path
from statistics import median
import sys

from study import METHODS, scenario


AGENTS = ("claude", "codex")
REPS = range(1, 4)


def collect(root):
    for agent in AGENTS:
        for rep in REPS:
            lane = f"{agent}{rep}"
            if (root / f"{lane}.status").read_text().strip() != "0":
                raise ValueError(f"worker failed for {lane}")
            with (root / lane / "rows.csv").open(newline="") as src:
                for row in csv.DictReader(src):
                    if int(row["rep"]) != rep or "agent" in row:
                        raise ValueError(f"wrong lane for {lane}")
                    yield dict(agent=agent, **row)


def validate(rows):
    seen = set()
    for r in rows:
        agent, method = r["agent"], r["method"]
        rep, step = int(r["rep"]), int(r["step"])
        key = agent, method, rep, step
        order = (METHODS.index(method) - rep + 1) % len(METHODS) + 1
        if (key in seen or rep not in REPS or agent not in AGENTS or not 1 <= step <= 10
                or int(r["order"]) != order):
            raise ValueError(f"duplicate or invalid session {key}")
        seen.add(key)
        expected = scenario(rep)[2][step - 1][1]
        if expected != r["expected"] or r["correct"] != str(int(r["answer"] == expected)):
            raise ValueError(f"inconsistent scoring for {key}")
        calls = r["calls"]
        if (any(r[k] not in ("0", "1") for k in ("intact", "unchanged"))
                or not isinstance(calls, str) or set(calls) - set("RHW")):
            raise ValueError(f"invalid tool or file record for {key}")
        changed = r["unchanged"] == "0"
        if changed and "W" not in calls:
            raise ValueError(f"change without a save for {key}")
        if step == 7 and not changed and r["intact"] == "1":
            raise ValueError(f"repair without a change for {key}")
        # A no-op save needs no push. Multiple writes can cancel each other.
        if ((r["push_ms"] and (method == "markdown" or "W" not in calls))
                or (method != "markdown" and changed and not r["push_ms"])
                or bool(r["inject_ms"]) != (step == 6 and method != "markdown")):
            raise ValueError(f"inconsistent publication timing for {key}")
        for field in ("push_ms", "inject_ms"):
            if r[field] and (not math.isfinite(float(r[field])) or float(r[field]) < 0):
                raise ValueError(f"invalid timing for {key}")
        if r["published"] != ("" if method == "markdown" else "1"):
            raise ValueError(f"missing remote verification for {key}")
    if len(seen) != len(AGENTS) * len(METHODS) * len(REPS) * 10:
        raise ValueError("incomplete study")


def summary(rows):
    def passing(r):
        return r["correct"] == r["intact"] == "1"

    repairs = [r for r in rows if r["step"] == "7"]
    saves = [float(r["push_ms"]) for r in rows if r["push_ms"]]
    result = dict(
        initial=sum(passing(r) and r["calls"] == "RW" for r in rows if int(r["step"]) <= 5),
        repaired=sum(passing(r) and r["calls"] == "RHW" and r["unchanged"] == "0"
                     for r in repairs),
        abstained=sum(r["answer"] == "UNKNOWN" and r["unchanged"] == "1" for r in repairs),
    )
    for step in (6, 8, 9, 10):
        # The control in session 9 can pass despite an unrepaired sandbox.
        result[f"read{step}"] = sum(r["correct"] == r["unchanged"] == "1"
                                    for r in rows if int(r["step"]) == step)
    result.update(repair_cli_ms=median(int(r["cli_ms"]) for r in repairs),
                  repair_tokens=median(int(r["output_tokens"]) for r in repairs),
                  save_calls=sum(r["calls"].count("W") for r in rows),
                  timed_sessions=len(saves), median_push_ms=median(saves) if saves else "")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--collect", type=Path, help="directory with the six workers' outputs")
    parser.add_argument("--csv", type=Path, default=Path(__file__).with_name("results.csv"))
    args = parser.parse_args()
    if args.collect:
        rows = list(collect(args.collect))
    else:
        with args.csv.open(newline="") as src:
            rows = list(csv.DictReader(src))
    validate(rows)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    if args.collect:
        fields = list(rows[0])
        writer.writerow(fields)
        for row in rows:
            writer.writerow([row[k] for k in fields])
        return
    writer.writerow(["agent", "method", *summary(rows)])
    for agent in AGENTS:
        for method in METHODS:
            group = [r for r in rows if (r["agent"], r["method"]) == (agent, method)]
            writer.writerow([agent, method, *summary(group).values()])


if __name__ == "__main__":
    main()
