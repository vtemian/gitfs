#!/bin/sh
# A dedicated memory checkout on main. Run one loop per checkout.
set -eu
cd "$2"
tick() {
    case "$1" in
        writer)
            git add -A -- memory || return 1
            if ! git diff --cached --quiet; then
                git commit -qm "Save agent memory" || return 1
            fi
            # Retry a previous unpushed commit even when no files changed.
            if [ "$(git rev-parse HEAD)" != "$(git rev-parse origin/main)" ]; then
                git push -q origin HEAD:main || return 1
            fi
            ;;
        reader) git pull -q --ff-only origin main || return 1 ;;
        *) exit 2 ;;
    esac
}
# The runner can also request one checkpoint instead of polling.
if [ "${3:-}" = once ]; then
    tick "$1"
    exit
fi
while sleep "${INTERVAL:-1}"; do
    tick "$1" || echo "Memory sync failed, retrying next tick" >&2
done
