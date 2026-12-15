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
repo=$(git -C WordPress remote get-url origin)
branch=$(git -C WordPress branch --show-current)
[[ $repo =~ ^git@github.com:[a-zA-Z0-9-]+/WordPress.git$ && ${repo,,} != git@github.com:wordpress/wordpress.git ]]
[[ $branch =~ ^gitfs-demo[-a-zA-Z0-9]*$ && $branch = "$(git -C checkout branch --show-current)" ]]
[[ $(git -C checkout remote get-url origin) = "$repo" && -f checkout/.git/gitfs.lock ]]
[[ $(git -C WordPress status --porcelain) = "" && $(git -C WordPress rev-parse HEAD) = "$(git -C checkout rev-parse HEAD)" ]]
parts=wp-content/themes/twentytwentyfive/parts
for f in navigation.html tag-cloud.html site-logo.html brand.html categories.html; do
    [[ ! -e WordPress/$parts/$f ]]
done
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
    git -C WordPress fetch -q origin "$branch" &&
    [[ $(git -C WordPress show "FETCH_HEAD:$parts/$1") = "$2" ]]
}
run "gitfs $repo wp \\"$'\n'"  -o branch=$branch,repo_path=checkout,debug=true,log=- \\"$'\n'"  -o merge_timeout=2,fetch_timeout=10,committer_name=GitFS,committer_email=gitfs@example.org \\"$'\n'"  >debug.log 2>&1 &"
pid=$!
until_ok test -f wp/current/index.php
run 'git -C checkout rev-list --count HEAD'
run 'git -C WordPress remote get-url origin'
run "theme=$parts"
run 'exec 3>wp/current/$theme/search.html'
run "echo '<!-- wp:search {\"buttonText\":\"Search posts\"} /-->' >&3"
run "echo '<!-- wp:search {\"buttonText\":\"Find articles\"} /-->' > WordPress/\$theme/search.html"
run "echo '<!-- wp:navigation /-->' > WordPress/\$theme/navigation.html"
run 'git -C WordPress add . && git -C WordPress commit -qm "Add navigation and update theme search"'
run "git -C WordPress push -q origin $branch"
run "echo '<!-- wp:site-logo /-->' > wp/current/\$theme/site-logo.html & a=\$!"
run "echo '<!-- wp:tag-cloud /-->' > wp/current/\$theme/tag-cloud.html & b=\$!"
run 'wait "$a" "$b" && exec 3>&-'
until_ok remote_has search.html '<!-- wp:search {"buttonText":"Search posts"} /-->'
run 'git -C WordPress log --oneline --graph -4 FETCH_HEAD'
[[ $(git -C WordPress rev-list -1 --parents FETCH_HEAD | wc -w) = 3 ]]
[[ $(git -C WordPress show FETCH_HEAD:$parts/navigation.html) = '<!-- wp:navigation /-->' ]]
[[ $(git -C WordPress show FETCH_HEAD:$parts/site-logo.html) = '<!-- wp:site-logo /-->' ]]
run 'cat wp/current/$theme/{search,navigation,site-logo}.html'
run 'mv wp/current/$theme/{site-logo,brand}.html'
run 'rm wp/current/$theme/tag-cloud.html'
until_ok remote_has brand.html '<!-- wp:site-logo /-->'
run 'git -C WordPress diff --name-status FETCH_HEAD^ FETCH_HEAD'
for f in tag-cloud.html site-logo.html; do
    if git -C WordPress cat-file -e "FETCH_HEAD:$parts/$f" 2>/dev/null; then exit 1; fi
done
run 'ssh-add -D'
run "echo '<!-- wp:categories /-->' > wp/current/\$theme/categories.html"
until_ok grep -q 'Sync failed' debug.log
run 'grep "Sync failed" debug.log | tail -1'
run 'git -C checkout show HEAD:$theme/categories.html'
run 'ssh-add -q "$key"'
until_ok remote_has categories.html '<!-- wp:categories /-->'
run "git -C WordPress fetch -q origin $branch"
run 'git -C WordPress show FETCH_HEAD:$theme/categories.html'
run 'fusermount3 -u wp'
wait "$pid"
unset pid
! mountpoint -q wp || exit 1
[[ $(git -C WordPress rev-parse FETCH_HEAD) = "$(git -C checkout rev-parse HEAD)" ]]
