#!/usr/bin/env bash
# Run as root on Linux with gitfs 2.4.0, Git, FUSE 3, tree and util-linux.
# The tool shell runs as nobody with no external network, credentials
# or Git checkout. Run interactively or redirect stdin from /dev/null for replay.
# For a noninteractive replay use the two command files in script/.
# GITFS_DEMO_SOURCE can name a verified full local WordPress clone.
set -euo pipefail
export GIT_PAGER=cat LC_ALL=C.UTF-8 TZ=UTC GIT_TERMINAL_PROMPT=0
unset SENTRY_DSN SSH_AUTH_SOCK GIT_DIR GIT_WORK_TREE XDG_CACHE_HOME
[[ $EUID -eq 0 ]] || { echo "Run with sudo on Linux." >&2; exit 1; }
if [[ ${1:-} != --private ]]; then
    exec unshare -m --propagation private bash "$0" --private
fi
scripts=$(cd "$(dirname "$0")" && pwd)
root=$(mktemp -d)
cd "$root"
cleanup() {
    cd "$root"
    for dir in jail/history jail/notes notebook; do
        if mountpoint -q "$dir"; then umount "$dir" || return 1; fi
    done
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
mkdir -p jail/{bin,src,notes,history}
for name in bash cat gitfs id ls grep sed cut head wc; do
    binary=$(type -P "$name")
    cp -L "$binary" "jail/bin/$name"
    ldd "$binary" | awk '/=> \// {print $3} $1 ~ /^\// {print $1}'
done | sort -u | while read -r lib; do
    install -D -m 755 "$lib" "jail$lib"
done
test "$(id -u nobody)" = 65534
chmod 755 jail jail/bin jail/src jail/history jail/notes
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

# Make an independent bare copy. All writes stay in this temporary repository.
source=${GITFS_DEMO_SOURCE:-"$repo"}
git clone -q --bare --no-hardlinks --single-branch -b gitfs-demo-search "$source" WordPress.git
test "$(git -C WordPress.git rev-parse HEAD)" = "$tip"
test "$(git -C WordPress.git rev-parse --is-shallow-repository)" = false
git -C WordPress.git remote remove origin
git -C WordPress.git branch -m agent-notes
mkdir notebook
journal() {
    mount -t fuse.gitfs -o branch=agent-notes,user=nobody,allow_other,merge_timeout=2 \
        "$PWD/WordPress.git" notebook
    test -f notebook/current/wp-admin/includes/file.php
}
journal
mkdir notebook/current/notes
mount --bind notebook/current/notes jail/notes
# Only the shell and tools run in the namespace. The model stays outside.
agent_shell() (
    local interactive=()
    if [[ -t 0 ]]; then interactive=(-i); fi
    if [[ ! -t 0 ]]; then
        exec 0< "$scripts/$session"
    fi
    unshare --net env -i PATH=/usr/sbin:/usr/bin:/bin LC_ALL=C TERM=dumb \
        HOME=/ PS1='agent$ ' PS2='> ' HISTFILE=/nonexistent \
        chroot --userspec=65534:65534 --groups=65534 jail \
        /bin/bash --noprofile --norc "${interactive[@]}"
)

session=agent-queries.sh
run 'agent_shell'
test -s notebook/current/notes/upload.md
run 'gitfs sync --wait notebook'
run 'git -C WordPress.git log -1 --oneline -- notes/upload.md'
git -C WordPress.git show HEAD:notes/upload.md | cmp - notebook/current/notes/upload.md
first_note=$(git -C WordPress.git rev-parse HEAD)
test "$first_note" != "$tip"
umount jail/notes
umount jail/src
run 'umount wp'
run 'umount notebook'

# A new checkout and tool shell have only the committed note and historical snapshots.
run 'journal'
mount --bind notebook/current/notes jail/notes
run 'mount --bind notebook/history jail/history'
test -f jail/notes/upload.md
git -C WordPress.git show HEAD:notes/upload.md | cmp - jail/notes/upload.md
session=history-queries.sh
run 'agent_shell'
run 'gitfs sync --wait notebook'
run 'git -C WordPress.git log -2 --oneline -- notes/upload.md'
run 'git -C WordPress.git show HEAD:notes/upload.md'
git -C WordPress.git show HEAD:notes/upload.md | cmp - jail/notes/upload.md
test "$(git -C WordPress.git rev-parse HEAD^)" = "$first_note"
git -C WordPress.git diff --name-only "$tip" HEAD
test "$(git -C WordPress.git diff --name-only "$tip" HEAD | grep -v '^notes/\.keep$')" = notes/upload.md
test "$(git -C WordPress.git log -1 --abbrev=10 --format=%h -Spre_move_uploaded_file -- wp-admin/includes/file.php)" = d5e3ea444d
grep -q 'd5e3ea444d' jail/notes/upload.md
umount jail/history
umount jail/notes
run 'umount notebook'
test ! -e notebook/current
