#!/usr/bin/env bash
# Run as root on Linux with gitfs 2.4.0, Git, FUSE 3, tree and util-linux.
# The read-only tool shell runs as nobody with no external network, credentials
# or Git checkout. Run this script interactively or supply commands on stdin.
# Use the recorded commands from the included agent-queries.sh with bash.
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
    if mountpoint -q jail/src; then umount jail/src || return 1; fi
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
# Stage only the tool binaries and their dynamic libraries in the private root.
mkdir -p jail/{bin,src}
for name in bash gitfs id ls grep sed cut head wc; do
    binary=$(type -P "$name")
    cp -L "$binary" "jail/bin/$name"
    ldd "$binary" | awk '/=> \// {print $3} $1 ~ /^\// {print $1}'
done | sort -u | while read -r lib; do
    install -D -m 755 "$lib" "jail$lib"
done
test "$(id -u nobody)" = 65534
chmod 755 jail jail/bin jail/src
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
run 'opts=ro,depth=1,cache=true,allow_other,user=nobody'
run 'opts=$opts,search_index=wp-admin/includes'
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
run 'mount --bind wp/current/wp-admin/includes jail/src'
# Verify the view against the independent checkout before launching the agent.
for q in wp_handle_upload wp_ajax_upload_attachment media_handle_upload wp_read_image_metadata; do
    expected=$(cd "$cache/wp-admin/includes" && grep -Fl "function $q(" -- *.php)
    test "$(gitfs search jail/src "function $q(")" = "[\"$expected\"]"
    cmp "jail/src/$expected" "$cache/wp-admin/includes/$expected"
done
# Only the shell and tools run in the namespace. The model stays outside.
agent_shell() {
    local interactive=()
    if [[ -t 0 ]]; then interactive=(-i); fi
    unshare --net env -i PATH=/usr/sbin:/usr/bin:/bin LC_ALL=C TERM=dumb \
        HOME=/ PS1='agent$ ' PS2='> ' HISTFILE=/nonexistent \
        chroot --userspec=65534:65534 --groups=65534 jail \
        /bin/bash --noprofile --norc "${interactive[@]}"
}
run 'agent_shell'
run 'umount jail/src'
run 'umount wp'
test ! -e wp/current
