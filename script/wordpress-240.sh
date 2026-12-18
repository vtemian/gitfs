#!/usr/bin/env bash
# Host setup and verification. Only ordinary file tools are copied into the two shells.
# On Ubuntu with GitFS 2.4.0, Git, tree, diffutils, FUSE 3 and util-linux:
# sudo bash script/wordpress-240.sh </dev/null
set -euo pipefail
export LC_ALL=C.UTF-8 TZ=UTC GIT_TERMINAL_PROMPT=0 GIT_PAGER=cat
unset SENTRY_DSN SSH_AUTH_SOCK GIT_DIR GIT_WORK_TREE XDG_CACHE_HOME
[[ $EUID -eq 0 ]] || { echo "Run the host script with sudo on Linux." >&2; exit 1; }
if [[ ${1:-} != --private ]]; then
    exec unshare -m --propagation private bash "$0" --private
fi
scripts=$(cd "$(dirname "$0")" && pwd)
root=$(mktemp -d)
cd "$root"
cleanup() {
    cd "$root"
    for dir in jail/notes jail/history jail/wp notebook wp; do
        if mountpoint -q "$dir"; then umount "$dir" || return 1; fi
    done
    cd /
    rm -rf -- "$root"
}
trap cleanup EXIT
mkdir -p jail/{bin,notes,history,wp,usr/lib/locale} wp notebook
cp -R /usr/lib/locale/C.utf8 jail/usr/lib/locale/
for name in dash bash tree cat ls grep sed diff mkdir wc mv rm tail; do
    binary=$(type -P "$name")
    cp -L "$binary" "jail/bin/$name"
    ldd "$binary" | awk '/=> \// {print $3} $1 ~ /^\// {print $1}'
done | sort -u | while read -r lib; do
    install -D -m 755 "$lib" "jail$lib"
done
test "$(id -u nobody)" = 65534
chmod 755 jail jail/bin jail/notes jail/history jail/wp
repo=https://github.com/vtemian/WordPress.git
branch=gitfs-demo-search
tip=ad42111f180802c05ffee672a1ed335b01e2da23
# The public mount is read-only. Make the independent full copy for notes and history.
git clone -q --bare --no-hardlinks --single-branch -b "$branch" \
    "${GITFS_DEMO_SOURCE:-$repo}" WordPress.git
git -C WordPress.git remote remove origin
git -C WordPress.git branch -m agent-notes
git -C WordPress.git rev-parse --verify "$tip^{commit}" >/dev/null
git -C WordPress.git update-ref refs/heads/agent-notes "$tip"
test "$(git -C WordPress.git rev-parse --is-shallow-repository)" = false
opts=ro,depth=1,allow_other,user=nobody,branch=$branch
for pass in 1 2; do
    mount -t fuse.gitfs -o "$opts",cache_dir="$root/cache" "$repo" wp
    test "$(findmnt -rn -o FSTYPE --mountpoint "$root/wp")" = fuse.gitfs
    test -f wp/current/wp-settings.php
    cache=$(find cache -mindepth 1 -maxdepth 1 -type d)
    test "$(git -C "$cache" rev-parse HEAD)" = "$tip"
    test "$(git -C "$cache" rev-list --count HEAD)" = 1
    if [[ $pass = 1 ]]; then
        inode=$(stat -c '%d:%i' "$cache/.git")
        umount wp
    else
        test "$inode" = "$(stat -c '%d:%i' "$cache/.git")"
    fi
done
mount --bind wp jail/wp
open_notes() {
    mount -t fuse.gitfs -o branch=agent-notes,allow_other,user=nobody,merge_timeout=2 \
        "$root/WordPress.git" notebook
    test -f notebook/current/wp-settings.php
    if [[ ! -d notebook/current/notes ]]; then mkdir notebook/current/notes; fi
    mount --bind notebook/current/notes jail/notes
    mount --bind notebook/history jail/history
}
close_notes() {
    umount jail/history
    umount jail/notes
    umount notebook
    test ! -e notebook/current
}
agent_shell() (
    local shell=(/bin/bash --noprofile --norc -i)
    if [[ ! -t 0 ]]; then
        exec 0< "$scripts/$1"
        shell=(/bin/dash -e)
    fi
    unshare --net env -i PATH=/bin LC_ALL=C.UTF-8 TZ=UTC TERM=dumb \
        HOME=/ PS1='agent$ ' PS2='> ' HISTFILE=/nonexistent \
        /usr/sbin/chroot --userspec=65534:65534 --groups=65534 jail "${shell[@]}"
)
# Poll the disposable remote. No manual flush or commit is needed.
await_push() {
    local path=$1
    for attempt in {1..120}; do
        if git -C WordPress.git show "HEAD:notes/$path" 2>/dev/null | cmp -s - "jail/notes/$path"; then
            return
        fi
        sleep .5
    done
    echo "Timed out waiting for $path" >&2
    return 1
}
verify_list() {
    local commit=$1 year=$2
    git -C WordPress.git ls-tree -d --name-only "$commit:wp-content/themes" |
        sed 's|$|/|' | sort > "$year.expected"
    cmp "$year.expected" "jail/notes/themes/$year"
    git -C WordPress.git show "HEAD:notes/themes/$year" | cmp - "$year.expected"
}
open_notes
agent_shell agent-queries.sh
await_push todo
verify_list befa36c379 2010
verify_list f3ef425b11 2015
handoff=$(git -C WordPress.git rev-parse HEAD)
cp jail/notes/todo expected-todo
close_notes
open_notes
cmp jail/notes/todo expected-todo
test -f jail/notes/themes/2015
agent_shell history-queries.sh
await_push report.txt
verify_list "$tip" 2026
test ! -e jail/notes/todo
test ! -e jail/notes/draft
(cd jail/notes && { echo 'WordPress theme counts'; wc -l themes/* | sed '$d'; }) | cmp - jail/notes/report.txt
close_notes
git -C WordPress.git show "$handoff:notes/todo" | cmp - expected-todo
git -C WordPress.git cat-file -e HEAD:notes/report.txt
for file in todo draft; do
    if git -C WordPress.git cat-file -e "HEAD:notes/$file" 2>/dev/null; then exit 1; fi
done
test -z "$(git -C WordPress.git diff --name-only "$tip" HEAD | grep -v '^notes/' || true)"
umount jail/wp
umount wp
