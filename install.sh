#!/usr/bin/env bash
# User-level install: no sudo. Puts the binary in ~/.local/bin and a launcher
# in ~/.local/share/applications so it shows up in the KDE app menu.
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release
install -Dm755 target/release/vantage "$HOME/.local/bin/vantage"
install -Dm644 packaging/vantage.desktop "$HOME/.local/share/applications/vantage.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
echo "Installed to ~/.local/bin/vantage (make sure ~/.local/bin is on your PATH)."
