#!/bin/sh
# shortshift installer: downloads the release binary for this OS/CPU, checks its sha256,
# installs it to ~/.local/bin (or $SHORTSHIFT_BIN_DIR), puts that folder on PATH, asks every
# question up front (Docker, then `shortshift setup --decide`: toolchain, editor,
# examples), sets up Docker on Linux, then runs `shortshift setup` with those answers.
#
#   curl -fsSL https://github.com/dsandall/shortshift_launcher/releases/latest/download/install.sh | sh
#
# Linux. On Windows, use shortshift.exe (or run this inside WSL2). macOS has no release yet.
# SHORTSHIFT_NO_DOCKER=1 skips the Docker setup; SHORTSHIFT_YES=1 answers yes to its question.
# With no terminal (CI, a pipe) every question takes its default.
set -eu

# By default assets come from GitHub Releases. SHORTSHIFT_RELEASE_URL keeps the mirror
# layout used by local tests: <base>/latest or <base>/vX.Y.Z.
VERSION="${SHORTSHIFT_VERSION:-latest}"
if [ -n "${SHORTSHIFT_RELEASE_URL:-}" ]; then
  BASE_URL="${SHORTSHIFT_RELEASE_URL%/}/$VERSION"
else
  RELEASES=https://github.com/dsandall/shortshift_launcher/releases
  case "$VERSION" in
    latest) BASE_URL="$RELEASES/latest/download" ;;
    v*)     BASE_URL="$RELEASES/download/$VERSION" ;;
    *)      BASE_URL="$RELEASES/download/v$VERSION" ;;
  esac
fi
BIN_DIR="${SHORTSHIFT_BIN_DIR:-$HOME/.local/bin}"

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ] && [ "${TERM:-}" != dumb ]; then
  B="$(printf '\033[1m')"; G="$(printf '\033[32m')"; Y="$(printf '\033[33m')"
  C="$(printf '\033[36m')"; D="$(printf '\033[2m')"; R="$(printf '\033[0m')"
else
  B=""; G=""; Y=""; C=""; D=""; R=""
fi
step() { printf '%s==>%s %s\n' "$B$G" "$R" "$*"; }
note() { printf '    %s\n' "$*"; }
warn() { printf '%s!!%s  %s\n' "$B$Y" "$R" "$*"; }

# a yes/no question, read from the terminal (stdin is this script under `curl | sh`)
# a yes/no question, default yes, read from the terminal (stdin is this script under
# `curl | sh`); with no terminal (CI, a pipe) it takes the default instead of waiting
ask() {
  [ "${SHORTSHIFT_YES:-}" = 1 ] && return 0
  # a terminal we can really open: [ -r /dev/tty ] also passes without a controlling tty
  if ! (: </dev/tty) 2>/dev/null; then
    printf '%s?%s   %s %syes (no terminal: the default)%s\n' "$B$C" "$R" "$1" "$D" "$R"
    return 0
  fi
  printf '%s?%s   %s [Y/n] ' "$B$C" "$R" "$1"
  read -r a </dev/tty || return 0
  case "$a" in [nN]*) return 1 ;; *) return 0 ;; esac
}

os="$(uname -s)"; arch="$(uname -m)"
if [ "$os" = Darwin ]; then
  echo "shortshift has no macOS release yet; it is planned for a later version."
  echo "For now, use a Linux or Windows computer: https://shortshift.doubularity.dev/"
  exit 0
fi
case "$os/$arch" in
  Linux/x86_64)            target=x86_64-unknown-linux-musl ;;
  Linux/aarch64|Linux/arm64) target=aarch64-unknown-linux-musl ;;
  *) echo "shortshift: no release for $os/$arch" >&2; exit 1 ;;
esac

# ---- the binary ---------------------------------------------------------------------------
base="$BASE_URL"
asset="shortshift-$target.tar.gz"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
step "Downloading shortshift ($VERSION, $target)"
curl -fsSL "$base/$asset" -o "$tmp/$asset"
curl -fsSL "$base/$asset.sha256" -o "$tmp/$asset.sha256"
( cd "$tmp" && if command -v sha256sum >/dev/null; then sha256sum -c --quiet "$asset.sha256"; else shasum -a 256 -c --quiet "$asset.sha256"; fi )
tar -xzf "$tmp/$asset" -C "$tmp"
mkdir -p "$BIN_DIR"
install -m 0755 "$tmp/shortshift-$target/shortshift" "$BIN_DIR/shortshift"
note "installed $BIN_DIR/shortshift"
# `ss`, the short name, unless another command already owns it (Linux: iproute2's ss)
if [ -z "$(command -v ss)" ] || [ "$(command -v ss)" = "$BIN_DIR/ss" ]; then
  ln -sf shortshift "$BIN_DIR/ss" && note "installed $BIN_DIR/ss (short for shortshift)"
else
  note "${D}\`ss\` is taken by $(command -v ss) here, so type \`shortshift\`${R}"
fi

# ---- PATH: add BIN_DIR for the user's shells, once ------------------------------------------
new_terminal=""
case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *)
    mark="# added by the shortshift installer"
    login_shell="$(basename "${SHELL:-sh}")"
    added=""
    add_line() {  # add_line <file> <line>
      if [ -f "$1" ] && grep -qF "$mark" "$1"; then return; fi
      mkdir -p "$(dirname "$1")"
      printf '\n%s\n%s\n' "$mark" "$2" >>"$1"
      added="$added ${1#"$HOME"/}"
    }
    posix_line="case \":\$PATH:\" in *\":$BIN_DIR:\"*) ;; *) export PATH=\"$BIN_DIR:\$PATH\" ;; esac"
    if [ "$login_shell" = bash ] || [ -f "$HOME/.bashrc" ]; then add_line "$HOME/.bashrc" "$posix_line"; fi
    if [ "$login_shell" = zsh ] || [ -f "$HOME/.zshrc" ]; then add_line "$HOME/.zshrc" "$posix_line"; fi
    if [ "$login_shell" = fish ] || [ -d "$HOME/.config/fish" ]; then
      add_line "$HOME/.config/fish/conf.d/shortshift.fish" "fish_add_path -g \"$BIN_DIR\""
    fi
    # login shells that read neither (sh, dash, or a shell we do not know)
    case "$login_shell" in bash|zsh|fish) ;; *) add_line "$HOME/.profile" "$posix_line" ;; esac
    [ -n "$added" ] && note "put $BIN_DIR on PATH in:$added"
    new_terminal=1
    ;;
esac

# ---- Docker (Linux): install, start, and let this user use it -----------------------------
SUDO=""; [ "$(id -u)" -ne 0 ] && SUDO="sudo"
relogin=""
# the packages shortshift needs on the host: Docker, and make (the openxc7 build runs make)
need_pkgs() {
  p=""
  command -v docker >/dev/null 2>&1 || p="docker"
  command -v make >/dev/null 2>&1 || p="${p:+$p }make"
  echo "$p"
}
docker_install_cmd() {
  pk="$(need_pkgs)"; [ -n "$pk" ] || return 0
  ids="$(. /etc/os-release 2>/dev/null; echo "${ID:-} ${ID_LIKE:-}")"
  for id in $ids; do
    case "$id" in
      arch)          echo "$SUDO pacman -S --needed --noconfirm $pk"; return ;;
      debian|ubuntu) echo "$SUDO env DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a apt-get install -y $(echo "$pk" | sed 's/docker/docker.io/')"; return ;;
      suse|opensuse) echo "$SUDO zypper install -y $pk"; return ;;
    esac
  done
}
in_docker_group() { id -nG "${USER:-$(id -un)}" 2>/dev/null | tr ' ' '\n' | grep -qx docker; }
setup_docker() {
  # already working (native, or Docker Desktop's WSL integration): nothing to do
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1 && command -v make >/dev/null 2>&1; then return; fi
  if [ -n "$wsl" ] && ! command -v docker >/dev/null 2>&1; then
    if [ -d "/mnt/c/Program Files/Docker/Docker" ]; then
      echo
      step "Docker Desktop is installed on Windows, but not shared with this WSL distro"
      note "In Docker Desktop: Settings > Resources > WSL integration > turn on ${B}${WSL_DISTRO_NAME:-this distro}${R}, Apply."
      note "Then open a new terminal and run \`shortshift doctor\`."
      note "${D}(On Windows, shortshift.exe sets all of this up for you.)${R}"
      wsl_desktop=1
      return
    fi
    if [ "$(ps -p 1 -o comm= 2>/dev/null)" != systemd ]; then
      warn "Docker setup requires systemd in this WSL distribution. Enable systemd using https://learn.microsoft.com/windows/wsl/systemd."
      return
    fi
  fi
  if [ -n "$(need_pkgs)" ]; then
    pk="$(need_pkgs)"
    case " $(. /etc/os-release 2>/dev/null; echo "${ID:-} ${ID_LIKE:-}") " in
      *" fedora "*)
        warn "shortshift is not tested on Fedora yet, so this installer does not install $pk here."
        note "Install Docker Engine (https://docs.docker.com/engine/install/fedora/) and make, then run \`shortshift doctor\`."
        return ;;
    esac
    cmd="$(docker_install_cmd)"
    if [ -z "$cmd" ]; then
      warn "Not installed: $pk. Install them (Docker Engine: https://docs.docker.com/engine/install/), then run \`shortshift doctor\`."
      return
    fi
    shown="$(echo "$cmd" | sed 's/env [A-Z_=a-z ]*apt-get/apt-get/')"
    if [ "$docker_answer" != yes ]; then
      warn "skipped: install $pk yourself (\`$shown\`), then run \`shortshift doctor\`"
      return
    fi
    # sudo asks for the password up front, so the package manager's output can go to a log
    if ! $SUDO true; then
      warn "sudo failed, so $pk is not installed. An administrator can run \`$shown\`; then run \`shortshift doctor\`."
      return
    fi
    note "installing $pk ..."
    # outside $tmp, which is deleted on exit
    log="${TMPDIR:-/tmp}/shortshift-docker-install.log"
    if ! { case "$cmd" in *apt-get*) $SUDO apt-get update -q ;; esac; $cmd; } >"$log" 2>&1; then
      tail -n 15 "$log"
      warn "installing $pk failed (above; full log: $log). Fix that, then run this installer again."
      return
    fi
    note "installed $pk"
  fi
  if command -v systemctl >/dev/null 2>&1 && systemctl cat docker.service >/dev/null 2>&1 \
     && ! systemctl is-active --quiet docker 2>/dev/null; then
    step "Starting Docker (and at every boot)"
    if ! $SUDO systemctl enable --now docker; then
      warn "Docker did not start. Run \`sudo systemctl enable --now docker\`, then \`shortshift doctor\`."
      return
    fi
  fi
  if [ "$(id -u)" -ne 0 ] && getent group docker >/dev/null 2>&1 && ! in_docker_group; then
    step "Letting $(id -un) use Docker (the docker group)"
    if ! $SUDO usermod -aG docker "$(id -un)"; then
      warn "Adding $(id -un) to the docker group failed. Run \`sudo usermod -aG docker $(id -un)\`, log out and back in, then \`shortshift doctor\`."
      return
    fi
    relogin=1
  elif [ "$(id -u)" -ne 0 ] && in_docker_group && ! id -nG | tr ' ' '\n' | grep -qx docker; then
    relogin=1  # added earlier, but this login started before that
  fi
}
# The Docker question, asked up front with the rest: the same checks as setup_docker, but
# silent, and only where setup_docker would install Docker.
docker_answer=""
docker_question() {
  [ -n "$(need_pkgs)" ] || return 0
  if [ -n "$wsl" ] && ! command -v docker >/dev/null 2>&1 && { [ -d "/mnt/c/Program Files/Docker/Docker" ] || [ "$(ps -p 1 -o comm= 2>/dev/null)" != systemd ]; }; then return; fi
  case " $(. /etc/os-release 2>/dev/null; echo "${ID:-} ${ID_LIKE:-}") " in *" fedora "*) return ;; esac
  cmd="$(docker_install_cmd)"; [ -n "$cmd" ] || return 0
  shown="$(echo "$cmd" | sed 's/env [A-Z_=a-z ]*apt-get/apt-get/')"
  step "shortshift needs $(need_pkgs | sed 's/ / and /'), which is not installed yet"
  if ask "Install it with \`$shown\`?"; then docker_answer=yes; else docker_answer=no; fi
}
wsl=""; wsl_desktop=""
grep -qi microsoft /proc/sys/kernel/osrelease 2>/dev/null && wsl=1

# ---- every question first, then the downloads -----------------------------------------------
echo
step "A few questions first (Enter takes the default); then it installs without stopping"
if [ "$os" = Linux ] && [ "${SHORTSHIFT_NO_DOCKER:-}" != 1 ]; then docker_question; fi
# the toolchain, the editor, the examples: `shortshift setup` asks, and answers
# with the flags that do it; it reads the terminal itself, or takes the defaults without one
choices="$("$BIN_DIR/shortshift" setup --decide </dev/null)" || choices="--yes"

if [ "$os" = Linux ] && [ "${SHORTSHIFT_NO_DOCKER:-}" != 1 ]; then
  setup_docker
fi

# the docker group only reaches new logins: until then, run as that login will
as_user() {
  if [ -z "$relogin" ]; then sh -c "$*"
  elif command -v sg >/dev/null 2>&1; then sg docker -c "$*"
  else
    # no sg (Arch and its derivatives): sudo re-reads this user's groups, docker included
    $SUDO -u "$(id -un)" --preserve-env=SHORTSHIFT_RELEASE_URL,SHORTSHIFT_VERSION,SHORTSHIFT_HOME,TERM,NO_COLOR -- sh -c "$*"
  fi
}

# ---- setup: the answers above, then doctor's report ------------------------------------------
echo
# stdin is this script under `curl | sh`: nothing setup runs may read it
as_user "\"$BIN_DIR/shortshift\" setup $choices </dev/null" || true

echo
if [ -n "$wsl_desktop" ]; then
  printf '%sNext:%s turn on WSL integration (above), open a new terminal, then:\n' "$B" "$R"
elif [ -n "$relogin" ] && [ -n "$wsl" ]; then
  # every WSL terminal is a new login, so the docker group arrives with the next one
  printf '%sNext:%s open a new terminal (Docker access needs a new login), then:\n' "$B" "$R"
elif [ -n "$relogin" ]; then
  printf '%sNext:%s log out and back in once (Docker access needs a new login), then in a terminal:\n' "$B" "$R"
elif [ -n "$new_terminal" ]; then
  printf '%sNext:%s open a new terminal, then:\n' "$B" "$R"
else
  printf '%sNext:%s\n' "$B" "$R"
fi
[ -d "$HOME/ss-examples" ] || printf '  %sshortshift examples ~/ss-examples%s\n' "$C" "$R"
cat <<EOF
  ${C}cd ~/ss-examples/rca${R}
  ${C}shortshift sim${R}                      ${D}# then: shortshift build, shortshift flash${R}
EOF
# the editor's own command: VSCodium's is `codium`, not `code`
if command -v codium >/dev/null 2>&1; then
  printf '  %scodium .%s                            %s# open the example in VSCodium%s\n' "$C" "$R" "$D" "$R"
elif command -v code >/dev/null 2>&1; then
  printf '  %scode .%s                              %s# open the example in VS Code%s\n' "$C" "$R" "$D" "$R"
fi
printf '  %schange these choices later: shortshift setup%s\n' "$D" "$R"
