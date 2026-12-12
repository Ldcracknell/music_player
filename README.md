<img src="assets/icon.svg" width="64" height="64" alt="">

# Apple Music (Rust + GPUI)

Standalone, GPU-accelerated native **Apple Music** desktop client for Arch Linux / KDE Plasma Wayland, built with Rust and **GPUI**.

## Architecture

- **Native GPUI Frontend (`src/ui/`)**: Vulkan/Wayland GPU-rendered UI with `uniform_list` virtualization for large libraries, instant local song/album/artist filtering, pixel-accurate interactive seek & volume bars, Up Next queue drawer, and synced TTML lyrics.
- **SQLite + Disk Artwork Cache (`src/cache.rs`)**: Caches your library songs, albums, artists, playlists, home feed, and charts locally (`~/.cache/apple-music-gpui/library.db`) for instant startup, alongside deduplicated disk-cached album art (`~/.cache/apple-music-gpui/artwork/`).
- **Audio-Only Widevine Engine (`src/chromium.rs`, `src/cdp.rs`, `src/musickit_bridge.js`)**: Runs an isolated headless Chromium audio/DRM worker (`~/.local/share/apple-music-gpui/chromium-profile`) linked to system Widevine CDM (`com.widevine.alpha`) with images/fonts blocked over CDP, piping decrypted AAC audio directly to PipeWire and communicating with Apple's MusicKit JS engine.
- **One-Click Sign-In**: Clicking **Sign In with Apple** opens the official `music.apple.com` login window once on the shared isolated profile, automatically detects authorization, saves the session, and switches back to the headless audio engine.
- **Linux MPRIS2 Integration (`src/mpris.rs`)**: Registers `org.mpris.MediaPlayer2.apple_music_gpui` on session D-Bus for KDE Plasma media controls, lock-screen controls, and hardware media keys.

## Build & Install

```bash
cargo build --release
./scripts/install-desktop.sh
```

Run directly:

```bash
cargo run --release
```

Run headless engine & Widevine smoke test:

```bash
./target/release/apple-music-gpui --smoke-test
```

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Space` | Play / Pause |
| `/` or `Ctrl+F` | Focus Catalog Search (`Enter` to search) |
| `Ctrl+Left` / `Ctrl+Right` | Previous / Next track |
| `Shift+Left` / `Shift+Right` | Seek -10s / +10s |
| `Ctrl+Up` / `Ctrl+Down` | Volume +5% / -5% |
| `M` | Toggle Mute |
| `L` | Toggle Synced Lyrics panel |
| `Q` | Toggle Up Next Queue panel |
| `Mouse Back` / `Mouse Forward` (`Alt+Left` / `Alt+Right`) | Navigate Back / Forward |
| `Escape` | Unfocus input / close panel / go back |
