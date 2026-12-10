#!/usr/bin/env bash
# Power EQ installer (Linux x86_64):
#   curl -fsSL https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/install.sh | bash
# Installs the latest release for the current user (no sudo) into ~/.local and starts it.
set -euo pipefail

REPO="nutthawutkongsopa/power-eq-desktop"
BIN_DIR="$HOME/.local/bin"
BIN="$BIN_DIR/power-eq"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"

say() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

[ "$(uname -s)" = Linux ] || die "this installer is for Linux; on Windows build with cargo (see README)"
[ "$(uname -m)" = x86_64 ] || die "only x86_64 builds are published (this is $(uname -m)); build from source with cargo"
for c in curl tar; do command -v "$c" >/dev/null || die "$c is required"; done
missing=""
for c in pactl parec pacat; do command -v "$c" >/dev/null || missing="$missing $c"; done
[ -z "$missing" ] || die "missing:$missing (install pipewire-pulse or pulseaudio-utils)"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
url="https://github.com/$REPO/releases/latest/download/power-eq-desktop-linux-x86_64.tar.gz"
say "Downloading $url"
curl -fSL --progress-bar "$url" -o "$tmp/power-eq.tar.gz"
tar -xzf "$tmp/power-eq.tar.gz" -C "$tmp"

# A running copy holds the output device: quit it before replacing the binary, start the new one after.
# (power-eq-deskto: the name before 0.1.1, cut to 15 characters by the kernel.)
running() { pgrep -x power-eq >/dev/null || pgrep -x power-eq-deskto >/dev/null; }
if running; then
    say "Stopping the running Power EQ"
    "$tmp/power-eq" --quit || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do running || break; sleep 0.5; done
fi

say "Installing to $BIN"
install -Dm755 "$tmp/power-eq" "$BIN"
rm -f "$BIN_DIR/power-eq-desktop" # old name
install -Dm644 "$tmp/power-eq.svg" "$DATA/icons/hicolor/scalable/apps/power-eq.svg"
# Absolute icon path: icon themes resolve "power-eq" by dropping the suffix to "power" (a battery in some themes).
sed -e "s|@BIN@|$BIN|" -e "s|^Icon=.*|Icon=$DATA/icons/hicolor/scalable/apps/power-eq.svg|" "$tmp/power-eq.desktop" > "$tmp/power-eq.desktop.out"
install -Dm644 "$tmp/power-eq.desktop.out" "$DATA/applications/power-eq.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$DATA/applications" || true
# KDE matches windows to apps through its own cache; without this the taskbar shows a guessed icon.
for k in kbuildsycoca6 kbuildsycoca5; do command -v "$k" >/dev/null && { "$k" >/dev/null 2>&1 || true; break; }; done
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$DATA/icons/hicolor" 2>/dev/null || true

say "Starting Power EQ"
setsid "$BIN" >/dev/null 2>&1 < /dev/null &
say "Done. Power EQ is in your app menu and the system tray."
case ":$PATH:" in *":$BIN_DIR:"*) ;; *) say "Note: $BIN_DIR isn't on your PATH; run it as $BIN" ;; esac
