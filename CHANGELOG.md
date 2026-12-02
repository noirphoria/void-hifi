# Changelog

All notable changes to **VOID** are documented in this file.

## [v1.2.5] — 2026-12-02

### Added
- **Overhauled SpicyLyrics Karaoke (`OpenGL 3.3` GPU Pipeline)**:
  - 5-pass GPU separable Gaussian depth-of-field blur on inactive lines (instant focus on hover), letter-exact additive GPU glow, bold display typography (`spicy_bold`), and counter-rotating blurred album cover-art shader in borderless `wide_home` layout.
  - Center-anchored vertical alignment (including first & last lines), staggered cascade wave scrolling with zero line-wrap jumps, and springy SpicyLyrics active-word bounce-up & settle-back animation.
- **Native macOS Window Chrome & Navigation**:
  - Native top-left traffic-light buttons (`● ● ●`) with full-size transparent titlebar, native Spaces fullscreen, squircle corners, and edge resizing.
  - Top-bar **Back / Forward** navigation buttons (`‹` `›`) and native `⌘` shortcuts (`⌘Q`, `⌘W`, `⌘M`, `⌃⌘F`, `⌘,`, `⌘B`, `⌘[`, `⌘]`, `⌘←/→`, `⌘↑/↓`, `⌘1/2`, `⌘F`).

### Fixed & Improved
- **~0.0% Tray Idle CPU & Virtualized Queue**:
  - Eliminated Windows `SW_HIDE` `winit` `ControlFlow::Poll` spin via Win32 `WM_TIMER` + `WM_PAINT` wakeup, shrunk custom dark tray popup (`196×146`), fixed Quit while hidden, and removed per-callback audio allocations.
  - Virtualized Queue Drawer (`ScrollArea::show_rows`) to eliminate CPU spikes on large queues, added smooth drag-and-drop glide reordering, clickable artist/title navigation, and optional Sleep Timer.
- **Streaming Auth & Persistence**: Fixed provider authentication & search isolation across YouTube Music, Spotify, Яндекс Музыка, Tidal, and Qobuz, and isolated unit tests from overwriting real user settings in `%APPDATA%`.

---

## [v1.2.2] — 2026-12-02

### Added
- **Sign in with Google (OAuth 2.0 PKCE + YouTube Data API v3)**: Official browser-based Google login for YouTube Music Liked Tracks across Windows, macOS, and Linux without needing `yt-dlp` or browser cookie extraction.
- **Native `cookies.txt` InnerTube Auth**: Pure-Rust `SAPISIDHASH` authentication with direct `cookies.txt` import on the main login row and Safari browser support on macOS.

### Fixed & Improved
- **Zero-`ffmpeg` Streaming Playback (macOS / Linux / Windows)**: Added a native `curl` + `Symphonia` HTTP stream decoder (`void_stream_cache`) and prioritized Symphonia-native M4A/AAC streams (including InnerTube iOS client fallback) when `ffmpeg` is not installed.
- **Cross-Platform Tool Discovery**: Automatically resolves `ffmpeg`, `ffprobe`, and `yt-dlp` from `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, `~/.local/bin`, and `~/Library/Python/*/bin` when launched from macOS Finder/Dock or Linux desktop launchers.
- **Audio & Diagnostics**: Updated signal telemetry labels to report `CoreAudio` on macOS and `ALSA/Pulse` on Linux, and surfaced playback errors directly as UI toasts.

---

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
