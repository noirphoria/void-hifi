# Contributing to VOID

Thanks for your interest in contributing to **VOID**!

## Local Development

Prerequisites:
- [Rust toolchain](https://rustup.rs/) (`1.80+`)
- On Linux (Ubuntu/Debian):
  ```bash
  sudo apt-get install -y pkg-config libasound2-dev libgtk-3-dev libx11-dev libwayland-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libgl1-mesa-dev
  ```

Run tests and build:
```bash
cargo test --locked
cargo build --release --locked
```

## Pull Request Guidelines
- Keep changes focused and run `cargo test --locked` with zero compiler warnings.
- Preserve existing cross-platform guards (`#[cfg(target_os = ...)]`) so Windows, Linux, and macOS CI checks all stay green.
- Never commit API keys, OAuth tokens, or personal `cookies.txt` files.
