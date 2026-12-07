<p align="center">
  <img src="assets/void_logo_512.png" width="88" alt="VOID Logo" />
</p>

<h1 align="center">✦ VOID v1.3 - Hi-Fi Lossless Audio & Streaming Player</h1>

<p align="center">
  <a href="https://github.com/noirphoria/void-hifi/releases/latest"><img src="https://img.shields.io/github/v/release/noirphoria/void-hifi?style=flat-square&color=white&label=Release" alt="Latest Release" /></a>
  <a href="https://github.com/noirphoria/void-hifi/stargazers"><img src="https://img.shields.io/github/stars/noirphoria/void-hifi?style=flat-square&color=ffd43b" alt="GitHub Stars" /></a>
  <a href="https://github.com/noirphoria/void-hifi/releases"><img src="https://img.shields.io/github/downloads/noirphoria/void-hifi/total?style=flat-square&color=51cf66" alt="Downloads" /></a>
  <a href="https://github.com/noirphoria/void-hifi/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/noirphoria/void-hifi/ci.yml?branch=main&style=flat-square&label=CI" alt="CI Status" /></a>
  <img src="https://img.shields.io/badge/Language-100%25_Rust-white?style=flat-square&logo=rust&logoColor=black" alt="100% Rust" />
  <img src="https://img.shields.io/badge/GPU-wgpu_(DX12_%7C_Vulkan_%7C_Metal)-7c5cff?style=flat-square" alt="wgpu DX12 Vulkan Metal" />
  <img src="https://img.shields.io/badge/Platform-Windows_%7C_Linux_%7C_macOS-0078D6?style=flat-square" alt="Windows Linux macOS" />
  <img src="https://img.shields.io/badge/License-MIT-success?style=flat-square" alt="MIT License" />
</p>

<p align="center">
  <strong><a href="https://github.com/noirphoria/void-hifi/releases/latest">⬇ Download VOID v1.3 (Windows · Linux · macOS)</a></strong>
  &nbsp;•&nbsp;
  <a href="#-whats-new-in-v13">What's New in v1.3</a>
  &nbsp;•&nbsp;
  <a href="#-resource-consumption--performance">Resource Stats</a>
  &nbsp;•&nbsp;
  <a href="#-screenshots">Screenshots</a>
  &nbsp;•&nbsp;
  <a href="CHANGELOG.md">Changelog</a>
</p>

**VOID v1.3** is a frameless, ultra-efficient **Hi-Fi Lossless desktop audio & streaming player** written in **100% pure Rust** and powered by a custom **`wgpu` Layer-Split GPU Compositor** (`DX12` / `Vulkan` / `Metal`). It unites bit-clean local lossless playback (`FLAC`, `ALAC`, `WAV`, `APE`, `WV`, `OPUS`, `MP3`, `AAC`) and **5 streaming services (YouTube Music, Spotify, Yandex Music, Tidal, Qobuz)** with a **10-band Biquad DSP equalizer**, **acoustic spatial profiles**, **5-pass GPU SpicyLyrics syllable karaoke**, velvety **WGSL Diffuse fluid shaders** with **Live Beats** kick reactivity across every mode, **GPU Motion Blur**, **Discord Rich Presence**, and **Listening Statistics** - all inside a single standalone executable with minimal CPU and RAM footprint.

---

## ⚡ Core Strengths & Why VOID?

| Capability | **VOID v1.3 (Pure Rust + wgpu)** | **Typical Electron / Web Players** |
| :--- | :--- | :--- |
| **Rendering Pipeline** | Native **`wgpu` (`DX12` / `Vulkan` / `Metal`)** + **Layer Split** offscreen UI cache | Chromium DOM + software/compositor overhead |
| **Standalone Footprint** | **~18.7 MB** single executable (no installer, no runtime) | 250-500+ MB Chromium bundle |
| **CPU Usage (Open / Idle)** | **~0.6% CPU** open, **~0.0% UI CPU** minimized/tray | Constant 3-10% background renderer load |
| **Memory (Working Set)** | **~19-20 MB** active working set (`mimalloc`) | 300-800+ MB RAM |
| **Audio & DSP Engine** | Native `Symphonia` + `cpal` (`f32` DSP, **10-band Biquad EQ**, Crossfeed, Wide Stage, ReplayGain, Gapless) | Browser WebAudio resampling |
| **Music Sources** | **Local Lossless** + **YouTube Music, Spotify, Yandex Music, Tidal, Qobuz** in unified playlists | Local-only or locked to one platform |
| **Visuals & Karaoke** | **WGSL Diffuse** (Blur / Soft / Fluted Glass), **Live Beats**, **GPU Motion Blur**, **SpicyLyrics** syllable karaoke | Static CSS or heavy third-party plugins |
| **Privacy & Reliability** | Local-first atomic storage, DLL search-order hardening, opt-out redacted logs | Heavy tracking & telemetry |

---

## 📊 Resource Consumption & Performance

Measured on Windows 11 (`Intel Core i5-11400F`, 12 logical threads, release build `void_hifi.exe`, `18.7 MB` standalone binary):

| Operating Mode | CPU Usage | RAM (Working Set) | GPU / Frame Pacing |
| :--- | :--- | :--- | :--- |
| **Minimized / Hidden in Tray** | **~0.0% UI CPU** | **~19 MB** | GPU rendering skipped completely (`0 FPS` while occluded/minimized) |
| **Open Window (Idle Library)** | **~0.6% CPU** | **~19-20 MB** | Static UI cached in `ui_layer`; zero redundant CPU layout passes |
| **Active Playback (Library + Diffuse + Live Beats + Visualizer)** | **Low (~1 Hz UI sync)** | **~20-45 MB** | **Layer Split**: GPU renders shaders, 32-band visualizer & Live Beats at **40 FPS** while CPU UI stays asleep |
| **Split Karaoke Mode (`K`)** | **Smooth native pacing** | **~30-60 MB** | Unlocked to **monitor refresh rate (`VSync FIFO`)** for silky 5-pass DoF blur & word-level sweeps |
| **Ultra Performance Mode** | **Minimal** | **~19 MB** | Disables optional shaders, bloom & FFT for battery-first laptops |

---

## 🆕 What's New in v1.3

- **🚀 Native `wgpu` Layer-Split GPU Compositor (`DX12` / `Vulkan` / `Metal`)**
  - Replaced OpenGL/eframe with a custom `winit` + `wgpu` compositor that caches the `egui` UI in an offscreen layer and runs all visual effects (Diffuse fluid, Soft cover aurora, Fluted Glass, Library Glow, Custom Wallpaper, 3D Starfield, 4-style FFT Visualizer, Dynamic Cover Border, and Playhead Glide) directly on the GPU.
  - Added `mimalloc` allocator, dedicated lock-free `void-fft-worker` thread, GPU cover-art **Thumbnail Atlas**, and Windows `System32` DLL search-order hardening (prevents external proxy DLLs like OptiScaler from breaking GPU startup).
- **🥁 Rebuilt Live Beats Engine (Every Mode)**
  - Fixed FFT activation and eliminated CPU-to-GPU state resets in Layer Split so beat physics run smoothly at full GPU framerate.
  - Added onset-transient kick detection (`BeatReactiveState`) with slow bass-floor tracking and underdamped spring bounce across **Diffuse Blur**, **Soft**, **Fluted Glass** (live rib refraction & sheen), **Library Ambient Glow**, **Custom Wallpaper**, **Dynamic Cover Border**, and **Cover Art Bounce** (Karaoke, Now Playing, Mini Player).
- **🌊 Artifact-Free Velvety Diffuse & High-FPS Karaoke**
  - Fixed floating-point hash discontinuities in `DIFFUSE_FLUID_WGSL` so **Blur** mode renders smooth billowing velvet folds with zero sharp shard seams.
  - Unlocked **SpicyLyrics Karaoke** to native monitor refresh rate (`VSync FIFO`) with crisp 13-tap GPU depth-of-field blur, letter glow, and working directional **GPU Motion Blur**.
- **🎨 Polished Menus & Readability**
  - Redesigned **Settings**, **Statistics**, **Songs List**, **Karaoke Details Bento**, and **Queue Drawer** (improved default backdrop opacity so queued tracks stay legible over bright covers).

---

## 📸 Screenshots

### Library & Albums Overview (Ambient Glow + Hero Card + Compact Floating Deck)
![VOID Library & Albums](docs/screenshots/01_library_minimal.png)

### Diffuse WGSL Fluid Shader + Word-Synced SpicyLyrics Karaoke + Live Visualizer
![VOID Diffuse Fluid & Synced Karaoke](docs/screenshots/02_diffuse_lyrics.png)

### 10-Band Real-Time Biquad DSP Equalizer (`31 Hz - 16 kHz`)
![VOID 10-Band DSP Equalizer](docs/screenshots/03_equalizer_dsp.png)

### Resizable Split-Screen Artists & Albums Browser
![VOID Artists & Albums Split Browser](docs/screenshots/04_artists_split.png)

### Karaoke Details Bento Cockpit
![VOID Karaoke Details](docs/screenshots/05_karaoke_details.png)

### Full-Height Songs List View
![VOID Songs List](docs/screenshots/06_songs_list.png)

### Listening Statistics Stage
![VOID Listening Statistics](docs/screenshots/07_statistics.png)

### Redesigned Settings Menu (Presets, Appearance, Diffuse & Audio)
![VOID Settings Menu](docs/screenshots/08_settings.png)

### Compact Square Pocket MP3 / DAP Mode (`332x412`)
<p align="center">
  <img src="docs/screenshots/09_mini_pocket_dap.png" width="332" alt="VOID Pocket DAP Mini Player" />
</p>

---

## ✨ Key Features

- **Pure-Rust Lossless Audio Engine (`Symphonia` + `cpal` / WASAPI / CoreAudio / ALSA)**
  - Native decoding for `FLAC`, `WAV`, `ALAC`, `AIFF`, `APE`, `WV`, `OPUS`, `OGG`, `MP3`, and `AAC` / `M4A`.
  - Instant track switching with off-thread metadata/artwork/lyrics loading, gapless playback, crossfade, ReplayGain loudness normalization, and hot-swappable output devices.
- **WGSL Diffuse Shaders, Live Beats & 4-Style Live Visualizer**
  - Extracts album cover palettes and renders domain-warped fluid plasma (**Blur**, **Soft**, **Fluted Glass**) or **Custom Wallpapers** with **Live Beats**, **Gaussian Bloom**, **GPU Motion Blur**, and **3D Parallax Starfield**.
  - Pre-allocated `2048`-point Hann-windowed background FFT driving **4 seek-bar visualizer styles** (*Solid Wave*, *Spectrum Bars*, *Mirror Pulse*, *Dot Matrix*) and an animated cover-colored perimeter border.
- **10-Band Real-Time DSP Equalizer & Acoustic Spatial Profiles**
  - Cascaded biquad peaking/shelving filters (`31 Hz` to `16 kHz`) with preamp (`-12 dB` to `+6 dB`), spring faders, frequency curve, and built-in audiophile presets (*Flat*, *Bass+*, *Electronic*, *Rock*, *Vocal*, *Warm Night*, *Air / Treble*, *Harman V*, *Custom*).
  - Spatial DSP modes: **Direct (Bit-Clean)**, **Headphones (Bauer Binaural Crossfeed `700 Hz` + `0.26 ms` ITD)**, and **Speakers (Mid/Side Wide Stage)**.
- **SpicyLyrics Syllable Karaoke (`K`) & `.TTML` / `.LRC`**
  - Automatic cloud lookup + local `.ttml` / `.lrc` sidecars and embedded tags, with syllable sweep, spring word bounce, duet alignment, background vocals, GPU depth-of-field blur, and musical interlude dots.
- **Multi-Platform Streaming Hub & Unified Playlists**
  - Integrated **YouTube Music** (Google OAuth2 PKCE + `cookies.txt` + zero-`ffmpeg` HTTP streaming + Guest mode), **Spotify** (PKCE OAuth2 + direct links), **Yandex Music**, **Tidal** (Hi-Res FLAC), and **Qobuz** - mix local and streaming tracks in the same playlists and Favorites.
- **Freely Resizable & Dockable Layout + OS Integrations**
  - Drag any internal border to resize Sidebar, Top Bar, Player Deck, or Split views; dock Sidebar Left/Right and Deck Top/Bottom; full `0%-100%` glass opacity and **10 curated fonts** including embedded **Nothing Dot (`NDot`)**.
  - Native **Windows Taskbar Toolbar & SMTC**, **macOS native traffic lights & NowPlaying**, **Linux MPRIS**, **Discord Rich Presence**, **Bilingual EN/RU UI**, **GitHub Releases Auto-Updater**, and **Privacy-Safe Error Logging**.

---

## 🚀 Download & Quick Start

### Option 1 - Prebuilt Releases (Windows, Linux & macOS)
1. Download the archive for your OS from the [**Releases**](https://github.com/noirphoria/void-hifi/releases) page:
   - **Windows x64**: **`VOID-HiFi-v1.3.0-win64.zip`** (standalone `void_hifi.exe`, no installer required)
   - **Linux x64**: **`VOID-HiFi-v1.3.0-linux-x64.tar.gz`** (`void_hifi` + `.desktop` launcher + icon)
   - **macOS (Universal: Apple Silicon + Intel)**: **`VOID-HiFi-v1.3.0-macos.zip`** (`VOID.app` bundle)
2. Extract and run - no installer required.

**One-line macOS Terminal install (clears browser quarantine automatically):**
```bash
curl -L -o /tmp/VOID.zip "https://github.com/noirphoria/void-hifi/releases/download/v1.3.0/VOID-HiFi-v1.3.0-macos.zip" && rm -rf /Applications/VOID.app && ditto -xk /tmp/VOID.zip /Applications && xattr -cr /Applications/VOID.app && rm -f /tmp/VOID.zip && open /Applications/VOID.app
```

> **First-launch notes for unsigned open-source builds:**
> - **macOS:** Run `xattr -cr ~/Downloads/VOID.app` once in Terminal to clear the browser quarantine flag.
> - **Windows:** SmartScreen may prompt on first launch (*More info -> Run anyway*), or you can build locally from source in one command below.

### Option 2 - Build from Source (Windows, Linux & macOS)

Prerequisites: [Rust toolchain](https://rustup.rs/) (`1.80+`).

On **Linux** (Ubuntu/Debian), install audio & windowing dev libraries first:
```bash
sudo apt-get install -y libasound2-dev libgtk-3-dev libx11-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libgl1-mesa-dev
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
├── main.rs            # Entry point, mimalloc, DLL search-order hardening & CLI flags
├── app.rs             # Main UI workspace, movable/resizable compartments, streaming views & springs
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
├── taskbar_widget.rs  # Compact desktop/taskbar media widget
├── gpu/
│   ├── runner.rs      # winit 0.30 event loop, adaptive FPS & Layer-Split scheduler
│   ├── compositor.rs  # wgpu 24 multi-pass compositor (Diffuse FBO, UI cache, Karaoke blur, Overlays)
│   ├── shaders.rs     # WGSL shaders (Diffuse Fluid/Soft, Bg Composite, Motion Blur, Cover Border, Visualizer)
│   └── scene.rs       # CPU-to-GPU scene snapshot structs
├── streaming/
│   ├── mod.rs         # Streaming module exports
│   ├── ytmusic.rs     # Fast native InnerTube audio resolver, Songs-only search & OAuth/cookie auth
│   ├── spotify.rs     # Spotify PKCE OAuth2, Web API & Guest embed search
│   └── providers.rs   # Unified Yandex Music, Tidal & Qobuz API clients
├── audio/
│   ├── engine.rs      # Symphonia decoder, streaming pipe, cpal/WASAPI stream & UI click synth
│   ├── eq.rs          # 10-band cascaded Biquad DSP equalizer & presets
│   ├── spatial.rs     # Acoustic spatial DSP profiles (Direct, Headphones Crossfeed, Speakers Wide Stage)
│   ├── spectrum.rs    # Lock-free ring tap, background 2048-pt FFT worker & BeatReactiveState
│   └── waveform.rs    # Audio peak envelope extractor
└── ui/
    ├── mod.rs         # Monochrome theme, Gaussian bloom helpers, custom sliders & frameless resize
    ├── diffuse.rs     # Palette extraction & GPU uniform exporter for Diffuse shaders
    ├── spicy_karaoke.rs # Word/syllable karaoke layout cache & animation choreography
    ├── thumb_atlas.rs # Packed GPU cover-art thumbnail atlas
    ├── redesign.rs    # Refreshed UI panels & controls
    ├── visualizer.rs  # Live seek-bar visualizer interaction & styling
    └── icons.rs       # Crisp vector-painted UI, streaming & transport iconography
```

---

## 💬 Feedback & Discussions

- Star the repo if you enjoy VOID!
- Join [**GitHub Discussions**](https://github.com/noirphoria/void-hifi/discussions) for ideas, setups, and feedback.
- Open an [**Issue**](https://github.com/noirphoria/void-hifi/issues/new/choose) to report bugs or request features.
- Read the full release history in [**CHANGELOG.md**](CHANGELOG.md).

---

## 🙏 Acknowledgements

- [**Spikerko / Spicy Lyrics**](https://github.com/spikerko/spicy-lyrics) - Thank you for the inspiring word-synced karaoke aesthetics, syllable sweep choreography, and the SpicyLyrics API.

---

## 📄 License

Released under the [MIT License](LICENSE).
