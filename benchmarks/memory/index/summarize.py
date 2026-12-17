"""Validate the paired-index CSVs and print pooled medians and nearest-rank p95."""
import csv
from collections import defaultdict
from decimal import Decimal as D, ROUND_HALF_UP, getcontext
from pathlib import Path
from statistics import median
import sys

getcontext().rounding = ROUND_HALF_UP
samples = defaultdict(lambda: {"git": {}, "gitfs": {}})
counts = {"payments": 10, "miss": 0, "single": 1, "short": 20, "many": 990}
runs = sys.argv[1:] or [
    Path(__file__).resolve().parents[1] / "results/paired-index" / name
    for name in ("paired.csv", "reverse.csv")
]
for run, path in enumerate(runs):
    with open(path) as source:
        rows = list(csv.DictReader(source))
    rounds = {"warm": 48, "resident": 24, "fresh": 12, "edit": 12,
              "edit-repeat": 12, "rename": 12, "rename-repeat": 12}
    wanted = {(phase, q, i, engine) for phase, n in rounds.items()
              for q in (counts if phase == "warm" else ["payments"])
              for i in range(n + 1) for engine in ("git", "gitfs")}
    for row in rows:
        phase, q, i, e = row["phase"], row["query"], int(row["round"]), row["engine"]
        wanted.remove((phase, q, i, e))
        hits = 11 if phase.startswith(("edit", "rename")) else counts[q]
        assert int(row["hits"]) == hits
        assert bool(row["sync_ms"]) == (phase in ("edit", "rename"))
        assert bool(row["rss_delta_kib"]) == (phase == "fresh")
        if not i:
            continue
        time = D(row["ms"])
        samples[phase, q][e][run, i] = time
        if row["sync_ms"]:
            sync = D(row["sync_ms"])
            samples[phase + "-sync", q][e][run, i] = sync
            samples[phase + "-total", q][e][run, i] = time + sync
        if row["rss_delta_kib"]:
            samples["rss", q][e][run, i] = D(row["rss_delta_kib"])
    assert not wanted

print("phase,query,unit,pairs,git_median,git_p95,gitfs_median,gitfs_p95,gitfs_lower")
for (phase, q), pair in samples.items():
    plain, fuse = pair["git"], pair["gitfs"]
    assert plain.keys() == fuse.keys()
    unit = {"resident": "us", "rss": "KiB"}.get(phase, "ms")
    stats = []
    for group in (plain, fuse):
        values = sorted(n * (1000 if unit == "us" else 1) for n in group.values())
        stats.extend((median(values), values[(95 * len(values) - 1) // 100]))
    print(phase, q, unit, len(plain), *(f"{v:.3f}" for v in stats),
          sum(fuse[k] < plain[k] for k in plain), sep=",")
