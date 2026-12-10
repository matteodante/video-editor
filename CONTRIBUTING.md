# Contributing

Thank you for your interest in `video-editor`.

## Prerequisites

- **Rust**: `1.100.0` (pinned in [`rust-toolchain.toml`](rust-toolchain.toml)) with `rustfmt` and `clippy`.
- **Node.js**: `22.18+` (or `24.x`).
- **macOS (Apple Silicon)**: Xcode Command Line Tools (`clang`, `xcrun`), `cmake`, `meson`, `ninja` and `pkg-config` (for example from Homebrew; they build the codec libraries linked into `libavcodec`) + `sh scripts/build-ffmpeg-shared.sh` to build LGPL FFmpeg 9.0.2 into `vendor/ffmpeg/macos-arm64/`.
- **Windows 11 (x64)**: Visual Studio 2022 Build Tools (MSVC + C++ Clang tools for `libclang.dll`), WSL Ubuntu with `make`, `pkg-config`, `python3` and `bzip2` (`sh scripts/build-ffmpeg-shared-win.sh` fetches its own mingw-w64, CMake, Meson and Ninja), and `sh scripts/fetch-dxc.sh` for `dxcompiler.dll`.

Never rely on system or Homebrew FFmpeg: `editor-ffmpeg-sys` intentionally refuses external FFmpeg installations so codec, pixel format, and LGPL licensing behavior remain deterministic across builds.

## Local Setup & Verification

```sh
# 1. Build vendored LGPL FFmpeg (once per machine)
sh scripts/build-ffmpeg-shared.sh        # macOS Apple Silicon
# or in WSL on Windows:
# sh scripts/build-ffmpeg-shared-win.sh && sh scripts/fetch-dxc.sh

# 2. Install desktop JS dependencies
npm --prefix desktop ci

# 3. Run full workspace checks (fmt, clippy -D warnings, cargo test, boundary rules, tsc, node tests)
cargo xtask verify

# 4. Run UI Vitest suite
(cd desktop && ./node_modules/.bin/vp test run --config apps/standalone/vite.config.ts \
  packages/electron-main \
  packages/editor-ui/src/features/preview \
  packages/editor-ui/src/features/timeline \
  packages/editor-ui/src/features/media-library \
  packages/editor-ui/src/shared/state/playback \
  packages/editor-ui/src/viewport \
  packages/editor-ui/src/features/editor/components/audio-meter-panel.test.ts)
```

## Rules for Pull Requests

1. Keep `cargo xtask verify` green with zero warnings (`-D warnings`).
2. Add or update the path entry in [`ORIGINS.md`](ORIGINS.md) when creating new top-level files or folders.
3. Respect the module boundaries checked by `cargo xtask check-boundaries` and `desktop/scripts/check-boundaries.mjs` — keep platform APIs inside `editor-gpu` interop/viewport modules and OS/Electron APIs behind `HostBridge`.
4. This repository is dual-licensed (`AGPL-3.0-or-later` and Commercial). Never add GPL-only or proprietary dependencies that conflict with dual-licensing. By submitting a pull request, you grant the project maintainer a perpetual, worldwide, royalty-free license to distribute your contribution under both `AGPL-3.0-or-later` and the commercial license terms in [`LICENSE-COMMERCIAL.md`](LICENSE-COMMERCIAL.md).
