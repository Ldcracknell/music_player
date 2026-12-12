#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_PATH="$REPO_DIR/target/release/apple-music-gpui"
ICON_SRC="$REPO_DIR/assets/icon.svg"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
APPS_DIR="$HOME/.local/share/applications"

if [[ ! -x "$BIN_PATH" ]]; then
    echo "Release binary not found or not executable: $BIN_PATH" >&2
    echo "Run 'cargo build --release' first." >&2
    exit 1
fi

mkdir -p "$ICON_DIR" "$APPS_DIR"
cp "$ICON_SRC" "$ICON_DIR/apple-music-gpui.svg"

cat > "$APPS_DIR/apple-music-gpui.desktop" <<EOF
[Desktop Entry]
Name=Apple Music
Comment=Native GPU-accelerated Apple Music client (Rust + GPUI)
Exec="$BIN_PATH"
Icon=apple-music-gpui
Terminal=false
Type=Application
Categories=AudioVideo;Audio;Music;Player;
Keywords=music;apple;audio;player;streaming;
StartupWMClass=apple-music-gpui
StartupNotify=true
SingleMainWindow=true
EOF

update-desktop-database "$APPS_DIR" 2>/dev/null || true
gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
kbuildsycoca6 2>/dev/null || kbuildsycoca5 2>/dev/null || true

echo "Installed Apple Music desktop launcher to $APPS_DIR/apple-music-gpui.desktop"
