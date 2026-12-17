"""Summarize six paired boots. Each kernel's unit of comparison is one boot."""
import csv
from decimal import Decimal as D
from statistics import median
import sys

with open(sys.argv[1]) as source:
    rows = list(csv.DictReader(source))
assert len(rows) == 6 * 2 * 49 * 3
metrics = ("open_ms", "close_ms", "files_ms", "scan_ms")
boots = {}
for pair in range(1, 7):
    for kernel in ("stock", "trial"):
        data = [r for r in rows if r["pair"] == str(pair) and r["kernel"] == kernel]
        assert len(data) == 147
        assert {(r["reader"], int(r["round"])) for r in data} == {
            (reader, n) for reader in ("git", "before", "after") for n in range(49)
        }
        assert all(r["bytes"] == "1024000" and r["hits"] == "10" for r in data)
        for engine in ("git", "fuse"):
            sample = [r for r in data if r["round"] != "0"
                      and (r["reader"] == "git") == (engine == "git")]
            for metric in metrics:
                boots[pair, kernel, engine, metric] = median(D(r[metric]) for r in sample)

for engine in ("git", "fuse"):
    for metric in metrics:
        a, b = ([boots[i, k, engine, metric] for i in range(1, 7)]
                for k in ("stock", "trial"))
        print(engine, metric, median(a), median(b), "wins", sum(y < x for x, y in zip(a, b)),
              "change %", round((median(b) / median(a) - 1) * 100, 2))
