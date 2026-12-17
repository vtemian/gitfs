"""Summarize resident batches. Parallel rows measure aggregate throughput."""
from collections import defaultdict
import csv
from decimal import Decimal as D, ROUND_HALF_UP, getcontext
from pathlib import Path
from statistics import median
import sys

getcontext().rounding = ROUND_HALF_UP
dispatch = sys.argv[1:2] == ["--dispatch"]
folder = "dispatch" if dispatch else "resident"
prefixes = ["dispatch", "dispatch2", "dispatch3", "dispatch4"] if dispatch else ["profile"]
runs = sys.argv[2 if dispatch else 1:] or [
    Path(__file__).resolve().parents[1] / "results" / folder / f"{prefix}{suffix}.csv"
    for prefix in prefixes for suffix in ("", "-reverse")
]
samples = defaultdict(lambda: defaultdict(dict))
for run, path in enumerate(runs):
    wanted = set()
    for case in ("payments", "distinct", "alternating", "many"):
        small = case in ("payments", "distinct")
        readers = ["git", "previous", "path64k", "fd64k", "adaptive"]
        if dispatch:
            readers = ["git", "previous", "default", "single"]
        elif small:
            readers.append("path4k")
        for reader in readers:
            for i in range(37 if small else 11):
                wanted.add((case, reader, i))
    if dispatch:
        wanted.update(("parallel", reader, i) for reader in ("previous", "default", "single")
                      for i in range(19))
    with open(path) as source:
        for row in csv.DictReader(source):
            case, reader, i = row["case"], row["reader"], int(row["round"])
            wanted.remove((case, reader, i))
            count = 2000 if case == "parallel" else 100
            assert int(row["requests"]) == count and int(row["elapsed_ns"]) > 0
            if i:
                samples[case][reader][run, i] = D(row["elapsed_ns"]) / (count * 1000)
    assert not wanted

print("case,reader,pairs,median_us,p95_us,queries_per_s,over_git_pct,vs_previous_pct,wins_vs_previous")
for case, readers in samples.items():
    old, git = readers["previous"], readers.get("git")
    for reader, times in readers.items():
        values = sorted(times.values())
        m = median(values)
        p95 = values[(95 * len(values) - 1) // 100]
        print(case, reader, len(values), f"{m:.3f}", f"{p95:.3f}", round(1000000 / m),
              f"{(m / median(git.values()) - 1) * 100:.2f}" if git else "",
              f"{(m / median(old.values()) - 1) * 100:.2f}",
              sum(times[k] < old[k] for k in old), sep=",")
