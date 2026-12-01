# Changelog

All notable changes to **VOID** are documented in this file.

## [v1.2.1] — 2026-12-01

### Added
- **Unified Mixed Playlists & Album Saving**:
  - Save tracks, full albums (`Save Album to Playlist`), or entire loaded feeds (`Save All to Playlist`) from **YouTube Music, Spotify, Яндекс Музыка, Tidal, and Qobuz** into the exact same local user playlists and Favorites (`saved_stream_tracks` persistence with cover art across restarts).
  - Right-click any local album under **Artists → Albums** to add the whole album to any playlist.
  - Seamless playback & next-track prefetching for saved `it_` catalog tracks and mixed playlists.

### Fixed & Improved
- **macOS Release Packaging**: Built **Universal Binary** (`aarch64-apple-darwin` + `x86_64-apple-darwin` via `lipo`), added generated `AppIcon.icns`, `LSMinimumSystemVersion: 11.0`, and `codesign --force --deep --sign -` + `--verify --strict` in `bundle_app.sh`.
- **Windows Release Hardening**: Embedded full `VERSIONINFO` metadata in `build.rs`, replaced `rundll32.exe` with native Win32 `ShellExecuteW`, and disabled `strip = "symbols"` in release profile to reduce false-positive AV heuristic triggers.

---

## [v1.2.0] — 2026-12-01

### Added
- **Multi-Platform Streaming Hub**:
  - **YouTube Music**: Fast native InnerTube audio resolver (`~160 ms`), official **Songs-only** search, 50-track infinite pagination, Guest mode, and one-click browser session auto-connect (Zen, Firefox, Chrome, Edge, Brave, Opera, Vivaldi, or `cookies.txt`).
  - **Spotify**: RFC 7636 PKCE OAuth2 login, Liked Songs, Search, `open.spotify.com/...` track/album/playlist links, and Guest mode.
  - **Яндекс Музыка, Tidal & Qobuz**: Token/OAuth/Device Flow & email login, Hi-Res FLAC playback (Tidal/Qobuz), and Guest search.
  - **Unified Streaming UI**: `List | Tiles | Compact` views, cover art toggle, and pinnable, reorderable, hideable sidebar tabs.
- **Always-On Discord Rich Presence**: Native IPC integration (Windows Named Pipe / Unix socket) displaying track, artist, source/quality badge, cover art with `void_logo` badge, live timestamps, and clickable links.
- **Listening Statistics Tab**: Tracks total listening time, play counts, and top tracks, artists, albums, and genres.
- **Queue & UX Enhancements**: Right-click **Play Next** & **Add to Queue**, **Confirmation Modals** for destructive resets/deletions, and **3-second auto-hiding cursor** in Fullscreen.
- **Ultra Performance Mode & Adaptive FPS**: Minimize CPU/GPU/RAM usage on demand or automatically on static screens.
- **Cross-Platform Support**: Linux (MPRIS, X11/Wayland) and macOS (MediaPlayer/NowPlaying, `.app` bundle) + GitHub Actions multi-OS CI & automatic Release packaging.
- **GitHub Releases Update Checker**: Automatic startup check and manual check in Settings.
- **Built-In Error Logging & Diagnostics**: Enabled by default (toggleable in Settings) with automatic token/username redaction, 1-click GitHub Issue reporting, and optional Webhook support.

### Improved
- **SpicyLyrics Karaoke & Search**: Smoother letter-by-letter animation, refined bloom, YouTube title noise cleanup (`(Music Video)`, `[HD]`, etc.), bidirectional Cyrillic ↔ Latin matching, and Spotify Track ID fast-path lookup.
- **Fullscreen**: Fixed `Maximized → Fullscreen` (`F11`/`Esc`) bottom panel glitch.

---

## [v1.1.0] — 2026-11-27

### Added
- Built-in **SpicyLyrics** syllable-swept karaoke (`.ttml` / `.lrc`) with Split Karaoke Mode (`K`).
- Spotify-style playlists with `108×108` cover art, inline track adder, and drag-and-drop.
- Acoustic spatial DSP profiles: **Direct**, **Headphones (Bauer Crossfeed)**, and **Speakers (Wide Stage)**.
- Compact Square Pocket MP3 / DAP Mini Mode (`332×412`).

---

## [v1.0.0] — 2026-11-26

### Added
- Initial open-source release: pure-Rust lossless audio engine (`Symphonia` + `cpal`/WASAPI), 10-band Biquad DSP equalizer, OpenGL `GLSL 330` Diffuse liquid shader, 4-style live FFT visualizer, movable/resizable UI compartments, and Windows Taskbar/SMTC integration.
