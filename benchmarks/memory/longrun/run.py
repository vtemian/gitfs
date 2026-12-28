"""Run the long-running agent memory suite and write one CSV row per measurement."""
import argparse
import csv
import json
import os
from pathlib import Path
import platform
import signal
import subprocess
import sys
import tempfile
import time

from scenarios import FIELDS, SCENARIOS, Context
from stores import FAMILY, METHODS, isolate


def version(*command):
    try:
        return subprocess.run(command, capture_output=True, text=True, timeout=20).stdout.strip()
    except OSError:
        return ""


def count(text):
    value = int(text)
    if value < 1:
        raise argparse.ArgumentTypeError("must be at least 1")
    return value


def seconds(text):
    value = float(text)
    if value <= 0:
        raise argparse.ArgumentTypeError("must be greater than 0")
    return value


def interrupt(*_):
    raise KeyboardInterrupt


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--out", type=Path, required=True, help="new directory for the results")
    cli.add_argument("--label", default="", help="host description stored with the results")
    cli.add_argument("--revision", default="", help="suite commit stored with the results")
    cli.add_argument("--work", type=Path, help="parent of the disposable repositories")
    cli.add_argument("--gitfs", default="gitfs", help="GitFS executable")
    cli.add_argument("--methods", nargs="+", default=METHODS, choices=METHODS)
    cli.add_argument("--scenarios", nargs="+", default=list(SCENARIOS), choices=list(SCENARIOS))
    cli.add_argument("--reps", type=count, default=3)
    cli.add_argument("--quiet", type=seconds, default=1.0,
                     help="seconds without edits before the batching stores commit")
    cli.add_argument("--fetch", type=seconds, default=2.0,
                     help="seconds between polls of the remote by the resident stores")
    cli.add_argument("--saves", type=count, default=15, help="sequential saves to time")
    cli.add_argument("--ops", type=count, default=24, help="saves per concurrent agent")
    cli.add_argument("--retry-stale", action="store_true",
                     help="retry concurrent shared line edits on ESTALE, re-reading the note")
    cli.add_argument("--think", type=seconds, nargs=2, default=(.4, 2.0),
                     help="shortest and longest pause between an agent's saves")
    cli.add_argument("--fleets", type=count, nargs="+", default=[2, 8])
    cli.add_argument("--depths", type=count, nargs="+", default=[40, 400])
    cli.add_argument("--idle", type=seconds, default=15.0, help="seconds of idle CPU sampling")
    cli.add_argument("--no-kill", action="store_true",
                     help="skip the cases that kill a sync process")
    cli.add_argument("--keep", action="store_true", help="keep every disposable repository")
    options = cli.parse_args()

    isolate()
    os.umask(0o077)
    # A terminated run unwinds like an interrupted one, so its stores are stopped.
    signal.signal(signal.SIGTERM, interrupt)
    options.out.mkdir(parents=True)
    work = Path(tempfile.mkdtemp(prefix="memory-longrun-", dir=options.work))
    environment = dict(
        label=options.label, revision=options.revision, system=platform.system(),
        release=platform.release(), machine=platform.machine(), cpus=os.cpu_count(),
        python=platform.python_version(), git=version("git", "--version"),
        gitfs=version(options.gitfs, "--version") if any(
            FAMILY[m] == "gitfs" for m in options.methods) else "",
        started=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        load_at_start=os.getloadavg()[0],
        options={k: (str(v) if isinstance(v, Path) else v) for k, v in vars(options).items()
                 if k not in ("out", "work", "label", "revision", "keep", "gitfs")})
    rows = []
    try:
        with (options.out / "results.csv").open("x", newline="") as out:
            writer = csv.DictWriter(out, FIELDS, lineterminator="\n")
            writer.writeheader()
            for rep in range(1, options.reps + 1):
                # Rotate the order so no store always runs first or last.
                shift = (rep - 1) % len(options.methods)
                for name in options.scenarios:
                    for method in options.methods[shift:] + options.methods[:shift]:
                        started = time.monotonic()
                        context = Context(work, method, rep, rows, options)
                        context.scenario = name
                        SCENARIOS[name](context)
                        writer.writerows(rows)
                        out.flush()
                        failed = sum(r["kind"] == "check" and r["value"] == 0 for r in rows)
                        print(f"rep {rep} {name:<11} {method:<10} {len(rows):>4} rows "
                              f"{failed:>2} failed checks {time.monotonic() - started:6.1f} s",
                              flush=True)
                        rows.clear()
    finally:
        # An interrupted run still reports the repositories it leaves behind.
        leftovers = sorted(p.name for p in work.iterdir())
        if leftovers and not options.keep:
            print(f"kept for inspection in {work}: {' '.join(leftovers)}", file=sys.stderr)
        elif not options.keep:
            work.rmdir()

    environment["finished"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    environment["load_at_finish"] = os.getloadavg()[0]
    (options.out / "environment.json").write_text(json.dumps(environment, indent=2) + "\n")


if __name__ == "__main__":
    main()
