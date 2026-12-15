#!/usr/bin/env bash
# Continue a successful --wordpress run saved with GITFS_DEMO_WORK.
# Usage: script/wordpress-debug.sh /absolute/path/to/ssh_key
set -euo pipefail
export LC_ALL=C.UTF-8 TZ=UTC GIT_PAGER=cat GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=Editor GIT_AUTHOR_EMAIL=editor@example.org
export GIT_COMMITTER_NAME=Editor GIT_COMMITTER_EMAIL=editor@example.org
unset SENTRY_DSN GIT_DIR GIT_WORK_TREE
key=$(realpath "$1")
cd "${GITFS_DEMO_WORK:?Set this to the saved WordPress demo directory}"
repo=$(git -C peer remote get-url origin)
branch=$(git -C peer branch --show-current)
[[ $repo =~ ^git@github.com:[a-zA-Z0-9-]+/WordPress.git$ && ${repo,,} != git@github.com:wordpress/wordpress.git ]]
[[ $branch =~ ^gitfs-demo[-a-zA-Z0-9]*$ && $branch = "$(git -C checkout branch --show-current)" ]]
[[ $(git -C checkout remote get-url origin) = "$repo" && -f checkout/.git/gitfs.lock ]]
[[ $(git -C peer status --porcelain) = "" && $(git -C peer rev-parse HEAD) = "$(git -C checkout rev-parse HEAD)" ]]
for f in parallel.txt peer.txt temp.txt renamed.txt recovery.txt; do [[ ! -e peer/$f ]]; done
! mountpoint -q wp || exit 1
# Only this temporary agent is disconnected during the recovery exercise.
eval "$(ssh-agent -s)" >/dev/null
cleanup() {
    if mountpoint -q wp; then fusermount3 -u wp || return; fi
    if [[ -n ${pid:-} ]]; then wait "$pid" || true; fi
    ssh-agent -k >/dev/null
}
trap cleanup EXIT
ssh-add -q "$key"
run() {
    printf '\033[36m$\033[0m '
    local i
    for ((i=0;i<${#1};i++)); do
        printf '%s' "${1:i:1}"
        sleep 0.021
    done
    printf '\n'
    eval "$1"
    sleep 0.45
}
until_ok() {
    for ((i=0;i<120;i++)); do
        if "$@" 2>/dev/null; then return; fi
        sleep 0.5
    done
    echo "Timed out waiting for $*" >&2
    return 1
}
remote_has() {
    git -C peer fetch -q origin "$branch" &&
    [[ $(git -C peer show "FETCH_HEAD:$1") = "$2" ]]
}
run "gitfs $repo wp \\"$'\n'"  -o branch=$branch,repo_path=checkout,debug=true,log=- \\"$'\n'"  -o merge_timeout=2,fetch_timeout=10,committer_name=GitFS,committer_email=gitfs@example.org \\"$'\n'"  >debug.log 2>&1 &"
pid=$!
until_ok test -f wp/current/index.php
run 'git -C checkout rev-list --count HEAD'
run 'exec 3>wp/current/notes.md && echo "Local" >&3'
run 'echo "Peer" >peer/notes.md && echo "Incoming" >peer/peer.txt'
run 'git -C peer add . && git -C peer commit -qm "Peer change"'
run "git -C peer push -q origin $branch"
run 'echo "Parallel" >wp/current/parallel.txt & a=$!; echo "Temporary" >wp/current/temp.txt & b=$!'
run 'wait "$a" "$b" && exec 3>&-'
until_ok remote_has notes.md Local
run 'git -C peer log --oneline --graph -4 FETCH_HEAD'
[[ $(git -C peer rev-list -1 --parents FETCH_HEAD | wc -w) = 3 ]]
[[ $(git -C peer show FETCH_HEAD:peer.txt) = Incoming ]]
[[ $(git -C peer show FETCH_HEAD:parallel.txt) = Parallel ]]
run 'cat wp/current/{notes.md,peer.txt,parallel.txt}'
run 'mv wp/current/parallel.txt wp/current/renamed.txt'
run 'rm wp/current/temp.txt'
until_ok remote_has renamed.txt Parallel
run 'git -C peer diff --name-status HEAD FETCH_HEAD'
for f in temp.txt parallel.txt; do
    if git -C peer cat-file -e "FETCH_HEAD:$f" 2>/dev/null; then exit 1; fi
done
run 'ssh-add -D'
run 'echo "Saved offline" > wp/current/recovery.txt'
until_ok grep -q 'Sync failed' debug.log
run 'grep "Sync failed" debug.log | tail -1'
run 'git -C checkout show HEAD:recovery.txt'
run 'ssh-add -q "$key"'
until_ok remote_has recovery.txt 'Saved offline'
run "git -C peer fetch -q origin $branch"
run 'git -C peer show FETCH_HEAD:recovery.txt'
run 'fusermount3 -u wp'
wait "$pid"
unset pid
! mountpoint -q wp || exit 1
[[ $(git -C peer rev-parse FETCH_HEAD) = "$(git -C checkout rev-parse HEAD)" ]]
