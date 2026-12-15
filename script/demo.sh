#!/usr/bin/env bash
# Ubuntu 24.04 amd64: sudo script/demo.sh --install
# Use wordpress-debug.sh with a retained checkout for the recovery exercise.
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
--wordpress) ;;
*) echo "Usage: $0 [--install] --wordpress FORK_OWNER [gitfs-demo-NAME]" >&2; exit 2 ;;
esac
mode=${1:-}
[[ $mode = --wordpress || -z $mode ]] || exit 2
run 'gitfs --version'
[[ $(gitfs --version) = 'gitfs 2.0.1' ]]
[[ -n $mode ]] || exit 0

# Push only to a new demo branch on the specified WordPress fork.
owner=${2:?Supply the owner of your WordPress fork}
branch=${3:-gitfs-demo-$(date +%s)}
[[ $owner =~ ^[a-zA-Z0-9-]+$ && $branch =~ ^gitfs-demo[-a-zA-Z0-9]*$ ]]
[[ ${owner,,} != wordpress ]]
command -v tree >/dev/null
export LC_ALL=C.UTF-8
repo="git@github.com:$owner/WordPress.git"
run "git clone -q --single-branch $repo WordPress"
parts=wp-content/themes/twentytwentyfive/parts
[[ -f WordPress/$parts/header.html && ! -e WordPress/$parts/search.html ]]
run "git -C WordPress switch -qc $branch"
run "git -C WordPress push -q -u --force-with-lease=refs/heads/$branch: origin $branch"
snapshot=$(git -C WordPress log -1 --format=%cd --date=format-local:%Y-%m-%d/%H-%M-%S)-$(git -C WordPress rev-parse HEAD | cut -c1-10)
run 'mkdir wp'
run "gitfs $repo wp \\"$'\n'"  -o branch=$branch,repo_path=checkout,fetch_timeout=5 \\"$'\n'"  -o merge_timeout=1,committer_name=GitFS,committer_email=gitfs@example.org"
until_ok test -f wp/current/index.php
run 'git -C checkout rev-list --count HEAD'
run 'ls wp'
run "cd wp/current/$parts"
run 'cat header.html'
cmp header.html "$work/WordPress/$parts/header.html"
run "echo '<!-- wp:search /-->' > search.html"
run "echo '<!-- wp:template-part {\"slug\":\"search\"} /-->' >> header.html"
run 'cat header.html'
run 'cd -'
run 'cd WordPress'
run 'git remote get-url origin'
published() {
    git fetch -q origin "$branch" &&
        git show "FETCH_HEAD:$parts/header.html" | grep -q '"slug":"search"' &&
        git show "FETCH_HEAD:$parts/search.html" | grep -q 'wp:search'
}
for i in {1..30}; do
    if published 2>/dev/null; then break; fi
    sleep 2
done
run "git fetch -q origin $branch"
run 'git log -2 --oneline FETCH_HEAD'
run "git show FETCH_HEAD:$parts/header.html"
git show "FETCH_HEAD:$parts/header.html" | cmp - "../wp/current/$parts/header.html"
git show "FETCH_HEAD:$parts/search.html" | cmp - "../wp/current/$parts/search.html"
run 'cd ../wp'
run 'tree -n -d -L 1 history | sed -n "1,6p;\$p"'
run "tree -n -L 1 history/${snapshot%/*}"
run "cd history/$snapshot"
run 'tree -n -L 1'
run "cd $parts"
run 'tree -n'
run 'cat header.html'
cmp header.html "$work/WordPress/$parts/header.html"
test ! -e search.html
cd "$work/WordPress"
run 'git merge -q --ff-only FETCH_HEAD'
run "cd $parts"
run "echo '<!-- wp:search {\"buttonText\":\"Find posts\"} /-->' > search.html"
run 'git commit -qam "Customize the WordPress search button"'
run "git push -q origin $branch"
cd "$work"
until_ok cmp -s "WordPress/$parts/search.html" "wp/current/$parts/search.html"
run "cat wp/current/$parts/search.html"
run 'fusermount3 -u wp'
! mountpoint -q wp || exit 1
[[ $(git -C WordPress rev-parse HEAD) = $(git -C WordPress ls-remote origin "refs/heads/$branch" | cut -f1) ]]
