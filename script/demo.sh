#!/usr/bin/env bash
# Ubuntu 24.04 amd64: sudo script/demo.sh --install
# Otherwise use an installed GitFS 2.0.1. Pass --debug for the failure exercise.
# GitHub: script/demo.sh [--install] --wordpress FORK_OWNER [gitfs-demo-NAME]
set -euo pipefail
export LC_ALL=C TZ=UTC GIT_PAGER=cat GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=Editor GIT_AUTHOR_EMAIL=editor@example.org
export GIT_COMMITTER_NAME=Editor GIT_COMMITTER_EMAIL=editor@example.org
unset SENTRY_DSN GIT_DIR GIT_WORK_TREE
if [[ -n ${GITFS_DEMO_WORK:-} ]]; then
    [[ $GITFS_DEMO_WORK = /* ]]
    mkdir -m 700 -- "$GITFS_DEMO_WORK"
    work=$GITFS_DEMO_WORK
else
    work=$(mktemp -d)
fi
cd "$work"
cleanup() {
    cd "$work"
    if mountpoint -q wp; then fusermount3 -u wp || return; fi
    if mountpoint -q drive; then fusermount3 -u drive || return; fi
    if [[ -n ${pid:-} ]]; then wait "$pid" || true; fi
    if [[ -s debug.log && -n ${DEBUG_LOG:-} ]]; then cp debug.log "$DEBUG_LOG"; fi
    cd /
    if [[ -z ${GITFS_DEMO_WORK:-} ]]; then rm -rf -- "$work"; fi
}
trap cleanup EXIT
# Echo each command at reading speed, then run that exact command.
run() {
    printf '\033[36m$\033[0m '
    local i
    for ((i=0;i<${#1};i++)); do
        printf '%s' "${1:i:1}"
        sleep "${KEY_DELAY:-0.026}"
    done
    printf '\n'
    eval "$1"
    sleep 0.45
}
until_ok() {
    for ((attempt=0;attempt<400;attempt++)); do
        if "$@" 2>/dev/null; then return; fi
        sleep 0.05
    done
    echo "Timed out waiting for $*" >&2
    return 1
}
remote_has() { [[ $(git -C "$work/origin.git" show "main:$1") == "$2" ]]; }
case "${1:-}" in
--install)
    [[ $EUID = 0 && $(dpkg --print-architecture) = amd64 ]]
    grep -q '^VERSION_ID="24.04"' /etc/os-release
    release=https://github.com/vtemian/gitfs-builder/releases/download/v2.0.1-ppa77
    run 'curl -fsSL "$release/gitfs_2.0.1-1.ppa77.ubuntu24.04_amd64.deb" -o gitfs.deb'
    echo '874cbdce91a41c7f81ff2460bc027047fd2cdbad591c05f4835df1045a350667  gitfs.deb' > SHA256SUMS
    run 'sha256sum -c SHA256SUMS'
    export NEEDRESTART_SUSPEND=1 DEBIAN_FRONTEND=noninteractive
    echo 'Dpkg::Use-Pty "false"; quiet "1";' >apt.conf
    export APT_CONFIG="$work/apt.conf"
    run 'apt-get install -y --reinstall ./gitfs.deb'
    shift
    ;;
--debug|--wordpress|'') ;;
*) exit 2 ;;
esac
mode=${1:-}
[[ $mode = --wordpress || $mode = --debug || -z $mode ]] || exit 2
run 'gitfs --version'
[[ $(gitfs --version) = 'gitfs 2.0.1' ]]
if [[ $mode = --wordpress ]]; then
    # Push only to a new demo branch on the specified WordPress fork.
    owner=${2:?Supply the owner of your WordPress fork}
    branch=${3:-gitfs-demo-$(date +%s)}
    [[ $owner =~ ^[a-zA-Z0-9-]+$ && $branch =~ ^gitfs-demo[-a-zA-Z0-9]*$ ]]
    [[ ${owner,,} != wordpress ]]
    command -v tree >/dev/null
    export LC_ALL=C.UTF-8
    repo="git@github.com:$owner/WordPress.git"
    run "git clone -q --depth=1 $repo peer"
    [[ -d peer/wp-includes && ! -e peer/notes.md && ! -e peer/version.txt ]]
    run "git -C peer switch -qc $branch"
    run 'echo "First draft" > peer/notes.md'
    run 'git -C peer add notes.md && git -C peer commit -qm "Start notes"'
    run "git -C peer push -q -u --force-with-lease=refs/heads/$branch: origin $branch"
    snapshot=$(git -C peer log -1 --format=%cd --date=format-local:%Y-%m-%d/%H-%M-%S)-$(git -C peer rev-parse HEAD | cut -c1-10)
    run 'mkdir wp'
    run "gitfs $repo wp \\"$'\n'"  -o branch=$branch,repo_path=checkout,fetch_timeout=5 \\"$'\n'"  -o merge_timeout=1,committer_name=GitFS,committer_email=gitfs@example.org"
    until_ok test -f wp/current/index.php
    run 'cd wp && ls'
    run 'head -n 5 current/index.php'
    cmp current/index.php ../peer/index.php
    run 'cat current/notes.md'
    run 'echo "Ready to ship" > current/notes.md'
    run 'echo "v2.0.1" > current/version.txt'
    published() {
        git -C ../peer fetch -q origin "$branch" &&
            [[ $(git -C ../peer show FETCH_HEAD:version.txt) = v2.0.1 ]]
    }
    for i in {1..30}; do
        if published 2>/dev/null; then break; fi
        sleep 2
    done
    [[ $(git -C ../peer show FETCH_HEAD:version.txt) = v2.0.1 ]]
    run "git -C ../peer fetch -q origin $branch"
    run 'git -C ../peer log --oneline -3 FETCH_HEAD'
    run 'git -C ../peer show FETCH_HEAD:notes.md'
    [[ $(git -C ../peer show FETCH_HEAD:notes.md) = 'Ready to ship' ]]
    run 'tree -n -d -L 1 history | sed -n "1,6p;\$p"'
    run "tree -n -L 1 history/${snapshot%/*}"
    run "tree -n -L 1 history/$snapshot"
    cmp "history/$snapshot/index.php" current/index.php
    run "cat history/$snapshot/notes.md"
    [[ $(cat "history/$snapshot/notes.md") = 'First draft' ]]
    run 'cd .. && git -C peer merge -q --ff-only FETCH_HEAD'
    run 'echo "Reviewed" > peer/notes.md'
    run 'git -C peer commit -qam "Review notes"'
    run "git -C peer push -q origin $branch"
    until_ok grep -qx Reviewed wp/current/notes.md
    run 'cat wp/current/notes.md'
    run 'fusermount3 -u wp'
    ! mountpoint -q wp || exit 1
    [[ $(git -C peer rev-parse HEAD) = $(git -C peer ls-remote origin "refs/heads/$branch" | cut -f1) ]]
    exit 0
fi
run 'git init -q -b main peer'
run 'echo "First draft" > peer/notes.md'
run 'git -C peer add notes.md && git -C peer commit -qm "Start notes"'
run 'git clone -q --bare peer origin.git'
git -C peer remote add origin "$work/origin.git"
first=$(git -C peer rev-parse --short=10 HEAD)
run 'mkdir drive'
if [[ ${1:-} = --debug ]]; then
    run 'gitfs origin.git drive -o debug=true,log=-,merge_timeout=2,fetch_timeout=10 >debug.log 2>&1 &'
    pid=$!
    until_ok test -f drive/current/notes.md
    # Hold a writable descriptor until both sides have diverged.
    run 'exec 3>drive/current/notes.md && echo "Local" >&3'
    run 'echo "Peer" >peer/notes.md && echo "Incoming" >peer/peer.txt'
    run 'git -C peer add . && git -C peer commit -qm "Peer change"'
    run 'git -C peer push -q origin main'
    run 'echo "Parallel" >drive/current/local.txt & echo "Delete me" >drive/current/temp.txt & wait $!; exec 3>&-'
    until_ok remote_has notes.md Local
    run 'git -C origin.git log --graph --oneline -4'
    [[ $(git -C origin.git rev-list -1 --parents main | wc -w) = 3 ]]
    run 'cat drive/current/{notes.md,peer.txt,local.txt}'
    remote_has peer.txt Incoming && remote_has local.txt Parallel || exit 1
    run 'mv drive/current/local.txt drive/current/renamed.txt'
    run 'rm drive/current/temp.txt'
    until_ok remote_has renamed.txt Parallel
    run 'git -C origin.git ls-tree --name-only main'
    [[ $(git -C origin.git ls-tree --name-only main) = $'notes.md\npeer.txt\nrenamed.txt' ]]
    run 'mv origin.git offline.git'
    run 'echo "Saved offline" >drive/current/recovery.txt'
    until_ok grep -q 'Sync failed' debug.log
    run 'grep "Sync failed" debug.log | tail -1'
    run 'mv offline.git origin.git'
    until_ok remote_has recovery.txt 'Saved offline'
    run 'git -C origin.git show main:recovery.txt'
else
    run 'gitfs origin.git drive -o merge_timeout=1,fetch_timeout=1'
    until_ok test -f drive/current/notes.md
    run 'cd drive && ls'
    run 'cat current/notes.md'
    run 'echo "Ready to ship" > current/notes.md'
    run 'echo "v2.0.1" > current/version.txt'
    until_ok remote_has version.txt v2.0.1
    remote_has notes.md 'Ready to ship'
    run 'git -C ../origin.git log --oneline -3'
    run 'git -C ../origin.git show main:notes.md'
    run 'ls history/*/'
    run "cat history/*/*-$first/notes.md"
    [[ $(cat history/*/*-"$first"/notes.md) = 'First draft' ]]
    run 'cd .. && git -C peer pull -q --ff-only origin main'
    run 'echo "Reviewed" > peer/notes.md'
    run 'git -C peer commit -qam "Review notes"'
    run 'git -C peer push -q origin main'
    until_ok grep -qx Reviewed drive/current/notes.md
    run 'cat drive/current/notes.md'
fi
run 'fusermount3 -u drive'
if [[ -n ${pid:-} ]]; then wait "$pid"; unset pid; fi
! mountpoint -q drive || exit 1
git -C origin.git fsck --strict
