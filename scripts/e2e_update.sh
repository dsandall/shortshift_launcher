#!/usr/bin/env bash
# End-to-end test of `shortshift update`, rollback and `shortshift uninstall`, as a student
# would run them, without touching this machine's own Docker or home:
#
#   - a throwaway Docker daemon (docker:dind) holds every image, so nothing on the host's
#     daemon is loaded, retagged or removed;
#   - a scratch HOME holds the install (~/.shortshift, ~/.local/bin, shell rc files);
#   - a local release site (python http.server) serves two launcher versions built from this
#     checkout: OLD_VERSION with the pins in OLD_PINS, NEW_VERSION with modules/images.toml,
#     plus every image tarball either names.
#
# Steps: install.sh installs OLD_VERSION; `install openxc7`; `update --check`; `update`
# (to NEW_VERSION: the toolchain moves to the new pins, the old images and downloads go);
# `update --version OLD_VERSION` (rollback); `uninstall --yes` (nothing of shortshift left).
#
#   scripts/e2e_update.sh WORK OLD_PINS TARBALL_DIR...
#
# WORK: an empty scratch folder (a few GB: the dind volume lives in docker, the rest here).
# OLD_PINS: an images.toml from an earlier commit (`git show <rev>:modules/images.toml`).
# TARBALL_DIR: folders holding the *.tar.zst files both pin sets name (amd64).
# Needs: docker (to run dind), cargo with the x86_64-unknown-linux-musl target, python3.
set -euo pipefail

WORK=$(realpath -m "$1"); OLD_PINS=$(realpath "$2"); shift 2
SRC=$(cd "$(dirname "$0")/.." && pwd)
OLD_VERSION=${OLD_VERSION:-0.1.0}
NEW_VERSION=${NEW_VERSION:-0.1.1}
# free ports unless given, so two runs on one machine do not collide
free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }
PORT=${PORT:-$(free_port)}
DPORT=${DPORT:-$(free_port)}
DIND=ss-e2e-dind-$$
TARGET=x86_64-unknown-linux-musl
REL=$WORK/rel H=$WORK/home
mkdir -p "$REL" "$H"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$WORK/target}

pass=0 fail=0
check() {  # check "what was verified" command...
  local what=$1; shift
  if "$@" >/dev/null 2>&1; then echo "PASS  $what"; pass=$((pass + 1))
  else echo "FAIL  $what"; fail=$((fail + 1)); fi
}
step() { printf '\n=== %s\n' "$*"; }

cleanup() {
  [ -n "${HTTP_PID:-}" ] && kill "$HTTP_PID" 2>/dev/null || true
  # the host's daemon, not the throwaway one DOCKER_HOST points at
  env -u DOCKER_HOST docker rm -f "$DIND" >/dev/null 2>&1 || true
  env -u DOCKER_HOST docker volume rm "$DIND" >/dev/null 2>&1 || true
}
trap cleanup EXIT

# ---- two launcher versions -----------------------------------------------------------------
release() {  # release VERSION PINS
  local v=$1 pins=$2 w=$WORK/src-$1 name=shortshift-$TARGET
  rm -rf "$w" && mkdir -p "$w"
  (cd "$SRC" && tar --exclude=./target --exclude=./.git -cf - .) | tar -xf - -C "$w"
  sed -i "0,/^version = .*/s//version = \"$v\"/" "$w/crates/launcher_cli/Cargo.toml"
  cp "$pins" "$w/modules/images.toml"
  (cd "$w" && cargo build -q -p shortshift --target $TARGET)
  mkdir -p "$REL/v$v/$name"
  cp "$CARGO_TARGET_DIR/$TARGET/debug/shortshift" "$REL/v$v/$name/"
  (cd "$REL/v$v" && tar -czf "$name.tar.gz" "$name" && rm -r "$name" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
  cp "$pins" "$REL/v$v/images.toml"
  rm -rf "$w"
}
step "building $OLD_VERSION (old pins) and $NEW_VERSION (this checkout's pins)"
release "$OLD_VERSION" "$OLD_PINS"
release "$NEW_VERSION" "$SRC/modules/images.toml"
mkdir -p "$REL/latest" && echo "$NEW_VERSION" > "$REL/latest/VERSION"
for d in "$@"; do for f in "$d"/*.tar.zst; do ln -sf "$(realpath "$f")" "$REL/"; done; done
python3 -m http.server --bind 127.0.0.1 "$PORT" --directory "$REL" >"$WORK/http.log" 2>&1 &
HTTP_PID=$!

step "throwaway Docker daemon"
docker run -d --privileged --name "$DIND" -p "127.0.0.1:$DPORT:2375" -e DOCKER_TLS_CERTDIR= \
  -v "$DIND:/var/lib/docker" docker:29-dind >/dev/null
export DOCKER_HOST=tcp://127.0.0.1:$DPORT
for _ in $(seq 60); do docker info >/dev/null 2>&1 && break; sleep 1; done
docker info --format 'dind {{.ServerVersion}} ({{.Driver}})'

# ---- the student's machine: scratch HOME, release URL, isolated daemon -----------------------
# install.sh adds ~/.local/bin to PATH in the rc files only when it is not on PATH yet;
# temporary files (update's download) stay in WORK too
case "$H" in "$WORK"/*) ;; *) echo "scratch HOME $H is not inside $WORK" >&2; exit 1 ;; esac
mkdir -p "$WORK/tmp"
export HOME=$H SHELL=/bin/bash PATH=/usr/local/bin:/usr/bin:/bin TMPDIR=$WORK/tmp
export SHORTSHIFT_RELEASE_URL=http://127.0.0.1:$PORT
touch "$H/.bashrc"
mkdir -p "$H/.config/fish"
ss_images() { docker image ls --format '{{.Repository}}:{{.Tag}}' | sort; }
has_image() { ss_images | grep -qx "$1"; }
not() { ! "$@"; }
pinref() { python3 -c 'import sys,tomllib; print(tomllib.load(open(sys.argv[1],"rb"))[sys.argv[2]]["ref"])' "$1" "$2"; }
OLD_BASE=$(pinref "$OLD_PINS" base) NEW_BASE=$(pinref "$SRC/modules/images.toml" base)
OLD_OXC=$(pinref "$OLD_PINS" openxc7) NEW_OXC=$(pinref "$SRC/modules/images.toml" openxc7)
pinfile() { python3 -c 'import sys,tomllib; print(tomllib.load(open(sys.argv[1],"rb"))[sys.argv[2]]["tarball"]["amd64"]["file"])' "$1" "$2"; }
OLD_BASE_FILE=$(pinfile "$OLD_PINS" base) NEW_BASE_FILE=$(pinfile "$SRC/modules/images.toml" base)
echo "old pins: $OLD_BASE $OLD_OXC"; echo "new pins: $NEW_BASE $NEW_OXC"

step "install.sh installs $OLD_VERSION"
SHORTSHIFT_VERSION=v$OLD_VERSION SHORTSHIFT_NO_DOCKER=1 sh "$SRC/packaging/install.sh" </dev/null | tail -n 5
export PATH=$H/.local/bin:$PATH
check "shortshift --version says $OLD_VERSION" sh -c "shortshift --version | grep -qx 'shortshift $OLD_VERSION'"
# install.sh links `ss` only when no other command owns the name (iproute2's ss on Linux)
SS_LINK=""; [ -L "$H/.local/bin/ss" ] && SS_LINK=1
echo "ss link made by install.sh: ${SS_LINK:-no (another ss is on PATH)}"
[ -n "$SS_LINK" ] && check "the ss link runs it" sh -c "ss --version | grep -qx 'shortshift $OLD_VERSION'"
check "install.sh put its PATH line in .bashrc" grep -q 'added by the shortshift installer' "$H/.bashrc"

step "install openxc7 at the old pins"
shortshift install openxc7 | tail -n 3
check "docker has $OLD_BASE" has_image "$OLD_BASE"
check "docker has $OLD_OXC" has_image "$OLD_OXC"
check "the chipdb package recorded its tarball (xc7a50t.from)" sh -c "ls $H/.shortshift/chipdb/*/xc7a50t.from"
shortshift doctor | grep -E 'shortshift doctor|up to date' || true
check "doctor: up to date" sh -c "shortshift doctor | grep -q 'matches this launcher'"

step "update --check"
shortshift update --check | tee "$WORK/check.txt"
check "--check names the new version" grep -q "update the launcher to $NEW_VERSION" "$WORK/check.txt"
check "--check says openxc7 moves" grep -q "toolchain openxc7: a newer build is pinned" "$WORK/check.txt"
check "--check changed nothing" sh -c "shortshift --version | grep -qx 'shortshift $OLD_VERSION'"

step "update to $NEW_VERSION"
shortshift update | tee "$WORK/update.txt"
ss_images | tee "$WORK/images-after-update.txt"
check "the launcher is $NEW_VERSION" sh -c "shortshift --version | grep -qx 'shortshift $NEW_VERSION'"
[ -n "$SS_LINK" ] && check "ss follows" sh -c "$H/.local/bin/ss --version | grep -qx 'shortshift $NEW_VERSION'"
check "docker has $NEW_OXC" has_image "$NEW_OXC"
check "docker has $NEW_BASE" has_image "$NEW_BASE"
check "$OLD_OXC is gone" not has_image "$OLD_OXC"
check "$OLD_BASE is gone" not has_image "$OLD_BASE"
check "the install record names the new image" sh -c "grep -q '$NEW_OXC' $H/.shortshift/manager/openxc7/image.toml"
check "the old pins' downloads left the image cache" test ! -e "$H/.shortshift/image-cache/$OLD_BASE_FILE"
check "the new pins' downloads are in the image cache" test -e "$H/.shortshift/image-cache/$NEW_BASE_FILE"
check "no temporary files beside the launcher" sh -c "! ls -A $H/.local/bin | grep -q '^\.shortshift'"
check "doctor: up to date after the update" sh -c "shortshift doctor | grep -q 'matches this launcher'"
check "a second update changes nothing" sh -c "shortshift update | grep -q 'the launcher is up to date'"

step "rollback: update --version $OLD_VERSION"
shortshift update --version "$OLD_VERSION" | tee "$WORK/rollback.txt"
ss_images | tee "$WORK/images-after-rollback.txt"
check "the launcher is $OLD_VERSION again" sh -c "shortshift --version | grep -qx 'shortshift $OLD_VERSION'"
check "docker has $OLD_OXC again" has_image "$OLD_OXC"
check "docker has $OLD_BASE again" has_image "$OLD_BASE"
check "$NEW_OXC is gone" not has_image "$NEW_OXC"
check "$NEW_BASE is gone" not has_image "$NEW_BASE"

step "uninstall --yes"
shortshift uninstall --yes | tee "$WORK/uninstall.txt"
check "no images left in the daemon" sh -c "[ -z \"\$(docker image ls -aq)\" ]"
check "no containers left" sh -c "[ -z \"\$(docker ps -aq)\" ]"
check "~/.shortshift is gone" test ! -e "$H/.shortshift"
check "the launcher is gone" test ! -e "$H/.local/bin/shortshift"
check "the ss link is gone" test ! -L "$H/.local/bin/ss"
check ".bashrc has no installer line" sh -c "! grep -q 'shortshift installer' $H/.bashrc"
check ".profile has no installer line" sh -c "! grep -qs 'shortshift installer' $H/.profile"
check "fish's conf.d file is gone" test ! -e "$H/.config/fish/conf.d/shortshift.fish"
check "update left no temporary download" sh -c "[ -z \"\$(ls -A $WORK/tmp)\" ]"
echo "left in the scratch HOME:"; (cd "$H" && find . -mindepth 1 | sort)

printf '\n%d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
