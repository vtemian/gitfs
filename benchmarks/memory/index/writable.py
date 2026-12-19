"""Validate the complete writable-index matrix and summarize paired measurements."""
import argparse
import csv
import sys
from collections import defaultdict
from pathlib import Path
from statistics import median

CASES = ("rewrite", "rename", "same10", "batch10", "batch100", "stdin", "single")
COLD = ("cold_ns", "cold_cpu_ns")
TIMES = (
    "off_ns", "on_ns", "first_ns", "repeat_ns", "uncached_ns",
    "off_cpu_ns", "on_cpu_ns", "first_cpu_ns", "uncached_cpu_ns",
)


def load(path, pairs):
    missing = {
        (pair, round_, case)
        for pair in range(1, pairs + 1)
        for round_ in range(21)
        for case in CASES
    }
    series = defaultdict(list)
    with path.open(newline="") as stream:
        for i, row in enumerate(csv.DictReader(stream), 2):
            pair, round_, case = int(row["pair"]), int(row["round"]), row["case"]
            key = pair, round_, case
            if key not in missing or None in row:
                raise ValueError(f"{path}:{i} unexpected or duplicate row {key}")
            missing.remove(key)
            serial = round_ * len(CASES) + CASES.index(case) + 1
            expected = str((serial + pair) % 2 == 0).lower()
            if row["off_first"] != expected:
                raise ValueError(f"{path}:{i} wrong write order")
            if serial == 1:
                cold = {k: int(row[k]) for k in COLD}
                if min(cold.values()) <= 0:
                    raise ValueError(f"{path}:{i} invalid build time")
                series["build"].append((pair, cold))
            elif any(row[k] for k in COLD):
                raise ValueError(f"{path}:{i} repeated build time")
            t = {k: int(row[k]) for k in TIMES}
            if min(t.values()) < 0 or any(t[k] == 0 for k in TIMES if "_cpu" not in k):
                raise ValueError(f"{path}:{i} invalid time")
            if round_:
                # Subtract within a trial, before computing quantiles.
                t["write_delta_ns"] = t["on_ns"] - t["off_ns"]
                t["write_cpu_delta_ns"] = t["on_cpu_ns"] - t["off_cpu_ns"]
                t["refresh_ns"] = t["first_ns"] - t["uncached_ns"]
                t["refresh_cpu_ns"] = t["first_cpu_ns"] - t["uncached_cpu_ns"]
                t["save_and_find_ns"] = t["on_ns"] + t["first_ns"]
                series[case].append((pair, t))
                # All three clients save the same 1 KiB note. Separate the
                # two write orders to expose scheduling and cache effects.
                if case in ("rewrite", "stdin", "single"):
                    writes = {k: v for k, v in t.items() if k.startswith(("off_", "on_", "write_"))}
                    order = "off_first" if expected == "true" else "on_first"
                    series["one_save"].append((pair, writes))
                    series[order].append((pair, writes))
    if missing:
        raise ValueError(f"{path} missing {len(missing)} samples")
    return series


def summarize(path, pairs, out):
    for case, rows in load(path, pairs).items():
        for key in rows[0][1]:
            values = sorted(t[key] for _, t in rows)
            p95 = values[(95 * len(values) - 1) // 100]
            by_pair = defaultdict(list)
            for pair, times in rows:
                by_pair[pair].append(times[key])
            medians = [median(v) for v in by_pair.values()]
            out.writerow([
                path.stem, case, key.removesuffix("_ns"), len(values),
                *(f"{v / 1000:.3f}" for v in (median(values), p95, min(medians), max(medians))),
                sum(v > 0 for v in medians), pairs,
            ])


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("files", nargs="+", type=Path)
    cli.add_argument("--pairs", type=int, default=12)
    args = cli.parse_args()
    if args.pairs < 1:
        cli.error("--pairs must be positive")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow([
        "run", "case", "metric", "samples", "median_us", "p95_us",
        "min_pair_median_us", "max_pair_median_us", "positive_pairs", "pairs",
    ])
    for file in args.files:
        summarize(file, args.pairs, writer)
