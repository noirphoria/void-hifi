# GitHub Publishing & Release Kit (Copy & Paste)

Everything below is ready to copy-paste when creating your GitHub repository and publishing **Release v1.0.0**.

---

## 1. Repository Name & Short "About" Description

- **Suggested Repository Name:** `void-hifi` (or `void-player`)
- **Short Description (GitHub "About" sidebar, max 350 chars):**
  > Minimalist frameless Hi-Fi Lossless audio player in 100% Rust — featuring a custom OpenGL Diffuse cover-art fluid shader, 10-band DSP equalizer, word-synced .LRC karaoke, movable/resizable compartments, Pocket DAP mode & Windows Taskbar/media key integration. 100% vibe-coded.
- **Suggested GitHub Topics:**
  `rust` `music-player` `audio-player` `lossless` `flac` `hifi` `egui` `opengl` `glsl` `equalizer` `lrc-lyrics` `windows` `vibe-coding`

---

## 2. How to Publish Code + `.exe` on GitHub Properly

1. **Push all source code + screenshots via Git** (see commands below) — this puts the full Rust source, `README.md` with inline screenshots, `LICENSE`, and `.gitignore` on the main page of your repo.
2. **Attach the `.exe` to GitHub Releases** (recommended over committing `.exe` into Git):
   - On your GitHub repo page, click **Releases → Draft a new release**.
   - Tag version: `v1.0.0`
   - Release title: **`VOID v1.0.0 — Minimalist Pure-Rust Hi-Fi Lossless Player`**
   - Drag and drop the pre-packaged files from `release_bundle/`:
     - `void_hifi.exe` (standalone single-file executable, ~9.5 MB)
     - `VOID-HiFi-v1.0.0-win64.zip` (portable archive with `void_hifi.exe`, `README.md`, `LICENSE`, and sample tracks)
   - Paste the **Release Notes** below and click **Publish release**!

---

## 3. GitHub Release v1.0.0 Post Body (Markdown)

```markdown
## ✦ VOID v1.0.0 — Pure-Rust Hi-Fi Lossless Audio Player

First public open-source release of **VOID** — a fast, frameless, minimalist Hi-Fi Lossless audio player for Windows built in **100% pure Rust**.

> **🤖 100% Vibe-Coded Disclaimer:**
> This entire codebase — from the `Symphonia` + `WASAPI` audio engine and 10-band biquad DSP equalizer to the `#version 330 core` GLSL Diffuse liquid shader, word-level `.LRC` parser, and Win32 Taskbar/SMTC COM bindings — was built **100% via vibe coding** (zero manual line-by-line coding, purely iterative AI prompting and visual/audio refinement). Feel free to explore, fork, critique, or hack on it!

### ✨ Highlights
- **Lossless Audio Engine:** Native `FLAC`, `WAV`, `ALAC`, `AIFF`, `APE`, `WV`, `OPUS`, `OGG`, `MP3`, `AAC` playback with zero-freeze async track switching and hot-swappable output devices.
- **Neutral First Launch:** Starts completely clean and monochrome out of the box — every optional shader, badge, EQ, or UI sound starts **OFF** until enabled in Settings, with instant atomic persistence across restarts.
- **Customizable Layout:** Drag any compartment divider to resize the Sidebar, Top Bar, Player Deck, or Artists/Albums split; dock the Sidebar Left/Right and Player Deck Bottom/Top.
- **OpenGL `Diffuse` Fluid Shader:** Full-resolution GPU fragment shader driven by live album artwork colors (`Blur` & `Fluted Glass` modes + `Live Beats` + `Gaussian Bloom`).
- **10-Band DSP Equalizer & Solid Wave Visualizer:** Real-time cascaded biquad EQ (`31 Hz – 16 kHz`) with presets and a continuous FFT wave visualizer integrated into the seek bar.
- **Synced `.LRC` Karaoke:** Auto-loads sidecar `.lrc` files and embedded `.FLAC` lyrics with word-by-word glow (`<mm:ss.xx>`).
- **Windows Integration:** Spotify-style Taskbar hover preview controls (`[⊕/✓] [⏮] [▶/⏸] [⏭]`), Windows Media Flyout (`SMTC`), global multimedia keyboard keys, Always-on-Top pin, Pocket MP3 Mini Mode, and `~0.0%` CPU when minimized.

### 📦 Downloads
- **`void_hifi.exe`** — Single-file portable Windows x64 executable (~9.5 MB, no installer or external DLLs needed).
- **`VOID-HiFi-v1.0.0-win64.zip`** — Portable bundle including `void_hifi.exe`, documentation, and sample lossless tracks.
```
