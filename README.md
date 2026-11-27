# ✦ VOID — Minimalist Hi-Fi Lossless Audio Player in Rust

<p align="center">
  <img src="https://img.shields.io/badge/Language-100%25_Rust-white?style=flat-square&logo=rust&logoColor=black" alt="100% Rust" />
  <img src="https://img.shields.io/badge/Audio-FLAC_%7C_WAV_%7C_ALAC_%7C_Hi--Res-222228?style=flat-square" alt="Lossless Audio" />
  <img src="https://img.shields.io/badge/Shader-OpenGL_3.3_Diffuse_Fluid-4c2a85?style=flat-square" alt="GLSL Shader" />
  <img src="https://img.shields.io/badge/Platform-Windows_x64-0078D6?style=flat-square&logo=windows" alt="Windows" />
  <img src="https://img.shields.io/badge/License-MIT-success?style=flat-square" alt="MIT License" />
</p>

**VOID** is a lightweight, frameless **Hi-Fi Lossless desktop music player** written in **100% pure Rust**. It combines gap-free lossless audio decoding, a 10-band Biquad DSP equalizer, acoustic headphone/speaker spatial profiles, built-in **SpicyLyrics** syllable-swept karaoke + `.LRC` / `.TTML` support, a full-resolution OpenGL `GLSL 330` **Diffuse** liquid cover-art shader, Spotify-style playlist management, freely movable/resizable UI compartments, and native Windows Taskbar + hardware media key integration — all packed into a single **~10 MB standalone `.exe`** with near-zero CPU usage when minimized.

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
- **Windows Taskbar Toolbar, SMTC & Global Media Keys**
  - Spotify-style Windows Taskbar hover preview buttons: `[⊕ / ✓ Favorite] [⏮ Prev] [▶ / ⏸ Play/Pause] [⏭ Next]`.
  - Native Windows Media Flyout (`SystemMediaTransportControls`), radial volume HUD, auto-hiding chrome in Fullscreen (`3s`) and Pocket Mini Mode, and global hardware media key support even when minimized (`~0.0%` UI CPU).
- **Bilingual UI, Full Glass Transparency & 10 Curated Fonts**
  - Built-in **English** and **Russian** localization, full `0%–100%` glass panel opacity, Always-on-Top pin (`📌`), Pocket DAP Mini Mode (`▣`), mouse side-button (`Back` / `Forward`) navigation history, and **10 font presets** including embedded **Nothing Dot (`NDot`)**.

---

## 🚀 Download & Quick Start

### Option 1 — Prebuilt Standalone `.exe` (Windows x64)
1. Download **`void_hifi.exe`** (or **`VOID-HiFi-v1.1.0-win64.zip`**) from the [**Releases**](https://github.com/noirphoria/void-hifi/releases) page.
2. Run `void_hifi.exe` — no installer or external DLLs required.
3. Choose your music folder (or open individual audio files) and enjoy!

### Option 2 — Build from Source (Rust)

Prerequisites: [Rust toolchain](https://rustup.rs/) (`1.80+`, Windows x64 MSVC or GNU).

```bash
git clone https://github.com/noirphoria/void-hifi.git
cd void-hifi
cargo run --release
```

Run the test suite:

```bash
cargo test
```

The optimized standalone binary will be produced at `target/release/void_hifi.exe`.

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
├── main.rs            # Frameless transparent viewport bootstrap & CLI flags
├── app.rs             # Main UI workspace, movable/resizable compartments, spring animations
├── config.rs          # Neutral defaults & atomic settings_v2.json / library_cache_v2.json persistence
├── models.rs          # Track, Playlist, ViewMode, SortField & multi-artist tag normalization
├── scanner.rs         # Parallel WalkDir + Lofty metadata/artwork scanner
├── lyrics.rs          # Sidecar & embedded FLAC/ID3 .LRC parser, CP1251 fallback & word-span sync
├── i18n.rs            # Full English & Russian localization + typography presets
├── taskbar.rs         # Win32 ITaskbarList3 thumbnail buttons, SMTC flyout & global media keys
├── audio/
│   ├── engine.rs      # Symphonia decoder thread, cpal/WASAPI stream, latency clock & UI click synth
│   ├── eq.rs          # 10-band cascaded Biquad DSP equalizer & presets
│   ├── spectrum.rs    # Lock-free ring tap & 2048-pt Hann FFT analyzer
│   └── waveform.rs    # Audio peak envelope extractor
└── ui/
    ├── mod.rs         # Monochrome theme, Gaussian bloom helpers, custom sliders & frameless resize
    ├── diffuse.rs     # Native OpenGL #version 330 core Diffuse fluid fragment shader & palette extractor
    ├── visualizer.rs  # Continuous solid wave frequency visualizer on the seek bar
    └── icons.rs       # Crisp vector-painted UI & transport iconography
```

---

## 💬 Feedback & Discussions

Have feature ideas, audio/UI feedback, or want to share your custom layout setups?
- Join [**GitHub Discussions**](https://github.com/noirphoria/void-hifi/discussions) to leave comments, suggestions, and general feedback.
- Open an [**Issue**](https://github.com/noirphoria/void-hifi/issues) to report bugs.

---

## 📄 License

Released under the [MIT License](LICENSE).
