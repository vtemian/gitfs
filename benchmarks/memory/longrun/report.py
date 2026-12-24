"""Validate result CSVs from run.py and print every check and metric as Markdown tables."""
import argparse
import csv
import math
from pathlib import Path
from statistics import median
import sys

from scenarios import FIELDS, SCENARIOS
from stores import METHODS


def load(path):
    with Path(path).open(newline="") as source:
        reader = csv.DictReader(source)
        if reader.fieldnames != FIELDS:
            raise ValueError(f"{path}: unexpected columns")
        return list(reader)


def validate(rows, reps=None):
    """Reject malformed rows, and cases without a completion record."""
    if not rows:
        raise ValueError("no measurements")
    finished = {}
    for number, row in enumerate(rows, 2):
        where = f"row {number}"
        if row["scenario"] not in SCENARIOS or row["method"] not in METHODS:
            raise ValueError(f"{where}: unknown scenario or store")
        if not row["rep"].isdigit() or int(row["rep"]) < 1:
            raise ValueError(f"{where}: invalid repetition")
        if row["kind"] == "check":
            if row["value"] not in ("", "0", "1") or row["unit"] != "bool":
                raise ValueError(f"{where}: a check is 0, 1 or blank")
        elif row["kind"] == "metric":
            if not math.isfinite(float(row["value"])) or float(row["value"]) < 0:
                raise ValueError(f"{where}: invalid measurement")
        else:
            raise ValueError(f"{where}: unknown kind")
        key = row["scenario"], row["case"], row["method"], row["rep"]
        finished.setdefault(key, 0)
        if row["kind"] == "check" and row["name"] == "completed":
            if row["value"] == "":
                raise ValueError(f"{where}: a completion record is 0 or 1")
            finished[key] += 1
    wrong = [key for key, count in finished.items() if count != 1]
    if wrong:
        raise ValueError(f"no single completion record for {wrong[0]}")
    if reps is not None:
        for scenario, case, method, _ in list(finished):
            have = {key[3] for key in finished if key[:3] == (scenario, case, method)}
            if have != {str(r) for r in range(1, reps + 1)}:
                raise ValueError(f"{scenario}/{case}/{method} has repetitions {sorted(have)}")


def number(value):
    if value == int(value):
        return f"{int(value):,}"
    if value >= 100:
        return f"{value:,.0f}"
    if value >= 10:
        return f"{value:.1f}"
    return f"{value:.2f}".rstrip("0").rstrip(".") if value else "0"


def tables(rows):
    methods = [m for m in METHODS if any(r["method"] == m for r in rows)]
    groups = {}
    for row in rows:
        groups.setdefault((row["scenario"], row["case"], row["kind"], row["name"], row["unit"]),
                          {}).setdefault(row["method"], []).append(row["value"])
    checks, metrics = [], []
    cases = list(dict.fromkeys((r["scenario"], r["case"]) for r in rows))
    ordered = sorted(groups.items(), key=lambda item: (
        list(SCENARIOS).index(item[0][0]), cases.index(item[0][:2])))
    for (scenario, case, kind, name, unit), cells in ordered:
        line = [f"{scenario}/{case}", name]
        for method in methods:
            values = cells.get(method)
            if not values:
                line.append("")
            elif kind == "check":
                scored = [v for v in values if v != ""]
                line.append(f"{scored.count('1')}/{len(scored)}" if scored else "n/a")
            else:
                data = [float(v) for v in values]
                text = number(median(data))
                if min(data) != max(data):
                    text += f" ({number(min(data))}–{number(max(data))})"
                line.append(text)
        if kind == "check":
            checks.append(line)
        else:
            metrics.append(line + [unit, str(max(len(v) for v in cells.values()))])
    return methods, checks, metrics


def render(title, header, lines):
    print(f"## {title}\n")
    print("| " + " | ".join(header) + " |")
    print("|---|---|" + "---:|" * (len(header) - 2))
    for line in lines:
        print("| " + " | ".join(line) + " |")
    print()


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("csv", type=Path, nargs="+")
    cli.add_argument("--reps", type=int, help="require exactly this many repetitions per case")
    cli.add_argument("--scenario", choices=list(SCENARIOS), help="print one scenario")
    options = cli.parse_args()
    rows = []
    for path in options.csv:
        part = load(path)
        validate(part, options.reps)
        rows += part
    if options.scenario:
        rows = [r for r in rows if r["scenario"] == options.scenario]
    methods, checks, metrics = tables(rows)
    render("Checks passed", ["Case", "Check", *methods], checks)
    render("Measurements, median (min–max)", ["Case", "Metric", *methods, "Unit", "Samples"],
           metrics)
    failed = [r for r in rows if r["kind"] == "check" and r["value"] == "0"]
    print(f"{len(rows)} rows, {len(failed)} failed checks", file=sys.stderr)


if __name__ == "__main__":
    main()
