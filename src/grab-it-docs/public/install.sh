#!/bin/sh

set -eu

MANIFEST_URL="https://github.com/kerwincarpede/grab-it/releases/latest/download/latest.json"
RELEASES_URL="https://github.com/kerwincarpede/grab-it/releases/latest"
ICON_URL="https://raw.githubusercontent.com/kerwincarpede/grab-it/main/src/grab-it/src-tauri/icons/128x128.png"
APP_ID="com.kerwincarpede.grabit"
QUIT_SECONDS=600

usage() {
  cat <<'EOF'
Install the latest Stable Grab-it on macOS or Linux, then open it.
A newer copy that is already installed is left alone.

Usage:
  curl -fsSL https://kerwincarpede.github.io/grab-it/install.sh | sh
  sh install.sh [--help]

macOS: installs Grab-it.app into /Applications.
Linux: installs the .deb (apt) or .rpm (dnf, zypper), using sudo when not
       root; otherwise installs the AppImage into ~/.local/bin and adds
       Grab-it to the app menu.

Needs curl, tar, and jq or python3.
EOF
}

say() { printf '%s\n' "$*"; }
fail() {
  printf 'Grab-it install failed: %s\n' "$*" >&2
  exit 1
}
has() { command -v "$1" >/dev/null 2>&1; }

platform_url() {
  if has jq; then
    jq -r --arg key "$1" '.platforms[$key].url // empty' "$MANIFEST"
  else
    python3 - "$1" "$MANIFEST" <<'EOF'
import json, sys
with open(sys.argv[2]) as f:
    entry = json.load(f).get("platforms", {}).get(sys.argv[1]) or {}
print(entry.get("url", ""))
EOF
  fi
}

manifest_version() {
  if has jq; then
    jq -r '.version // empty' "$MANIFEST"
  else
    python3 - "$MANIFEST" <<'EOF'
import json, sys
with open(sys.argv[1]) as f:
    print(json.load(f).get("version", ""))
EOF
  fi
}

download() {
  curl -fsSL --retry 3 -o "$2" "$1" || fail "could not download $1"
}

as_root() {
  if [ "$(id -u)" -eq 0 ]; then
    "$@"
  else
    sudo "$@"
  fi
}

clean_up() {
  rm -rf "$tmp"
  [ -z "$staged" ] || $run rm -rf "$staged"
}

can_be_root() {
  [ "$(id -u)" -eq 0 ] || has sudo
}

has_display() {
  [ -n "${DISPLAY:-}" ] || [ -n "${WAYLAND_DISPLAY:-}" ]
}

launch() {
  if [ "$(id -u)" -eq 0 ] || ! has_display; then
    say "Open Grab-it from your app menu."
    return
  fi
  say "Opening Grab-it..."
  nohup "$1" >/dev/null 2>&1 &
}

detect_arch() {
  case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) fail "Grab-it has no build for $(uname -m) processors." ;;
  esac
  if [ "$os" = darwin ] && [ "$arch" = x86_64 ] &&
    [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
    arch=aarch64
  fi
}

is_newer() {
  awk -v a="$1" -v b="$2" 'BEGIN {
    split(a, x, /[^0-9]+/)
    split(b, y, /[^0-9]+/)
    for (i = 1; i <= 3; i++) {
      if (x[i] + 0 > y[i] + 0) exit 0
      if (x[i] + 0 < y[i] + 0) exit 1
    }
    exit 1
  }'
}

keep_newer() {
  case "$1" in
    [0-9]*.[0-9]*) ;;
    *) return 0 ;;
  esac
  if is_newer "$1" "$version"; then
    say "Grab-it $1 is already installed, and it is newer than $version, the latest Stable version."
    say "Nothing was changed: an older Grab-it may not be able to read your Library."
    say "To go back anyway, $2, then run this again."
    exit 0
  fi
}

appimage_version() {
  data="${XDG_DATA_HOME:-$HOME/.local/share}/$APP_ID"
  if [ -f "$data/version" ]; then
    head -n 1 "$data/version"
    return
  fi
  [ -f "$data/library.db" ] || return 0
  format=$(dd if="$data/library.db" bs=1 skip=63 count=1 2>/dev/null | od -An -tu1 | tr -d ' ')
  case "$format" in
    7) echo 0.20.3 ;;
    8 | 9) echo 0.20.4 ;;
  esac
}

no_build() {
  fail "the latest release ($version) has no $1 for this computer ($os-$arch).
See $RELEASES_URL for the downloads it does have."
}

wait_for_quit() {
  waited=0
  while pgrep -f "$1" >/dev/null 2>&1; do
    [ "$waited" -lt "$QUIT_SECONDS" ] ||
      fail "Grab-it is still open, so nothing was changed. Quit it, then run this again."
    sleep 1
    waited=$((waited + 1))
  done
}

install_macos() {
  url=$(platform_url "darwin-$arch-app")
  [ -n "$url" ] || no_build "macOS app"

  dest="/Applications/Grab-it.app"
  keep_newer "$(defaults read "$dest/Contents/Info" CFBundleShortVersionString 2>/dev/null || true)" \
    "move $dest to the Trash"

  say "Downloading Grab-it $version for macOS..."
  download "$url" "$tmp/Grab-it.app.tar.gz"
  mkdir "$tmp/app"
  tar -xzf "$tmp/Grab-it.app.tar.gz" -C "$tmp/app"
  app=$(find "$tmp/app" -maxdepth 1 -name '*.app' | head -n 1)
  [ -n "$app" ] || fail "the download has no .app in it."

  if [ ! -w /Applications ] || { [ -e "$dest" ] && [ ! -w "$dest" ]; }; then
    say "/Applications is not writable by you, so this step uses sudo."
    run=sudo
  fi

  say "Installing into $dest..."
  staged="/Applications/.Grab-it.app.new"
  $run rm -rf "$staged"
  $run mv "$app" "$staged" || fail "could not copy Grab-it into /Applications. Is the disk full?"

  if pgrep -f "$dest/Contents/MacOS/" >/dev/null 2>&1; then
    say "Quitting the running Grab-it..."
    say "If it is still saving a recording or a video, this waits until it is done."
    osascript -e "tell application id \"$APP_ID\" to quit" >/dev/null 2>&1 || true
    wait_for_quit "$dest/Contents/MacOS/"
  fi

  $run rm -rf "$dest"
  $run mv "$staged" "$dest"
  staged=""
  $run xattr -dr com.apple.quarantine "$dest" 2>/dev/null || true

  say "Grab-it $version is installed. Opening it..."
  open "$dest"
}

pick_linux_native() {
  kind=""
  url=""
  can_be_root || return 0
  if has apt-get && has dpkg; then
    kind=deb
  elif has dnf || has zypper; then
    kind=rpm
  else
    return 0
  fi
  url=$(platform_url "linux-$arch-$kind")
  [ -n "$url" ] || kind=""
}

native_version() {
  case "$kind" in
    deb) dpkg-query -W -f='${db:Status-Status} ${Version}\n' grab-it 2>/dev/null | sed -n 's/^installed //p' ;;
    rpm) rpm -q --qf '%{VERSION}\n' grab-it 2>/dev/null | grep '^[0-9]' | tail -n 1 ;;
  esac
}

install_linux_native() {
  keep_newer "$(native_version || true)" "remove the grab-it package"

  say "Downloading Grab-it $version (.$kind)..."
  pkg="$tmp/grab-it.$kind"
  download "$url" "$pkg"
  chmod 755 "$tmp"
  chmod 644 "$pkg"

  [ "$(id -u)" -eq 0 ] || say "Installing the package needs sudo."
  case "$kind" in
    deb)
      as_root apt-get update ||
        say "Some package sources could not be refreshed. Going on with the others."
      as_root apt-get install -y "$pkg"
      bin=$(dpkg-deb -c "$pkg" | awk '{print $NF}' | sed -n 's|^\./usr/bin/|/usr/bin/|p' | head -n 1)
      ;;
    rpm)
      if has dnf; then
        as_root dnf install -y "$pkg" || {
          say "Trying again without the package sources that do not answer..."
          as_root dnf install -y --setopt='*.skip_if_unavailable=1' "$pkg"
        }
      else
        code=0
        as_root zypper --non-interactive install --allow-unsigned-rpm "$pkg" || code=$?
        case "$code" in
          0 | 106) ;;
          *) fail "zypper could not install the package." ;;
        esac
      fi
      bin=$(rpm -qlp "$pkg" 2>/dev/null | grep '^/usr/bin/' | head -n 1 || true)
      ;;
  esac

  say "Grab-it $version is installed."
  launch "${bin:-/usr/bin/grab-it}"
}

install_linux_appimage() {
  url=$(platform_url "linux-$arch-appimage")
  [ -n "$url" ] || no_build "Linux package"

  bin_dir="$HOME/.local/bin"
  apps_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
  icon_dir="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/128x128/apps"
  appimage="$bin_dir/Grab-it.AppImage"
  if [ -f "$appimage" ]; then
    keep_newer "$(appimage_version || true)" "delete $appimage"
  fi

  say "Downloading Grab-it $version (AppImage)..."
  download "$url" "$tmp/Grab-it.AppImage"
  mkdir -p "$bin_dir" "$apps_dir" "$icon_dir"
  staged="$bin_dir/.Grab-it.AppImage.new"
  cp "$tmp/Grab-it.AppImage" "$staged" || fail "could not copy Grab-it into $bin_dir. Is the disk full?"
  chmod 755 "$staged"
  mv -f "$staged" "$appimage"
  staged=""

  curl -fsSL -o "$icon_dir/grab-it.png" "$ICON_URL" 2>/dev/null ||
    say "Could not download the icon; the app menu shows a default one."

  cat >"$apps_dir/grab-it.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Grab-it
Comment=Screenshot, annotate, record and search your captures
Exec="$appimage"
Icon=grab-it
Terminal=false
Categories=Utility;
EOF
  if has update-desktop-database; then
    update-desktop-database "$apps_dir" >/dev/null 2>&1 || true
  fi

  say "Grab-it $version is installed at $appimage."
  launch "$appimage"
}

main() {
  case "${1:-}" in
    "") ;;
    -h | --help)
      usage
      return 0
      ;;
    *)
      usage >&2
      fail "unknown option: $1"
      ;;
  esac

  case "$(uname -s)" in
    Darwin) os=darwin ;;
    Linux) os=linux ;;
    *) fail "this installer is for macOS and Linux. Download Grab-it for $(uname -s) from $RELEASES_URL." ;;
  esac
  detect_arch

  has curl || fail "curl is required."
  has tar || fail "tar is required."
  has jq || has python3 || fail "jq or python3 is required to read the release manifest."

  staged=""
  run=""
  tmp=$(mktemp -d 2>/dev/null || mktemp -d -t grab-it)
  trap clean_up EXIT
  trap 'exit 130' INT TERM

  MANIFEST="$tmp/latest.json"
  download "$MANIFEST_URL" "$MANIFEST"
  version=$(manifest_version)
  [ -n "$version" ] || fail "the release manifest has no version."

  if [ "$os" = darwin ]; then
    install_macos
  else
    pick_linux_native
    if [ -n "$kind" ]; then
      install_linux_native
    else
      install_linux_appimage
    fi
  fi
}

main "$@"
