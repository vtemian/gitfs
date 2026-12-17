"""Validate the Bastion CPU and end-to-end CLI matrices and summarize them."""
import csv
from collections import defaultdict
from pathlib import Path
from statistics import median
import sys

root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1] / "results/answers"


def sample(files, key, counts, rounds, unit, scale):
    series = defaultdict(list)
    for name in files:
        wanted = {(case, i) for case in counts for i in range(rounds + 1)}
        with (root / f"{name}.csv").open() as stream:
            for row in csv.DictReader(stream):
                case, i = row[key], int(row["round"])
                wanted.remove((case, i))
                cost, requests = int(row[unit]), int(row["requests"])
                assert cost > 0 and requests == counts[case]
                if i:
                    series[case].append(cost / requests / scale)
        assert not wanted, name
    for case in counts:
        seq = sorted(series[case])
        p95 = seq[(95 * len(seq) - 1) // 100]
        print(files[0], case, len(seq), f"{median(seq):.3f}", f"{p95:.3f}", sep=",")


print("series,case,batches,median_ns,p95_ns")
counts = dict(ten=10000, distinct=10000, miss=10000, many=500, broad=520, short=200)
for variant in ["base", "encode", "cache", "reuse", "short", "finder"]:
    sample([f"cpu-{variant}", f"cpu-{variant}-repeat"], "case", counts, 12, "cpu_ns", 1)
    if variant != "finder":
        sample([f"group{i}-{variant}" for i in range(1, 5)], "case", counts, 12, "cpu_ns", 1)
print("series,case,batches,median_us,p95_us")
for case in ["ten", "many"]:
    for variant in ["base", "final"]:
        label = f"cli-{case}-{variant}"
        sample([label, label + "-repeat"], "mode", dict(stream=20, single=20), 24, "elapsed_ns", 1000)
