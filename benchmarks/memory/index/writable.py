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


def notifications(path, out):
    # One row aggregates both sides of alternating, thread-CPU-timed loops.
    cases = {
        "one_answer": (512, 1, 1), "four_answers": (512, 1, 1),
        "same10": (128, 10, 1), "batch10": (64, 10, 10), "batch100": (16, 100, 100),
    }
    missing = {(case, i) for case in cases for i in range(25)}
    samples = defaultdict(list)
    with path.open(newline="") as stream:
        for i, row in enumerate(csv.DictReader(stream), 2):
            case, r = row["case"], int(row["round"])
            counts = tuple(int(row[k]) for k in ("iterations", "saves", "files"))
            if (case, r) not in missing or counts != cases[case] or None in row:
                raise ValueError(f"{path}:{i} invalid notification trial")
            missing.remove((case, r))
            tracked, control = int(row["track_cpu_ns"]), int(row["control_cpu_ns"])
            if min(tracked, control) <= 0:
                raise ValueError(f"{path}:{i} invalid thread CPU time")
            if r:
                samples[case].append((tracked - control) / counts[0])
    if missing:
        raise ValueError(f"{path} missing {len(missing)} notification trials")
    for case, (_, saves, _) in cases.items():
        values = sorted(samples[case])
        p95 = values[(95 * len(values) - 1) // 100]
        out.writerow([path.stem, case, len(values), f"{median(values):.1f}",
                      f"{p95:.1f}", f"{median(values) / saves:.1f}"])


def summarize(path, pairs, out, selected=None):
    for case, rows in load(path, pairs).items():
        # Validate the entire run before comparing periods of different load.
        if selected is not None:
            rows = [(p, t) for p, t in rows if p in selected]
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
                sum(v > 0 for v in medians), len(medians),
            ])


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("files", nargs="+", type=Path)
    cli.add_argument("--pairs", type=int, default=12)
    mode = cli.add_mutually_exclusive_group()
    mode.add_argument("--notifications", action="store_true", help="read index-cpu --writes output")
    mode.add_argument("--select-pairs", help="report only these comma-separated mount pair IDs")
    args = cli.parse_args()
    if args.pairs < 1:
        cli.error("--pairs must be positive")
    selected = None
    if args.select_pairs is not None:
        try:
            selected = {int(s) for s in args.select_pairs.split(",")}
        except ValueError:
            cli.error("--select-pairs must contain comma-separated integers")
        if min(selected) < 1 or max(selected) > args.pairs:
            cli.error("--select-pairs must be within the run")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    if args.notifications:
        writer.writerow(["run", "case", "rounds", "median_ns", "p95_ns", "median_per_save_ns"])
        for file in args.files:
            notifications(file, writer)
        sys.exit(0)
    writer.writerow([
        "run", "case", "metric", "samples", "median_us", "p95_us",
        "min_pair_median_us", "max_pair_median_us", "positive_pairs", "pairs",
    ])
    for file in args.files:
        summarize(file, args.pairs, writer, selected)
