#!/usr/bin/env bash
# User-level install for Vantage: no sudo, nothing outside your home directory.
#
#   ./install.sh               build (release) and install for this user
#   ./install.sh --autostart   …and start Vantage when you log in to Plasma
#   ./install.sh --no-build    install an already-built target/release/vantage
#   ./install.sh --uninstall   remove everything this script installed
#
# Installs:
#   ~/.local/bin/vantage
#   ~/.local/share/applications/vantage.desktop      (KDE app menu entry)
#   ~/.local/share/icons/hicolor/scalable/apps/vantage.svg
#   ~/.config/autostart/vantage.desktop              (only with --autostart)
# Your settings in ~/.config/vantage/ are never touched.
set -euo pipefail
cd "$(dirname "$0")"

BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}"
APP_DIR="$DATA_DIR/applications"
ICON_DIR="$DATA_DIR/icons/hicolor/scalable/apps"
AUTOSTART_DIR="$CONFIG_DIR/autostart"

build=1 autostart=0 uninstall=0
for arg in "$@"; do
    case "$arg" in
        --no-build) build=0 ;;
        --autostart) autostart=1 ;;
        --uninstall) uninstall=1 ;;
        -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
        *) echo "unknown option: $arg (see --help)" >&2; exit 2 ;;
    esac
done

if [[ $EUID -eq 0 ]]; then
    echo "Run this as your normal user, not root: it installs into your home directory." >&2
    exit 1
fi

refresh_menus() {
    command -v update-desktop-database >/dev/null && update-desktop-database "$APP_DIR" 2>/dev/null || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -qtf "$DATA_DIR/icons/hicolor" 2>/dev/null || true
    # Plasma 6 / 5: rebuild the menu cache so the entry shows up immediately.
    for k in kbuildsycoca6 kbuildsycoca5; do
        if command -v "$k" >/dev/null; then "$k" >/dev/null 2>&1 || true; break; fi
    done
    return 0
}

if [[ $uninstall -eq 1 ]]; then
    rm -fv "$BIN_DIR/vantage" "$APP_DIR/vantage.desktop" "$ICON_DIR/vantage.svg" "$AUTOSTART_DIR/vantage.desktop"
    refresh_menus
    echo "Uninstalled. Settings kept in $CONFIG_DIR/vantage/ (delete it yourself if you want)."
    exit 0
fi

if [[ $build -eq 1 ]]; then
    command -v cargo >/dev/null || {
        echo "cargo not found. Install Rust for your user: https://rustup.rs" >&2
        exit 1
    }
    cargo build --release --locked
fi
[[ -x target/release/vantage ]] || { echo "target/release/vantage missing; build first" >&2; exit 1; }

install -Dm755 target/release/vantage "$BIN_DIR/vantage"
install -Dm644 packaging/vantage.svg "$ICON_DIR/vantage.svg"
# Use an absolute Exec path so the menu entry works even if ~/.local/bin
# isn't on PATH for the Plasma session.
mkdir -p "$APP_DIR"
sed "s|^Exec=vantage|Exec=$BIN_DIR/vantage|" packaging/vantage.desktop > "$APP_DIR/vantage.desktop"
chmod 644 "$APP_DIR/vantage.desktop"
if [[ $autostart -eq 1 ]]; then
    install -Dm644 "$APP_DIR/vantage.desktop" "$AUTOSTART_DIR/vantage.desktop"
    echo "Autostart enabled ($AUTOSTART_DIR/vantage.desktop)."
fi
refresh_menus

echo "Installed $BIN_DIR/vantage and added Vantage to the app menu."
case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) echo "Note: $BIN_DIR is not on your PATH; the menu entry works anyway." ;;
esac

# Optional runtime tools. We only *tell* you; this script never runs sudo.
missing=()
command -v pactl >/dev/null || missing+=("pulseaudio-utils (pactl: output-device switching; volume falls back to wpctl)")
command -v xdg-open >/dev/null || missing+=("xdg-utils (xdg-open: launching Steam games)")
if ((${#missing[@]})); then
    echo
    echo "Optional, for full desktop controls (install with dnf yourself if wanted):"
    printf '  - %s\n' "${missing[@]}"
fi
