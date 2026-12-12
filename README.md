gpui for using apple music for Arch Linux / KDE Plasma Wayland

## Build & Install
```bash
cargo build --release
./scripts/install-desktop.sh
```

Run directly:
```bash
cargo run --release
```

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Space` | Play / Pause |
| `/` or `Ctrl+K` | Focus Catalog Search |
| `Ctrl+F` | Filter Library / Focus Search |
| `Ctrl+1`–`7` | Switch views |
| `Ctrl+Left` / `Ctrl+Right` | Previous / Next track |
| `Shift+Left` / `Shift+Right` | Seek -10s / +10s |
| `Ctrl+Up` / `Ctrl+Down` | Volume +5% / -5% |
| `M` | Toggle Mute |
| `S` | Toggle Shuffle |
| `R` | Cycle Repeat |
| `L` | Toggle Lyrics panel |
| `Q` | Toggle Up Next panel |
| `Mouse Back` / `Mouse Forward` (`Alt+Left` / `Alt+Right`) | Navigate Back / Forward |
| `Escape` | Unfocus input / close panel / go back |
