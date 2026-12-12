#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_PATH="$REPO_DIR/target/release/apple-music-gpui"
ICON_SRC="$REPO_DIR/assets/icon.svg"

ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
APPS_DIR="$HOME/.local/share/applications"

mkdir -p "$ICON_DIR" "$APPS_DIR"
cp "$ICON_SRC" "$ICON_DIR/apple-music-gpui.svg"

cat > "$APPS_DIR/apple-music-gpui.desktop" <<EOF
[Desktop Entry]
Name=Apple Music
Comment=Native GPU-accelerated Apple Music client (Rust + GPUI)
Exec=$BIN_PATH
Icon=apple-music-gpui
Terminal=false
Type=Application
Categories=AudioVideo;Audio;Music;Player;
StartupWMClass=apple-music-gpui
EOF

update-desktop-database "$APPS_DIR" 2>/dev/null || true
echo "Installed desktop entry: $APPS_DIR/apple-music-gpui.desktop"
echo "Installed icon: $ICON_DIR/apple-music-gpui.svg"
