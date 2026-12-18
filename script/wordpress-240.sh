#!/usr/bin/env bash
# Run as root on Linux with gitfs 2.4.0, Git, FUSE 3, tree and util-linux.
# A private mount namespace isolates the recording from existing checkouts.
set -euo pipefail
export LC_ALL=C.UTF-8 TZ=UTC GIT_TERMINAL_PROMPT=0
unset SENTRY_DSN SSH_AUTH_SOCK GIT_DIR GIT_WORK_TREE XDG_CACHE_HOME
[[ $EUID -eq 0 ]] || { echo "Run with sudo on Linux." >&2; exit 1; }
if [[ ${1:-} != --private ]]; then
    exec unshare -m --propagation private bash "$0" --private
fi
root=$(mktemp -d)
cd "$root"
cleanup() {
    cd "$root"
    if mountpoint -q wp; then umount wp || return 1; fi
    if mountpoint -q /root/.cache/gitfs; then umount /root/.cache/gitfs || return 1; fi
    cd /
    rm -rf -- "$root"
}
mkdir -p -m 700 /root/.cache/gitfs
mkdir -m 700 empty
mount --bind "$root/empty" /root/.cache/gitfs
trap cleanup EXIT
export HOME=/root
TIMEFORMAT='%3R seconds'
run() {
    local cmd=$1 i
    printf '\033[38;5;209m$\033[0m '
    for ((i=0;i<${#cmd};i++)); do
        printf '%s' "${cmd:i:1}"
        sleep .028
    done
    printf '\n'
    eval "$cmd"
    sleep .8
}
run 'gitfs --version'
test "$(gitfs --version)" = 'gitfs 2.4.0'
run 'mkdir wp'
run 'repo=https://github.com/vtemian/WordPress.git'
run 'opts=ro,depth=1,cache=true,search_index=wp-admin/includes'
run 'mount_wp() {
  mount -t fuse.gitfs -o "$opts",branch=gitfs-demo-search \
    "$repo" wp
}'
run 'time mount_wp'
verify() {
    test "$(findmnt -rn -o FSTYPE --mountpoint "$root/wp")" = fuse.gitfs
    test -f wp/current/wp-admin/includes/file.php
    local status
    status=$(gitfs status wp)
    grep -q '^History: shallow$' <<<"$status"
    grep -q '^Checkout: persistent' <<<"$status"
    grep -q '^Last error: none$' <<<"$status"
    cache=$(find empty -mindepth 1 -maxdepth 1 -type d)
    test "$(git -C "$cache" rev-list --count HEAD)" = 1
    test "$(find wp/history -mindepth 2 -maxdepth 2 -type d | wc -l)" = 1
    test "$(git -C "$cache" rev-parse HEAD)" = "$(git ls-remote "$repo" refs/heads/gitfs-demo-search | cut -f1)"
    cmp wp/current/wp-admin/includes/file.php "$cache/wp-admin/includes/file.php"
}
verify
first=$(stat -c '%d:%i' "$cache/.git")
tip=$(git -C "$cache" rev-parse HEAD)
run 'gitfs status wp | awk '\''/^Checkout|^History/ {print $1, $2}'\'''
run 'tree -n -d -L 2 wp/history'
run 'umount wp'
test ! -e wp/current
run 'time mount_wp'
verify
test "$first" = "$(stat -c '%d:%i' "$cache/.git")"
test "$tip" = "$(git -C "$cache" rev-parse HEAD)"
run 'gitfs status wp | grep "^Local"'
run 'cd wp/current/wp-admin/includes'
run 'ls -1 *.php | wc -l'
run "gitfs search . 'function wp_handle_upload('"
run "gitfs search --stdin . <<'END'
function wp_ajax_upload_attachment(
function media_handle_upload(
function wp_read_image_metadata(
END"
run "grep -A3 '^function wp_read_image_metadata' image.php"
for q in wp_handle_upload wp_ajax_upload_attachment media_handle_upload wp_read_image_metadata; do
    expected=$(grep -Fl "function $q(" -- *.php)
    test "$(gitfs search . "function $q(")" = "[\"$expected\"]"
    cmp "$expected" "$root/$cache/wp-admin/includes/$expected"
done
run 'cd ../../../..'
run 'umount wp'
! mountpoint -q wp
