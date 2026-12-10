#!/usr/bin/env bash
# Power EQ uninstaller (Linux):
#   curl -fsSL https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/uninstall.sh | bash
# Undoes install.sh: stops Power EQ (which gives the output device back), removes the binary, the
# app-menu entry and the icon. Settings and your presets are kept unless you pass --purge;
# --dry-run only lists the steps:
#   curl -fsSL https://raw.githubusercontent.com/nutthawutkongsopa/power-eq-desktop/main/uninstall.sh | bash -s -- --purge
set -euo pipefail

BIN_DIR="$HOME/.local/bin"
BIN="$BIN_DIR/power-eq"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG="${XDG_CONFIG_HOME:-$HOME/.config}/power-eq"

PURGE=0 DRY=0
for a in "$@"; do
    case "$a" in
        --purge) PURGE=1 ;;
        --dry-run) DRY=1 ;;
        *) printf 'unknown option: %s (use --purge or --dry-run)\n' "$a" >&2; exit 2 ;;
    esac
done

say() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
# step "what" command...: run it, or with --dry-run only say it.
step() { local what="$1"; shift; if [ "$DRY" = 1 ]; then echo "would: $what"; else say "$what"; "$@"; fi; }

# (power-eq-deskto: the name before 0.1.1, cut to 15 characters by the kernel.)
running() { pgrep -x power-eq >/dev/null || pgrep -x power-eq-deskto >/dev/null; }
stop() {
    # --quit lets it put the old default output back and unload its sink.
    if [ -x "$BIN" ]; then "$BIN" --quit || true; fi
    for _ in 1 2 3 4 5 6 7 8 9 10; do running || return 0; sleep 0.5; done
    # Still running: the watchdog restores the default output within a second after this.
    pkill -x power-eq || true; pkill -x power-eq-deskto || true
}
if running; then step "Stopping Power EQ" stop; fi

for f in "$BIN" "$BIN_DIR/power-eq-desktop" "$DATA/applications/power-eq.desktop" "$DATA/icons/hicolor/scalable/apps/power-eq.svg"; do
    if [ -e "$f" ]; then step "Removing $f" rm -f "$f"; fi
done
if [ "$DRY" = 0 ]; then
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$DATA/applications" || true
    for k in kbuildsycoca6 kbuildsycoca5; do command -v "$k" >/dev/null && { "$k" >/dev/null 2>&1 || true; break; }; done
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$DATA/icons/hicolor" 2>/dev/null || true
fi

if [ -d "$CONFIG" ]; then
    if [ "$PURGE" = 1 ]; then step "Removing settings and presets in $CONFIG" rm -rf "$CONFIG"
    else say "Kept your settings and presets in $CONFIG (run with --purge to remove them)"; fi
fi

[ "$DRY" = 1 ] || say "Power EQ is uninstalled."
