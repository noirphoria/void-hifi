<p align="center">
  <img src="assets/void_logo_512.png" width="88" alt="VOID Logo" />
</p>

<h1 align="center">✦ VOID v1.4 - Hi-Fi Lossless Audio & Streaming Player</h1>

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
  <strong><a href="https://github.com/noirphoria/void-hifi/releases/latest">⬇ Download VOID v1.4.0 (Windows · Linux · macOS)</a></strong>
  &nbsp;•&nbsp;
  <a href="#-whats-new-in-v14">What's New in v1.4</a>
  &nbsp;•&nbsp;
  <a href="#-resource-consumption--performance">Resource Stats</a>
  &nbsp;•&nbsp;
  <a href="#-screenshots">Screenshots</a>
  &nbsp;•&nbsp;
  <a href="CHANGELOG.md">Changelog</a>
</p>

**VOID v1.4** is a frameless, ultra-efficient **Hi-Fi Lossless desktop audio & streaming player** written in **100% pure Rust** and powered by a custom **`wgpu` Layer-Split GPU Compositor** (`DX12` / `Vulkan` / `OpenGL` / `Metal`). It unites bit-clean local lossless playback (`FLAC`, `ALAC`, `WAV`, `APE`, `WV`, `OPUS`, `MP3`, `AAC`) and **6 streaming sources (YouTube Music, Spotify, Yandex Music, Tidal, Qobuz, OpenSubsonic / Navidrome)** with **Global Quality-Ranked Search**, a **10-band Biquad DSP Equalizer + 78-Model AutoEQ Headphone Database**, **Honest Signal Path telemetry**, **Last.fm & ListenBrainz Scrobbling**, **Spicy Lyrics Bloom letter-by-letter karaoke**, seamless **3-fetch WGSL Diffuse shaders** with **BPM-adaptive Live Beats**, **Command Palette (`Ctrl+K`)**, **Discord Rich Presence**, and **Hi-Fi Listening Statistics** - all inside a single standalone executable with minimal CPU, GPU, and RAM footprint.

---

## ⚡ Core Strengths & Why VOID?

| Capability | **VOID v1.4 (Pure Rust + wgpu)** | **Typical Electron / Web Players** |
| :--- | :--- | :--- |
| **Rendering Pipeline** | Native **`wgpu` (`DX12` / `Vulkan` / `Metal`)** + **Layer Split** offscreen UI cache | Chromium DOM + software/compositor overhead |
| **Standalone Footprint** | **~24 MB** single executable (pure-Rust TLS/HTTP, zero runtime) | 250-500+ MB Chromium bundle |
| **CPU Usage (Open / Idle)** | **~0.6% CPU** open, **~0.0% UI CPU** minimized/tray, rapid-skip coalescing | Constant 3-10% background renderer load |
| **Memory (Working Set)** | **~20-45 MB** with per-track `mimalloc` reclamation (`mi_collect`) | 300-800+ MB RAM, unbounded growth |
| **Audio & DSP Engine** | `Symphonia` + `cpal` (`f32` DSP, **10-band EQ**, **78 AutoEQ models**, Auto-Preamp, A/B, Spatial, ReplayGain, Gapless, Hot-Plug Reconnect) | Browser WebAudio resampling |
| **Music & Global Search** | **Local Lossless** + **Qobuz, Tidal, OpenSubsonic/Navidrome, Yandex Music, YouTube Music, Spotify** ranked best-quality-first | Local-only or locked to one platform |
| **Karaoke & Visuals** | **Spicy Lyrics Bloom** per-letter GPU karaoke, seamless **64x64 pre-blurred Diffuse**, **BPM-adaptive Live Beats**, **GPU Motion Blur** | Static CSS or heavy third-party plugins |
| **Networking & Privacy** | Pure-Rust `ureq` + `rustls` (zero `curl` subprocesses), `0o600` Unix config perms, local-first storage, redacted logs | Heavy telemetry & external wrappers |

---

## 📊 Resource Consumption & Performance

Measured on Windows 11 (`Intel Core i5-11400F`, 12 logical threads, release build `void_hifi.exe`, `~24 MB` standalone binary with built-in Rust TLS):

| Operating Mode | CPU Usage | RAM (Working Set) | GPU / Frame Pacing |
| :--- | :--- | :--- | :--- |
| **Minimized / Hidden in Tray** | **~0.0% UI CPU** | **~19-22 MB** | GPU rendering skipped completely (`0 FPS` while occluded/minimized) |
| **Open Window (Idle Library)** | **~0.6% CPU** | **~20-25 MB** | Static UI cached in `ui_layer`; zero redundant CPU layout passes |
| **Active Playback (Library + Diffuse + Live Beats + Visualizer)** | **Low (~1 Hz UI sync)** | **~25-50 MB** | **Layer Split**: `640x360` Diffuse FBO with **3 texture fetches/px** (`64x64` pre-blur) at **40 FPS** while CPU UI sleeps |
| **Split Karaoke Mode (`K`)** | **Smooth native pacing** | **~35-65 MB** | Unlocked to **monitor refresh rate (`VSync FIFO`)** with 5-pass DoF blur & GPU vertex-scaled letter sweeps |
| **Rapid Track Skipping** | **Zero spike (debounced)** | **Bounded (`mi_collect`)** | `165ms` rapid-skip coalescing + instant decoder cancellation + `O(1)` device cap cache |
| **Ultra Performance Mode** | **Minimal** | **~19-22 MB** | Disables optional shaders, bloom & FFT; 2-fetch Diffuse path for battery-first laptops |

---

## 🆕 What's New in v1.4

- **🎤 Spicy Lyrics Bloom Per-Letter Karaoke (`src/ui/spicy_karaoke.rs`)**
  - Rebuilt karaoke choreography around real Spicy Lyrics Bloom physics: continuous `0.882em` line-level light sweep with smooth `Reach` spillover and `500ms` graceful tail, one-way damped spring lift (`Omega = 5.0`, `Damping = 0.93`) with `.Settling` finish, true GPU vertex-scaled per-letter emphasis (`scale_char_galley`, zero font atlas churn or glyph overlap across Latin/Cyrillic/CJK), word-local symmetric breathing, and smooth blur-to-crisp crossfade.
  - Cleaned up Karaoke layout: centered `[Lyrics | Up next | Details]` top-bar switcher, floating `Aa` translation/romanization popover in the bottom-right corner, and generous vertical room so the volume bar never clips.
- **🔎 Global Multi-Source Search & Dedicated Search Tab (`src/streaming/global_search.rs`)**
  - Instant `0ms` local matches + `220ms` debounced parallel search across **Qobuz, Tidal, OpenSubsonic/Navidrome, Yandex Music, YouTube Music (works in Guest mode), and Spotify** - automatically deduplicated into the highest-quality entry (`+N` badge) and ranked strictly from Hi-Res FLAC down to lossy.
  - Works from any screen via the scrollable top-bar dropdown without filtering your Library tabs; press **`Enter`** (or open the new **Search** tab in the sidebar) to browse the full search stage with `All / Local / Lossless / Streaming` filters and one-click Queue additions.
- **🎧 78-Model AutoEQ Database, Honest Signal Path & DSP Upgrades (`src/audio/autoeq.rs`, `src/audio/eq.rs`)**
  - Expanded built-in headphone EQ database to **78 models** across **Over-Ear, IEM, TWS, and Gaming** with category chips, live search, 10-band sparklines, per-output-device binding, **Auto-Preamp headroom protection**, and instant **A/B Bypass**.
  - Added interactive **Signal Path** telemetry popover showing honest source format, resampler state, DSP chain, and output device/mode, plus automatic `cpal` hot-plug output device reconnect.
- **🌊 Seamless 3-Fetch Diffuse + BPM-Adaptive Live Beats (`src/ui/diffuse.rs`, `src/gpu/shaders.rs`)**
  - Eliminated diagonal texture-edge seams in Diffuse Spicy with C-infinity smooth UV folding (`smooth_cover_uv`), 2-stage liquid domain warp, and one-shot `64x64` mirrored pre-blurring on track change (just **3 texture fetches/px** on a `640x360` FBO, or 2 in Performance Mode).
  - Live Beats now tracks tempo density so fast high-BPM tracks accelerate smoothly instead of pinning glow at max.
- **🌐 Pure-Rust Networking, Scrobbling & OpenSubsonic (`src/http.rs`, `src/scrobble.rs`, `src/streaming/subsonic.rs`)**
  - Replaced all `curl` API subprocesses with native Rust `ureq` + `rustls` + `webpki-roots` (zero OpenSSL/NASM/CMake build friction, no CLI token leaks, `0o600` permissions on Unix config files).
  - Added **Last.fm** and **ListenBrainz** background scrobbling with a 200-item offline retry queue, **OpenSubsonic / Navidrome** server integration, **Spotify `sp_dc` / `cookies.txt` / PKCE** support, and **Linux YouTube Music** `ANDROID_VR` fixes.
- **✨ Desktop Craft, Command Palette & Cross-Platform Parity**
  - Added **Command Palette (`Ctrl+K`)**, **Keyboard Shortcuts overlay (`?`)**, **Queue Undo**, **Statistics time ranges (`7D`/`30D`/`Year`/`All`) + color-coded Hi-Fi Format Breakdown**, **4-voice polyphonic click-free UI SFX**, unified spring-animated sidebar pill & collapsible headers, and full desktop parity across **Windows, macOS (Universal), and Linux** (Flatpak/Snap Discord RPC, Arch/Fedora/NixOS font fallbacks, Linux OpenGL fallback, macOS traffic-light clearance).

---

## 📸 Screenshots

### Library & Albums Overview (Ambient Glow + Hero Card + Unified Sidebar + Floating Deck)
![VOID Library & Albums](docs/screenshots/01_library_minimal.png)

### Seamless 3-Fetch Diffuse + Spicy Lyrics Bloom Per-Letter Karaoke + Centered Switcher
![VOID Diffuse Fluid & Synced Karaoke](docs/screenshots/02_diffuse_lyrics.png)

### 10-Band Biquad DSP Equalizer + 78-Model AutoEQ Database + Auto-Preamp + A/B
![VOID 10-Band DSP Equalizer](docs/screenshots/03_equalizer_dsp.png)

### Resizable Split-Screen Artists & Albums Browser
![VOID Artists & Albums Split Browser](docs/screenshots/04_artists_split.png)

### Karaoke Details Bento Cockpit (Honest Signal Path & Live Spectrum)
![VOID Karaoke Details](docs/screenshots/05_karaoke_details.png)

### Full-Height Songs List View
![VOID Songs List](docs/screenshots/06_songs_list.png)

### Listening Statistics Stage (Time Ranges & Color-Coded Hi-Fi Format Breakdown)
![VOID Listening Statistics](docs/screenshots/07_statistics.png)

### Settings Menu (Presets, Appearance, Diffuse, Audio, Scrobbling & OpenSubsonic)
![VOID Settings Menu](docs/screenshots/08_settings.png)

### Compact Square Pocket MP3 / DAP Mode (`332x412`)
<p align="center">
  <img src="docs/screenshots/09_mini_pocket_dap.png" width="332" alt="VOID Pocket DAP Mini Player" />
</p>

---

## ✨ Key Features

- **Pure-Rust Lossless Audio Engine (`Symphonia` + `cpal` / WASAPI / CoreAudio / ALSA / PipeWire)**
  - Native decoding for `FLAC`, `WAV`, `ALAC`, `AIFF`, `APE`, `WV`, `OPUS`, `OGG`, `MP3`, and `AAC` / `M4A`.
  - Rapid-skip debouncing and decoder coalescing, gapless playback, crossfade, ReplayGain loudness normalization, honest Signal Path telemetry, and automatic hot-plug output device reconnect.
- **Seamless WGSL Diffuse Shaders, BPM-Adaptive Live Beats & 4-Style Visualizer**
  - Extracts album cover palettes and renders silky seamless **Blur**, **Soft**, **Fluted Glass**, or **Custom Wallpapers** with **Live Beats**, **Gaussian Bloom**, **GPU Motion Blur**, and **3D Parallax Starfield**.
  - Pre-allocated `2048`-point Hann-windowed background FFT driving **4 seek-bar visualizer styles** (*Solid Wave*, *Spectrum Bars*, *Mirror Pulse*, *Dot Matrix*) and an animated cover-colored perimeter border.
- **10-Band Real-Time DSP Equalizer, 78 AutoEQ Models & Spatial Profiles**
  - Cascaded biquad filters (`31 Hz` to `16 kHz`) with Auto-Preamp headroom protection, instant A/B bypass, spring faders, 78 searchable headphone presets (*Over-Ear*, *IEM*, *TWS*, *Gaming*) bindable per output device, and Spatial DSP (*Direct*, *Bauer Binaural Crossfeed*, *Speakers Wide Stage*).
- **Spicy Lyrics Bloom Karaoke (`K`) & `.TTML` / `.LRC`**
  - Automatic cloud lookup + local `.ttml` / `.lrc` sidecars and embedded tags, per-letter wave sweep, damped spring lift, GPU vertex-scaled emphasis, duet alignment, background vocals, GPU depth-of-field blur, and floating `Aa` translation/romanization menu.
- **Global Search, Multi-Platform Streaming Hub & Scrobbling**
  - Integrated **YouTube Music** (Guest mode + Google OAuth2 PKCE + `cookies.txt`), **Spotify** (`sp_dc` / PKCE OAuth2 / links), **Yandex Music**, **Tidal** (Hi-Res FLAC), **Qobuz** (Hi-Res FLAC), and **OpenSubsonic / Navidrome** - mix local and streaming tracks in unified playlists, Favorites, and Global Search, with **Last.fm** and **ListenBrainz** scrobbling.
- **Freely Resizable & Dockable Layout + OS Integrations**
  - Drag any internal border to resize Sidebar, Top Bar, Player Deck, or Split views; dock Sidebar Left/Right and Deck Top/Bottom; full `0%-100%` glass opacity and **10 curated fonts** including embedded **Nothing Dot (`NDot`)** plus full CJK/Cyrillic/international glyph support.
  - Native **Windows Taskbar Toolbar, Widget & SMTC**, **macOS Universal native traffic lights & Cmd shortcuts**, **Linux Vulkan/OpenGL & Flatpak/Snap Discord RPC**, **Bilingual EN/RU UI**, **GitHub Releases Auto-Updater**, and **Privacy-Safe Redacted Logs**.

---

## 🚀 Download & Quick Start

### Option 1 - Prebuilt Releases (Windows, Linux & macOS)
1. Download the archive for your OS from the [**Releases**](https://github.com/noirphoria/void-hifi/releases) page:
   - **Windows x64**: **`VOID-HiFi-v1.4.0-win64.zip`** (standalone `void_hifi.exe`, no installer required)
   - **Linux x64**: **`VOID-HiFi-v1.4.0-linux-x64.tar.gz`** (`void_hifi` + `.desktop` launcher + icon)
   - **macOS (Universal: Apple Silicon + Intel)**: **`VOID-HiFi-v1.4.0-macos.zip`** (`VOID.app` bundle)
2. Extract and run - no installer required.

**One-line macOS Terminal install (clears browser quarantine automatically):**
```bash
curl -L -o /tmp/VOID.zip "https://github.com/noirphoria/void-hifi/releases/download/v1.4.0/VOID-HiFi-v1.4.0-macos.zip" && rm -rf /Applications/VOID.app && ditto -xk /tmp/VOID.zip /Applications && xattr -cr /Applications/VOID.app && rm -f /tmp/VOID.zip && open /Applications/VOID.app
```

> **First-launch notes for unsigned open-source builds:**
> - **macOS:** Run `xattr -cr ~/Downloads/VOID.app` once in Terminal to clear the browser quarantine flag.
> - **Windows:** SmartScreen may prompt on first launch (*More info -> Run anyway*), or you can build locally from source in one command below.

### Option 2 - Build from Source (Windows, Linux & macOS)

Prerequisites: [Rust toolchain](https://rustup.rs/) (`1.80+`).

On **Linux** (Ubuntu/Debian), install audio & windowing dev libraries first:
```bash
sudo apt-get install -y pkg-config libasound2-dev libgtk-3-dev libx11-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libgl1-mesa-dev
```

Build and run on any OS:
```bash
git clone https://github.com/noirphoria/void-hifi.git
cd void-hifi
cargo run --release
```

Run the test suite (`124` unit & GPU tests):
```bash
cargo test --locked
```

---

## ⌨️ Keyboard & Mouse Shortcuts

| Input | Action |
| :--- | :--- |
| `Ctrl + K` (`⌘K`) | Open Command Palette (quick actions, tracks, AutoEQ presets) |
| `Ctrl + F` (`⌘F`) | Focus Global Search (press `Enter` for full Search tab) |
| `?` | Toggle Keyboard Shortcuts Overlay |
| `Space` | Play / Pause |
| `Media Play/Pause`, `Next`, `Prev`, `Stop` | Global hardware media transport keys (Windows background support) |
| `←` / `→` | Seek `-5s` / `+5s` |
| `↑` / `↓` or `Mouse Wheel` on volume / Mini Player | Adjust volume `±5%` |
| `M` | Mute / Unmute |
| `K` | Toggle Split Karaoke Mode |
| `Tab` | Toggle collapsible Sidebar (or exit Split Karaoke Mode) |
| `Mouse Back / Forward` (`Alt + ← / →`, `⌘[ / ⌘]`) | Step backward / forward through navigation history |
| `Middle Mouse Drag` | Smooth touch-like scroll panning in lists & views |
| `Right-click Search Bar` | Instantly clear search query |
| `Ctrl + Mouse Wheel` on Bottom Cover | Resize bottom player deck cover art live |
| `F11` / `Esc` | Toggle Fullscreen / Close active overlay |
| `Drag compartment border` | Resize Sidebar, Top Bar, Player Deck, or Artists/Albums split |
| `Double-click compartment border` | Reset that compartment's size to default |
| `Right-click compartment border` | Move Sidebar (`Left`/`Right`), Player Deck (`Bottom`/`Top`), or reset layout |

---

## 🗂️ Project Architecture

```text
src/
├── main.rs            # Entry point, mimalloc, memory reclamation, DLL hardening & CLI flags
├── app.rs             # Main UI workspace, Global Search, Command Palette, compartments & springs
├── http.rs            # Pure-Rust HTTPS client (ureq + rustls), RFC 1321 MD5 & URL helpers
├── config.rs          # Atomic settings_v2.json (0o600 Unix perms) & library_cache_v2.json persistence
├── models.rs          # Track, Playlist, ViewMode, SidebarTabId & multi-artist normalization
├── scanner.rs         # Parallel WalkDir + Lofty metadata/artwork scanner
├── lyrics.rs          # SpicyLyrics / LRCLIB client, Cyrillic/Latin matching, .TTML / .LRC & romanization
├── scrobble.rs        # Last.fm & ListenBrainz scrobbler with 200-item offline retry queue
├── stats.rs           # Listening statistics, time ranges & Hi-Fi format breakdown
├── discord_rpc.rs     # Native Discord IPC client (Windows Named Pipe / macOS & Linux Flatpak/Snap sockets)
├── error_log.rs       # Privacy-safe error & crash logger, sanitizer & GitHub Issue / Webhook reporter
├── updater.rs         # Automatic & manual GitHub Releases update checker
├── i18n.rs            # Full English & Russian localization + typography presets
├── taskbar.rs         # Win32 taskbar buttons/SMTC/tray, Unix single-instance lock & OS capability flags
├── taskbar_widget.rs  # Compact Windows 11 taskbar media widget
├── gpu/
│   ├── runner.rs      # winit 0.30 event loop, adaptive FPS & Layer-Split scheduler
│   ├── compositor.rs  # wgpu 24 multi-pass compositor (640x360 Diffuse FBO, UI cache, Karaoke blur)
│   ├── shaders.rs     # WGSL shaders (3-fetch Diffuse Spicy/Fluid, Motion Blur, Cover Border, Visualizer)
│   └── scene.rs       # CPU-to-GPU scene snapshot structs
├── streaming/
│   ├── mod.rs         # Streaming module exports
│   ├── global_search.rs # Parallel multi-source search, normalization & quality-ranked deduplication
│   ├── ytmusic.rs     # Native InnerTube audio resolver, Guest/OAuth/cookie auth & pagination
│   ├── spotify.rs     # Spotify sp_dc / cookies / PKCE OAuth2 & embed catalog search
│   ├── providers.rs   # Unified Yandex Music, Tidal & Qobuz API clients
│   └── subsonic.rs    # OpenSubsonic / Navidrome client & stream resolver
├── audio/
│   ├── engine.rs      # Symphonia decoder, rapid-skip coalescing, cpal hot-plug & 4-voice UI SFX synth
│   ├── eq.rs          # 10-band Biquad DSP equalizer, Auto-Preamp headroom guard & A/B bypass
│   ├── autoeq.rs      # 78-model headphone AutoEQ database (Over-Ear, IEM, TWS, Gaming)
│   ├── spatial.rs     # Acoustic spatial DSP profiles (Direct, Headphones Crossfeed, Speakers Wide Stage)
│   └── spectrum.rs    # Lock-free ring tap, background 2048-pt FFT worker & BPM-adaptive BeatReactiveState
└── ui/
    ├── mod.rs         # Design tokens, WCAG contrast helpers, cross-OS fonts, bloom & custom controls
    ├── diffuse.rs     # Palette extraction, one-shot 64x64 mirrored pre-blur & GPU state exporter
    ├── spicy_karaoke.rs # Spicy Lyrics Bloom per-letter choreography, vertex scaling & layout cache
    ├── thumb_atlas.rs # Packed GPU cover-art thumbnail atlas
    ├── redesign.rs    # Glass cards & refreshed UI components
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

- [**Spikerko / Spicy Lyrics**](https://github.com/spikerko/spicy-lyrics) - Thank you for the inspiring Bloom karaoke choreography, continuous sweep math, and the SpicyLyrics API.

---

## 📄 License

Released under the [MIT License](LICENSE).
