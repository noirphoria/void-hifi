<p align="center">
  <img src="assets/void_logo_512.png" width="88" alt="VOID Logo" />
</p>

<h1 align="center">✦ VOID — Hi-Fi Lossless Audio & Streaming Player</h1>

<p align="center">
  <a href="https://github.com/noirphoria/void-hifi/releases/latest"><img src="https://img.shields.io/github/v/release/noirphoria/void-hifi?style=flat-square&color=white&label=Release" alt="Latest Release" /></a>
  <a href="https://github.com/noirphoria/void-hifi/stargazers"><img src="https://img.shields.io/github/stars/noirphoria/void-hifi?style=flat-square&color=ffd43b" alt="GitHub Stars" /></a>
  <a href="https://github.com/noirphoria/void-hifi/releases"><img src="https://img.shields.io/github/downloads/noirphoria/void-hifi/total?style=flat-square&color=51cf66" alt="Downloads" /></a>
  <a href="https://github.com/noirphoria/void-hifi/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/noirphoria/void-hifi/ci.yml?branch=main&style=flat-square&label=CI" alt="CI Status" /></a>
  <img src="https://img.shields.io/badge/Language-100%25_Rust-white?style=flat-square&logo=rust&logoColor=black" alt="100% Rust" />
  <img src="https://img.shields.io/badge/Platform-Windows_%7C_Linux_%7C_macOS-0078D6?style=flat-square" alt="Windows Linux macOS" />
  <img src="https://img.shields.io/badge/License-MIT-success?style=flat-square" alt="MIT License" />
</p>

<p align="center">
  <strong><a href="https://github.com/noirphoria/void-hifi/releases/latest">⬇ Download VOID v1.2.1 (Windows · Linux · macOS)</a></strong>
  &nbsp;•&nbsp;
  <a href="#-whats-new-in-v120">What's New</a>
  &nbsp;•&nbsp;
  <a href="#-why-void">Why VOID?</a>
  &nbsp;•&nbsp;
  <a href="CHANGELOG.md">Changelog</a>
</p>

**VOID** is a lightweight, frameless **Hi-Fi Lossless desktop audio & streaming player** written in **100% pure Rust**. It combines gap-free local lossless playback and **multi-platform streaming (YouTube Music, Spotify, Yandex Music, Tidal, Qobuz)** with a 10-band Biquad DSP equalizer, acoustic headphone/speaker spatial profiles, upgraded **SpicyLyrics** syllable karaoke + `.LRC` / `.TTML` support, a full-resolution OpenGL `GLSL 330` **Diffuse** liquid cover-art shader, **always-on Discord Rich Presence**, **Listening Statistics**, **Ultra Performance & Adaptive FPS**, **Windows / Linux / macOS** support, and built-in privacy-safe **Error Logging & Diagnostics** — all packed into a fast standalone binary with near-zero CPU usage when minimized.

---

## ⚡ Why VOID?

| | **VOID (Pure Rust)** | **Typical Electron / Web Players** |
| :--- | :--- | :--- |
| **Binary / Footprint** | **~10 MB** standalone executable | 250–500+ MB Chromium bundle |
| **Idle / Minimized CPU** | **~0.0% UI CPU** + Adaptive FPS & Ultra Perf mode | Constant background renderer overhead |
| **Audio & DSP** | Native `Symphonia` / `cpal` + **10-band Biquad EQ** + Crossfeed/Wide Stage | WebAudio resampling |
| **Sources** | **Local Lossless** (`FLAC/ALAC/WAV`) + **5 Streaming Services** in one hub | Local-only or single-platform |
| **Visuals & Lyrics** | Native **OpenGL 3.3 Diffuse** shader + **SpicyLyrics** syllable karaoke | Static CSS or external plugins |
| **Privacy** | Local-first, opt-out redacted error logs only | Heavy tracking & telemetry |

---

## 🆕 What's New in v1.2.1

- **Mixed Local + Streaming Playlists & Favorites**: Save individual tracks, full albums, or entire streaming feeds from **YouTube Music, Spotify, Яндекс Музыка, Tidal, and Qobuz** (as well as local albums) directly into the same playlists and Favorites — with cover art and full persistence across restarts.
- **macOS Universal Binary (`arm64` + `x86_64`) & Bundle Hardening**: `VOID.app` now ships with an embedded `AppIcon.icns`, `LSMinimumSystemVersion: 11.0`, and strict ad-hoc `codesign` verification for both Apple Silicon and Intel Macs.
- **Windows Release Hardening**: Embedded PE `VERSIONINFO` metadata, replaced `rundll32.exe` URL launching with native Win32 `ShellExecuteW`, and tuned release symbol settings to reduce false-positive AV warnings.

---

## 🆕 What's New in v1.2.0

- **Multi-Platform Streaming Hub**
  - **YouTube Music**: Fast native InnerTube audio resolver (`~160 ms`), official **Songs-only** search, 50-track infinite pagination, Guest mode, and one-click session auto-connect (including Zen, Firefox, Chrome, Edge, Brave, Opera, Vivaldi, or `cookies.txt`).
  - **Spotify**: RFC 7636 PKCE OAuth2 login, Liked Songs, Search, `open.spotify.com/...` track/album/playlist links, and Guest mode.
  - **Яндекс Музыка, Tidal & Qobuz**: Token/OAuth/Device Flow & email login, Hi-Res FLAC playback (Tidal/Qobuz), and Guest search.
  - **Unified Streaming UI**: `List | Tiles | Compact` views, cover art toggle, infinite scroll pagination, and **pinnable / reorderable / hideable** sidebar tabs.
- **Always-On Discord Rich Presence**: Native IPC integration (`Windows` Named Pipe / `Unix` socket) displaying current track, artist, source/quality badge, cover art with `void_logo` badge, live timestamps, and clickable links.
- **Upgraded SpicyLyrics Karaoke & Search**: Smoother letter-by-letter animation and refined bloom, automatic YouTube title noise cleanup (`(Music Video)`, `[HD]`, etc.), bidirectional Cyrillic ↔ Latin matching, and direct Spotify Track ID fast-path lookup.
- **Listening Statistics Tab**: Tracks total listening time, play counts, and top tracks, artists, albums, and genres.
- **Queue, UX & Fullscreen Improvements**: Right-click **Play Next** & **Add to Queue**, **Confirmation Modals** for destructive resets/deletions, **3-second auto-hiding cursor** in Fullscreen, and `Maximized → Fullscreen` (`F11`/`Esc`) fix.
- **Ultra Performance, Adaptive FPS & Auto-Updater**: One-click **Ultra Performance Mode**, automatic **Adaptive FPS** throttling on static screens, and built-in **GitHub Releases Update Checker**.
- **Cross-Platform Port & Diagnostics**: Linux (MPRIS) and macOS (MediaPlayer/NowPlaying) support with GitHub Actions CI, plus privacy-safe **Error Logging & Diagnostics** (enabled by default, toggleable in Settings, with automatic token/username redaction, 1-click GitHub Issue reporting, and optional Webhook support).

---

## 📸 Screenshots

### Minimalist Monochrome Library (Default Neutral Mode + Cover Art Column)
![VOID Minimalist Monochrome Library](docs/screenshots/01_library_minimal.png)

### Diffuse GLSL Liquid Shader + Word-Synced `.LRC` Karaoke + Solid Wave Visualizer
![VOID Diffuse Fluid Shader & Synced Lyrics](docs/screenshots/02_diffuse_lyrics.png)

### 10-Band Real-Time Biquad DSP Equalizer (`31 Hz – 16 kHz`)
![VOID 10-Band DSP Equalizer](docs/screenshots/03_equalizer_dsp.png)

### Resizable Split-Screen Artists & Albums Browser
![VOID Artists & Albums Split Browser](docs/screenshots/04_artists_split.png)

### Compact Square Pocket MP3 / DAP Mode (`332×412`)
<p align="center">
  <img src="docs/screenshots/05_mini_pocket_dap.png" width="332" alt="VOID Pocket DAP Mini Player" />
</p>

---

## ✨ Key Features

- **Pure-Rust Lossless Audio Engine (`Symphonia` + `cpal` / WASAPI)**
  - Native decoding for `FLAC`, `WAV`, `ALAC`, `AIFF`, `APE`, `WV`, `OPUS`, `OGG`, `MP3`, and `AAC` / `M4A`.
  - Instant track switching with off-thread metadata/artwork/lyrics loading (zero UI micro-freezes) and hot-swappable audio output devices.
- **Neutral First Launch & Atomic Persistence**
  - Starts completely clean, monochrome, and minimal on first run — all optional visual shaders, badges, EQ, and tactile click sounds default to **OFF / neutral** until you enable them.
  - Settings, EQ curves, playlists, favorites, and custom compartment sizes save atomically to `%APPDATA%\VoidHiFiPlayer\settings_v2.json`.
- **Freely Movable & Resizable Compartments**
  - Drag any internal border to resize the **Sidebar width**, **Top Bar height**, **Player Deck height**, or **Artists / Albums split ratio** (double-click any border to reset).
  - Dock the **Sidebar** on the **Left or Right**, and dock the **Player Deck** at the **Bottom or Top** (drag the compartment grip across the window, right-click any divider, or toggle in Settings).
- **Per-Pixel OpenGL `Diffuse` Fluid Shader**
  - Extracts key palette colors from the playing album's cover art and renders a full-resolution `#version 330 core` domain-warped FBM liquid plasma background with **Blur** and **Fluted Glass** modes, **Live Beats** bass reactivity, and **Gaussian Bloom**.
- **4-Style Live Frequency Visualizer & Dynamic Cover Border**
  - Pre-allocated `2048`-point Hann-windowed FFT spectrum rendered directly onto the seek bar with **4 selectable styles** (*Solid Wave*, *Spectrum Bars*, *Mirror Pulse*, *Dot Matrix*), adjustable sensitivity, optional playhead dot toggle, and an animated cover-colored perimeter border.
- **10-Band Real-Time DSP Equalizer & Acoustic Spatial Profiles**
  - Cascaded biquad peaking/shelving filters (`31 Hz` to `16 kHz`) with preamp gain (`-12 dB` to `+6 dB`), spring-animated faders, smooth frequency response curve, and built-in audiophile presets (*Flat*, *Bass+*, *Electronic*, *Rock*, *Vocal*, *Warm Night*, *Air / Treble*, *Harman V*, *Custom*).
  - Dedicated real-time DSP acoustic output modes: **Direct (Bit-Clean)**, **Headphones (Bauer Binaural Crossfeed `700 Hz` + `0.26 ms` ITD)**, and **Speakers (Mid/Side Spatial Stage Widening)**.
- **Built-In SpicyLyrics Syllable Karaoke, Split Karaoke Stage (`K`) & `.TTML` / `.LRC`**
  - Automatic cloud lookup and background library scanning via **SpicyLyrics** (no manual API key setup required), with seamless fallback to local `.ttml` / `.lrc` sidecars and embedded `FLAC` / `ID3` tags.
  - Authentic continuous `0.882em` linear-gradient word/syllable sweep, spring syllable lift, letter-by-letter held-note swell & glow, duet right-alignment (`OppositeAligned`), secondary `.bg-line` vocals, depth-of-field inactive line blur, and animated musical interlude dots (`• • •`).
  - Dedicated **Split Karaoke Mode (`K`)** with vertically centered artwork/transport + `"Up Next"` card on one side and full-height syllable karaoke on the opposite side.
- **Spotify-Style Playlists & Smart Multi-Artist Library**
  - Rich playlist hero headers with `108×108` cover art (auto-inherited from the 1st track or custom uploaded image), live track count & total duration stats, inline quick-search track adder, editable title/details, custom vs. sorted track order, and **Drag & Drop** from any track list onto sidebar playlists.
  - Switch seamlessly between **List** (with optional cover thumbnails), **Tiles**, and **Compact** views, with multi-artist collaboration normalization (`;`, `/`, `feat.`, `ft.`).
- **Multi-Platform Streaming & Customizable Sidebar**
  - Built-in Streaming Hub supporting **YouTube Music**, **Spotify**, **Яндекс Музыка**, **Tidal**, and **Qobuz** with both **Account Login** (OAuth2 PKCE / Device Flow / Browser cookies including Zen) and **Guest Mode**, `List | Tiles | Compact` views, infinite 50-track pagination, and pinnable, reorderable, hideable sidebar tabs.
- **Listening Statistics, Discord Rich Presence & Built-In Diagnostics**
  - Dedicated **Statistics** tab tracking listening time, play counts, and top tracks, artists, albums, and genres.
  - Always-on native **Discord Rich Presence** with track/artist/source metadata, album artwork, and live timestamps.
  - Built-in **GitHub Releases Update Checker**, **Ultra Performance Mode**, **Adaptive FPS**, and privacy-safe **Error Logging & Diagnostics** (enabled by default, toggleable in Settings, with automatic token/username redaction).
- **Windows Taskbar Toolbar, SMTC, Linux MPRIS, macOS NowPlaying & Global Media Keys**
  - Spotify-style Windows Taskbar hover preview buttons: `[⊕ / ✓ Favorite] [⏮ Prev] [▶ / ⏸ Play/Pause] [⏭ Next]`.
  - Native Windows Media Flyout (`SystemMediaTransportControls`), radial volume HUD, auto-hiding chrome in Fullscreen (`3s`) and Pocket Mini Mode, and global hardware media key support even when minimized (`~0.0%` UI CPU).
- **Bilingual UI, Full Glass Transparency & 10 Curated Fonts**
  - Built-in **English** and **Russian** localization, full `0%–100%` glass panel opacity, Always-on-Top pin (`📌`), Pocket DAP Mini Mode (`▣`), mouse side-button (`Back` / `Forward`) navigation history, and **10 font presets** including embedded **Nothing Dot (`NDot`)**.

---

## 🚀 Download & Quick Start

### Option 1 — Prebuilt Releases (Windows, Linux & macOS)
1. Download the archive for your OS from the [**Releases**](https://github.com/noirphoria/void-hifi/releases) page:
   - **Windows x64**: **`VOID-HiFi-v1.2.1-win64.zip`** (standalone `void_hifi.exe`, no installer required)
   - **Linux x64**: **`VOID-HiFi-v1.2.1-linux-x64.tar.gz`** (`void_hifi` + `.desktop` launcher + icon)
   - **macOS (Universal: Apple Silicon + Intel)**: **`VOID-HiFi-v1.2.1-macos.zip`** (`VOID.app` bundle)
2. Extract and run — no installer required!

> **First-launch notes for unsigned open-source builds:**
> - **macOS:** Because VOID is not notarized with a paid Apple Developer ID, Gatekeeper may warn *"app is damaged"* or *"unidentified developer"* after downloading via browser. Clear the browser quarantine flag once in Terminal and open normally:
>   ```bash
>   xattr -cr ~/Downloads/VOID.app
>   ```
> - **Windows:** Unsigned open-source binaries may trigger a Windows SmartScreen prompt on first launch (*More info → Run anyway*). You can also verify the source or build locally in one command via Option 2 below.

### Option 2 — Build from Source (Windows, Linux & macOS)

Prerequisites: [Rust toolchain](https://rustup.rs/) (`1.80+`).

On **Linux** (Ubuntu/Debian), install audio & windowing dev libraries first:
```bash
sudo apt-get install -y libasound2-dev libgtk-3-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libgl1-mesa-dev
```

Build and run on any OS:
```bash
git clone https://github.com/noirphoria/void-hifi.git
cd void-hifi
cargo run --release
```

Run the test suite:

```bash
cargo test
```

The optimized standalone binary will be produced at `target/release/void_hifi.exe` (Windows) or `target/release/void_hifi` (Linux / macOS). On macOS, you can also package a `.app` bundle via `./packaging/macos/bundle_app.sh`.

---

## ⌨️ Keyboard & Mouse Shortcuts

| Input | Action |
| :--- | :--- |
| `Space` | Play / Pause |
| `Media Play/Pause`, `Next`, `Prev`, `Stop` | Global hardware media transport keys (works in background) |
| `←` / `→` | Seek `-5s` / `+5s` |
| `↑` / `↓` or `Mouse Wheel` on volume / Mini Player | Adjust volume `±5%` |
| `M` | Mute / Unmute |
| `K` | Toggle Split Karaoke Mode |
| `Tab` | Toggle collapsible Sidebar (or exit Split Karaoke Mode) |
| `Mouse Back / Forward` (`Alt + ← / →`) | Step backward / forward through navigation history |
| `Right-click Search Bar` | Instantly clear search query |
| `Ctrl + Mouse Wheel` on Bottom Cover | Resize bottom player deck cover art live |
| `F11` / `Esc` | Toggle Fullscreen |
| `Drag compartment border` | Resize Sidebar, Top Bar, Player Deck, or Artists/Albums split |
| `Double-click compartment border` | Reset that compartment's size to default |
| `Right-click compartment border` | Move Sidebar (`Left`/`Right`), Player Deck (`Bottom`/`Top`), or reset layout |

---

## 🗂️ Project Architecture

```text
src/
├── main.rs            # Frameless transparent viewport bootstrap, panic hook & CLI flags
├── app.rs             # Main UI workspace, movable/resizable compartments, streaming views & spring animations
├── config.rs          # Neutral defaults & atomic settings_v2.json / library_cache_v2.json persistence
├── models.rs          # Track, Playlist, ViewMode, SortField & multi-artist tag normalization
├── scanner.rs         # Parallel WalkDir + Lofty metadata/artwork scanner
├── lyrics.rs          # SpicyLyrics cloud client, Cyrillic/Latin matching, .TTML / .LRC & word-span sync
├── stats.rs           # Listening statistics aggregation & persistence
├── discord_rpc.rs     # Native Discord IPC Rich Presence client (Windows Named Pipe / Unix socket)
├── error_log.rs       # Privacy-safe error & crash logger, sanitizer, GitHub Issue & Webhook reporter
├── updater.rs         # Automatic & manual GitHub Releases update checker
├── i18n.rs            # Full English & Russian localization + typography presets
├── taskbar.rs         # Win32 taskbar buttons, SMTC, Linux MPRIS & macOS media controls
├── streaming/
│   ├── mod.rs         # Streaming module exports
│   ├── ytmusic.rs     # Fast native InnerTube audio resolver, Songs-only search & browser/cookie auth
│   ├── spotify.rs     # Spotify PKCE OAuth2, Web API & Guest embed search
│   └── providers.rs   # Unified Yandex Music, Tidal & Qobuz API clients
├── audio/
│   ├── engine.rs      # Symphonia decoder, ffmpeg streaming pipe, cpal/WASAPI stream & UI click synth
│   ├── eq.rs          # 10-band cascaded Biquad DSP equalizer & presets
│   ├── spatial.rs     # Acoustic spatial DSP profiles (Direct, Headphones Crossfeed, Speakers Wide Stage)
│   ├── spectrum.rs    # Lock-free ring tap & 2048-pt Hann FFT analyzer
│   └── waveform.rs    # Audio peak envelope extractor
└── ui/
    ├── mod.rs         # Monochrome theme, Gaussian bloom helpers, custom sliders & frameless resize
    ├── diffuse.rs     # Native OpenGL #version 330 core Diffuse fluid fragment shader & palette extractor
    ├── visualizer.rs  # Continuous solid wave frequency visualizer on the seek bar
    └── icons.rs       # Crisp vector-painted UI, streaming & transport iconography
```

---

## 💬 Feedback & Discussions

Have feature ideas, audio/UI feedback, or want to share your custom layout setups?
- Star the repo if you enjoy VOID — it helps more Rust & Hi-Fi enthusiasts discover the project!
- Join [**GitHub Discussions**](https://github.com/noirphoria/void-hifi/discussions) to leave comments, suggestions, and general feedback.
- Open an [**Issue**](https://github.com/noirphoria/void-hifi/issues/new/choose) to report bugs or request features.
- Read the full version history in [**CHANGELOG.md**](CHANGELOG.md).

---

## 🙏 Acknowledgements

- [**Spikerko / Spicy Lyrics**](https://github.com/spikerko/spicy-lyrics) — Thank you for the inspiring word-synced karaoke aesthetics, syllable sweep choreography, and the SpicyLyrics API.

---

## 📄 License

Released under the [MIT License](LICENSE).
