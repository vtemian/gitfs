#!/usr/bin/env bash
# Host setup and verification. Only ordinary file tools are copied into the two shells.
# On Ubuntu with GitFS 2.4.0, Git, tree, diffutils, FUSE 3 and util-linux:
# sudo bash script/linux/demo.sh </dev/null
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
    for dir in jail/history/handoff jail/notes notebook jail/linux/* mounts/*; do
        if mountpoint -q "$dir"; then umount "$dir" || return 1; fi
    done
    cd /
    rm -rf -- "$root"
}
trap cleanup EXIT
mkdir -p jail/{bin,notes,history/handoff,linux,usr/lib/locale} notebook mounts
cp -R /usr/lib/locale/C.utf8 jail/usr/lib/locale/
for name in dash bash tree cat ls grep sed diff mkdir wc mv rm cut sort find; do
    binary=$(type -P "$name")
    cp -L "$binary" "jail/bin/$name"
    ldd "$binary" | awk '/=> \// {print $3} $1 ~ /^\// {print $1}'
done | sort -u | while read -r lib; do
    install -D -m 755 "$lib" "jail$lib"
done
test "$(id -u nobody)" = 65534
repo=https://github.com/torvalds/linux.git
versions=(6.0 6.1 6.12 6.18)
commits=(
    4fe89d07dcc2804c8b562f6c7896a45643d34b2f
    830b3c68c1fb1e9176028d02ef86f3cf76aa2476
    adc218676eef25575469234709c2d87185ca223a
    7d0a66e4bb9081d75c82ec4957c50034cb0ea449
)
git init -q --bare linux.git
refs=()
for v in "${versions[@]}"; do refs+=("refs/tags/v$v:refs/tags/v$v"); done
git -C linux.git fetch -q --depth=1 --no-tags "${GITFS_DEMO_SOURCE:-$repo}" "${refs[@]}"
for i in "${!versions[@]}"; do
    v=${versions[i]}
    test "$(git -C linux.git rev-parse "v$v^{commit}")" = "${commits[i]}"
    git -C linux.git branch "release-$v" "${commits[i]}"
done
git -C linux.git branch notes v6.18
git -C linux.git symbolic-ref HEAD refs/heads/notes
opts=allow_other,user=nobody,lfs_enabled=false
for v in "${versions[@]}"; do
    mkdir "mounts/$v" "jail/linux/$v"
    mount -t fuse.gitfs -o "$opts,ro,branch=release-$v" "$root/linux.git" "mounts/$v"
    test "$(findmnt -rn -o FSTYPE --mountpoint "$root/mounts/$v")" = fuse.gitfs
    mount --bind "mounts/$v/current" "jail/linux/$v"
    git -C linux.git show "v$v:Makefile" | cmp - "jail/linux/$v/Makefile"
done
open_notes() {
    mount -t fuse.gitfs -o "$opts,branch=notes,merge_timeout=2" "$root/linux.git" notebook
    test -f notebook/current/Makefile
    if [[ ! -d notebook/current/notes ]]; then mkdir notebook/current/notes; fi
    mount --bind notebook/current/notes jail/notes
}
close_notes() {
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
    for _ in {1..120}; do
        if git -C linux.git show "HEAD:notes/$path" 2>/dev/null | cmp -s - "jail/notes/$path"; then
            return
        fi
        sleep .5
    done
    echo "Timed out waiting for $path" >&2
    return 1
}
verify_list() {
    local v=$1
    git -C linux.git ls-tree -r --name-only "v$v" drivers | sed -n '/\.rs$/p' | sort > expected
    cmp expected "jail/notes/drivers/$v"
    git -C linux.git show "HEAD:notes/drivers/$v" | cmp - expected
}
open_notes
agent_shell first.sh
await_push todo
verify_list 6.1
verify_list 6.12
handoff=$(git -C linux.git rev-parse HEAD)
cp jail/notes/todo expected-todo
close_notes
open_notes
cmp jail/notes/todo expected-todo
mount --bind notebook/history/*/*-"${handoff:0:10}"/notes jail/history/handoff
cmp jail/history/handoff/todo expected-todo
agent_shell second.sh
await_push report.txt
for v in 6.1 6.12 6.18; do verify_list "$v"; done
(cd jail/notes && { echo 'Rust files under drivers/'; wc -l drivers/* | sed '$d'; }) | cmp - jail/notes/report.txt
cmp jail/history/handoff/todo expected-todo
umount jail/history/handoff
close_notes
git -C linux.git show "$handoff:notes/todo" | cmp - expected-todo
git -C linux.git cat-file -e HEAD:notes/report.txt
for file in todo draft old new; do
    if git -C linux.git cat-file -e "HEAD:notes/$file" 2>/dev/null; then exit 1; fi
done
git -C linux.git diff --exit-code v6.18 HEAD -- . ":!notes/"
