"""Reuse a successful PR build only for the exact tree it tested."""

import json
import os
import subprocess


def api(path):
    endpoint = f"repos/{os.environ['GITHUB_REPOSITORY']}/{path}"
    return json.loads(subprocess.check_output(["gh", "api", endpoint], timeout=15))


def verified_run(get, before, commit, tree):
    for pr in get(f"commits/{commit}/pulls"):
        if not (pr["merged_at"] and pr["merge_commit_sha"] == commit
                and pr["base"]["ref"] == "main" and pr["base"]["sha"] == before):
            continue

        # A run's pull_requests list can be empty after merge. Look up the
        # latest PR run by source SHA, then match the tested merge tree.
        head = pr["head"]["sha"]
        runs = get(f"actions/workflows/ci.yml/runs?event=pull_request&head_sha={head}&per_page=1")
        if not runs["workflow_runs"]:
            continue
        run = runs["workflow_runs"][0]
        if run["conclusion"] != "success":
            continue

        # A docs-only run also succeeds, but only the Rust matrix uploads
        # these artifacts. Read their metadata without downloading PR files.
        prefix = f"gitfs-pr-{pr['number']}-{tree}-"
        artifacts = get(f"actions/runs/{run['id']}/artifacts")
        if any(not a["expired"] and a["name"].startswith(prefix) for a in artifacts["artifacts"]):
            return run["id"]
    return None


def main():
    try:
        tree = subprocess.check_output(["git", "rev-parse", "HEAD^{tree}"], text=True).strip()
        run = verified_run(api, os.environ["BEFORE"], os.environ["GITHUB_SHA"], tree)
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as error:
        print(f"Could not verify PR CI ({type(error).__name__}). Running full CI.")
        return
    if run is None:
        print("No matching successful PR build. Running full CI.")
        return
    print(f"Reusing PR CI run {run} for tree {tree}.")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print("verified=true", file=output)


if __name__ == "__main__":
    main()
