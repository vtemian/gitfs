"""Summarize resident batches. One observation is the mean of 100 queries."""
from collections import defaultdict
import csv
from decimal import Decimal as D, ROUND_HALF_UP, getcontext
from pathlib import Path
from statistics import median
import sys

getcontext().rounding = ROUND_HALF_UP
runs = sys.argv[1:] or [
    Path(__file__).resolve().parents[1] / "results/resident" / name
    for name in ("profile.csv", "profile-reverse.csv")
]
samples = defaultdict(lambda: defaultdict(dict))
for run, path in enumerate(runs):
    wanted = set()
    for case in ("payments", "distinct", "alternating", "many"):
        small = case in ("payments", "distinct")
        readers = ["git", "previous", "path64k", "fd64k", "adaptive"]
        if small:
            readers.append("path4k")
        for reader in readers:
            for i in range(37 if small else 11):
                wanted.add((case, reader, i))
    with open(path) as source:
        for row in csv.DictReader(source):
            case, reader, i = row["case"], row["reader"], int(row["round"])
            wanted.remove((case, reader, i))
            assert int(row["requests"]) == 100 and int(row["elapsed_ns"]) > 0
            if i:
                samples[case][reader][run, i] = D(row["elapsed_ns"]) / 100000
    assert not wanted

print("case,reader,pairs,median_us,p95_us,queries_per_s,over_git_pct,vs_previous_pct,wins_vs_previous")
for case, readers in samples.items():
    old, git = readers["previous"], readers["git"]
    for reader, times in readers.items():
        values = sorted(times.values())
        m = median(values)
        p95 = values[(95 * len(values) - 1) // 100]
        print(case, reader, len(values), f"{m:.3f}", f"{p95:.3f}", round(1000000 / m),
              f"{(m / median(git.values()) - 1) * 100:.2f}",
              f"{(m / median(old.values()) - 1) * 100:.2f}",
              sum(times[k] < old[k] for k in old), sep=",")
