#!/bin/sh
# Installs tomasa: https://github.com/aromero86/tomasa
#
#   curl -fsSL https://raw.githubusercontent.com/aromero86/tomasa/master/install.sh | sh
#
# Downloads the latest release for this system, or builds it with cargo when
# there is none (or with --source). From a clone of the repo, it builds that.
#
#   sh install.sh               install or update
#   sh install.sh --source      build from source instead of downloading
#   sh install.sh --uninstall   remove it (your settings stay)
#
# TOMASA_BIN_DIR picks where the binary goes (default ~/.local/bin).
# TOMASA_VERSION picks a release tag (default the latest).
set -eu

REPO="aromero86/tomasa"
BIN_DIR="${TOMASA_BIN_DIR:-$HOME/.local/bin}"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
VERSION="${TOMASA_VERSION:-latest}"

say() { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

source_build=0
uninstall=0
for arg in "$@"; do
  case "$arg" in
    --source) source_build=1 ;;
    --uninstall) uninstall=1 ;;
    -h|--help) sed -n '2,15p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option: $arg" ;;
  esac
done

os=$(uname -s)
arch=$(uname -m)
case "$os" in
  Linux) os_name=unknown-linux-gnu ;;
  Darwin) os_name=apple-darwin ;;
  *) die "tomasa installs with this script on Linux and macOS; on Windows, build it with cargo" ;;
esac
case "$arch" in
  x86_64|amd64) arch_name=x86_64 ;;
  aarch64|arm64) arch_name=aarch64 ;;
  *) arch_name=$arch ;;
esac
target="$arch_name-$os_name"

desktop_file="$DATA_DIR/applications/tomasa.desktop"
icon_file="$DATA_DIR/icons/hicolor/scalable/apps/tomasa.svg"

if [ "$uninstall" = 1 ]; then
  rm -f "$BIN_DIR/tomasa" "$desktop_file" "$icon_file"
  has update-desktop-database && update-desktop-database "$DATA_DIR/applications" 2>/dev/null || true
  say "tomasa removed. Your settings are still in ~/.config/tomasa."
  exit 0
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

fetch() { # url file
  if has curl; then curl -fsSL "$1" -o "$2"
  elif has wget; then wget -qO "$2" "$1"
  else die "needs curl or wget"
  fi
}

# Puts a new binary in place even while tomasa runs: a rename, not a rewrite.
place() { # built-binary
  mkdir -p "$BIN_DIR"
  install -m 755 "$1" "$BIN_DIR/.tomasa.new"
  mv -f "$BIN_DIR/.tomasa.new" "$BIN_DIR/tomasa"
}

sha256() {
  if has sha256sum; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

# Where the repo's files are: this clone, or a download of the tagged sources.
here=$(cd "$(dirname "$0")" 2>/dev/null && pwd || true)
in_clone=0
[ -n "$here" ] && [ -f "$here/Cargo.toml" ] && grep -q '^name = "tomasa"' "$here/Cargo.toml" && in_clone=1

download() {
  if [ "$VERSION" = latest ]; then
    base="https://github.com/$REPO/releases/latest/download"
  else
    base="https://github.com/$REPO/releases/download/$VERSION"
  fi
  asset="tomasa-$target.tar.gz"
  say "Downloading tomasa for $target"
  fetch "$base/$asset" "$tmp/$asset" 2>/dev/null || return 1
  fetch "$base/$asset.sha256" "$tmp/$asset.sha256" || die "the release has no checksum for $asset"
  want=$(cut -d' ' -f1 < "$tmp/$asset.sha256")
  [ "$(sha256 "$tmp/$asset")" = "$want" ] || die "checksum mismatch for $asset; try again"
  tar -xzf "$tmp/$asset" -C "$tmp"
  place "$tmp/tomasa"
}

build() {
  has cargo || die "building tomasa needs Rust: install it from https://rustup.rs and run this again"
  if [ "$in_clone" = 1 ]; then
    src=$here
    say "Building tomasa from $src (a few minutes the first time)"
  else
    has git || die "building tomasa needs git"
    src=$tmp/src
    if [ "$VERSION" = latest ]; then
      git clone -q --depth 1 "https://github.com/$REPO" "$src"
    else
      git clone -q --depth 1 --branch "$VERSION" "https://github.com/$REPO" "$src"
    fi
    say "Building tomasa from source (a few minutes)"
  fi
  cargo build --release --locked --manifest-path "$src/Cargo.toml"
  place "$src/target/release/tomasa"
  icon_src="$src/assets/tomasa.svg"
}

if [ "$source_build" = 1 ] || [ "$in_clone" = 1 ]; then
  build
elif ! download; then
  warn "no ready-made build of tomasa for $target; building it instead"
  build
fi

# Linux: an entry in the app launcher, with its icon.
if [ "$os" = Linux ]; then
  mkdir -p "$(dirname "$desktop_file")" "$(dirname "$icon_file")"
  if [ -n "${icon_src:-}" ] && [ -f "$icon_src" ]; then
    cp "$icon_src" "$icon_file"
  else
    ref=master
    [ "$VERSION" != latest ] && ref=$VERSION
    fetch "https://raw.githubusercontent.com/$REPO/$ref/assets/tomasa.svg" "$icon_file" || warn "couldn't fetch the icon"
  fi
  cat > "$desktop_file" <<EOF
[Desktop Entry]
Type=Application
Name=tomasa
GenericName=Worktree manager
Comment=Worktrees on autopilot
Exec=$BIN_DIR/tomasa
Icon=tomasa
Terminal=false
Categories=Development;
Keywords=git;worktree;terminal;
StartupWMClass=tomasa
EOF
  has update-desktop-database && update-desktop-database "$DATA_DIR/applications" 2>/dev/null || true
fi

say "tomasa is installed: $BIN_DIR/tomasa"
case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *) warn "$BIN_DIR is not in your PATH; add it, or run $BIN_DIR/tomasa" ;;
esac
[ "$os" = Linux ] && say "It's in your app launcher too."
say "Start it with: tomasa ~/path/to/a/repo"
