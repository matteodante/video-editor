# video-editor

**A free, native desktop video editor built in Rust. Export 4K 10-bit video at full chip speed, with smooth slow motion, motion blur, and AI editing included.**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![FFmpeg: LGPL-2.1](https://img.shields.io/badge/FFmpeg-LGPL--2.1-green.svg)](scripts/build-ffmpeg-shared.sh)
[![Platform: macOS & Windows](https://img.shields.io/badge/Platform-macOS%20Apple%20Silicon%20%7C%20Windows%2011-lightgrey.svg)](#quick-start)

Most free video editors force a tradeoff. Browser editors struggle with large 4K 10-bit files, and commercial free tiers lock smooth slow motion, motion blur, or 10-bit exports behind paid upgrades. `video-editor` keeps everything local on your GPU with zero accounts, zero watermarks, and zero paywalls.

### Three reasons people use it

1. **Paid effects included free.** GPU optical-flow slow motion (Twixtor-style), directional vector motion blur (RSMB-style), and 10-bit HEVC or ProRes hardware export work out of the box.
2. **Hardware speed, zero bloat.** Exports 10 seconds of graded 4K 10-bit 60 fps video in **10.8 seconds** on Apple M4 (**9.4x faster** than CPU 10-bit, within 1% of the chip's raw limit).
3. **Built for AI agents and clean extensions.** Any MCP client (like Claude Code) can cut, grade, inspect frames, and export with full undo. Typed extension hooks let apps like [DroneClean Studio](https://droneclean.app/#get-studio) add Gyroflow stabilization and DJI D-Log M without touching the MIT core.

> **Want ready-to-use Mac and Windows installers?**
> Download [DroneClean Studio](https://droneclean.app/#get-studio), a free desktop app built on this MIT core with native Gyroflow stabilization, DJI D-Log M presets, and optional cloud shadow removal.

---

## Faster exports, fewer apps

Measured on an **Apple M4 (16 GB)** over 5 runs (`3` for CPU `libx265`) using real 4K 10-bit 59.94 fps DJI Avata 2 footage. Every file passed `ffprobe` validation with `0` errors.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-export-speed-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/media/chart-export-speed-light.svg">
    <img alt="Bar chart showing video-editor exporting 10 seconds of 4K 10-bit 60 fps graded video in 10.8 seconds (55.4 fps), compared to 10.7 seconds raw Apple M4 limit and 101.3 seconds CPU libx265." src="docs/media/chart-export-speed-dark.svg" width="100%">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-workflow-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/media/chart-workflow-light.svg">
    <img alt="Workflow comparison showing 3 separate apps with multi-GB temporary files versus 1 native GPU pass finishing a 5-second 60 fps stabilized vertical video in 6.96 seconds with 0 GB extra files." src="docs/media/chart-workflow-dark.svg" width="100%">
  </picture>
</p>

Verify on your own computer in one command (generates temporary test media automatically if no clip is passed):

```sh
node scripts/bench-showcase.mjs --runs=5 --ffmpeg-baseline
```

Full numbers, ranges, and hardware limiters live in [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).

---

## Visual output and demo

Rendered end-to-end by this native Rust + `wgpu` engine from 4K 10-bit (`yuv420p10le`, 59.94 fps) source clips:

| Alpine Flight (10-bit source to GPU grade and transition) | Mountain Lake Sequence |
|---|---|
| ![Alpine flight frame](docs/media/hero-alpine-flight.jpg) | ![Lake edit frame](docs/media/hero-lake-edit.jpg) |

> **Demo video (1080p @ 59.94 fps, 10.0s, H.264 + AAC)**: [`docs/media/demo-highlight.mp4`](docs/media/demo-highlight.mp4)

---

## How it compares

| What you need | `video-editor` / DroneClean Studio | DaVinci Resolve Free | CapCut Free | Browser OSS (`FreeCut`, `OpenCut`, `OpenReel`) | Rust OSS (`FilmCraft`, `EffectCraft`) |
|---|---|---|---|---|---|
| **4K 10-bit export** | ✅ Free (`P010` HEVC, ProRes) | ⚠️ Limited on Win/Linux Free | ❌ 1080p free; 4K is Pro | ⚠️ Browser-bound | ⚠️ 8-bit H.265 / ProRes |
| **Smooth slow motion (Twixtor-style)** | ✅ Free (GPU optical flow) | 💰 Studio only ($295) | 💰 Pro paywall | ❌ No | ⚠️ Time effects only |
| **Motion blur (RSMB-style)** | ✅ Free (GPU motion vectors) | 💰 Studio only ($295) | 💰 Pro paywall | ❌ No | ⚠️ EffectCraft VFX only |
| **Built-in Gyroflow (0 extra files)** | ✅ Free in DroneClean Studio | ❌ Separate app + temp file | ❌ No | ❌ No | ❌ No |
| **No watermark, 100% local** | ✅ Yes | ✅ Yes | ⚠️ Pro items watermark | ✅ Yes | ✅ Yes |
| **AI agent editing (MCP)** | ✅ Free (4 tools) | 💰 Scripting Studio-only | ❌ No | ❌ No | ✅ Yes |
| **Open-source code** | ✅ MIT core (`GPLv3` Studio) | ❌ Closed source | ❌ Closed source | ✅ MIT | ✅ MIT / Apache-2.0 |

### When another editor fits better

- **Pick DaVinci Resolve Free** if you want node-based Hollywood color grading or Fusion compositing and do not need 10-bit hardware H.265, Speed Warp, or external scripting.
- **Pick FilmCraft or EffectCraft** if you need Linux desktop builds, FCPXML/OTIO/AAF timeline interchange, or After Effects-style 3D VFX layers.
- **Pick FreeCut, OpenCut, or OpenReel** if you want zero installation inside a browser tab (`video-editor` forked its React UI from MIT-licensed [FreeCut](https://github.com/walterlow/freecut)).
- **Pick `video-editor` or DroneClean Studio** if you edit 4K 10-bit or drone footage locally and want chip-speed exports, free Twixtor/RSMB-style GPU effects, native Gyroflow, and AI agent control.

---

## Open core vs DroneClean Studio

| Layer | Where | License & Privacy | What you get |
|---|---|---|---|
| **MIT core (`video-editor`)** | This repo (`matteodante/video-editor`) | **MIT**, 100% local, zero network calls | Rust + `wgpu` 16f compositor, zero-copy HW decode/export (`P010` HEVC, H.264, ProRes), optical-flow slow motion, vector motion blur, 28 GPU effects, `cpal` audio, React UI, CLI, 4-tool MCP server, and typed extension seams. |
| **DroneClean Studio** | Downstream desktop app ([`droneclean.app`](https://droneclean.app/#get-studio)) | **GPL-3.0-or-later** desktop build (required by `gyroflow-core`) | Embeds this MIT core unmodified via its extension hooks to add native Gyroflow stabilization, DJI D-Log / D-Log M color presets, and `.dmg` / `.exe` installers. Free to use locally with no watermarks. |
| **Cloud shadow removal (optional)** | DroneClean cloud GPU service | Private service, pay-per-second credits (600 free on sign-up) | Used only if you mark a drone shadow and click Clean: the trimmed clip segment is cleaned on cloud GPUs and placed back on your timeline. Everything else stays local and free. |

---

## Key capabilities

- **Zero-copy 4K 10-bit pipeline**: Decodes via `VideoToolbox` (macOS) and `D3D11VA` / `NVDEC` (Windows) directly into `IOSurface` / DirectX 12 GPU memory without CPU frame copies. Exports HEVC Main 10 (`P010`), H.264 (`NV12`), and Apple ProRes 422 / 422 HQ.
- **16-bit half-float color & effects**: `Rgba16Float` compositor with 28 GPU effects, `.cube` 1D/3D LUTs, color wheels, curves, blend modes, WGSL transitions, corner-pin homography, and live waveform, RGB parade, and vectorscope scopes.
- **Optical-flow retiming & vector motion blur**: Bidirectional Lucas-Kanade optical flow (`editor-gpu/src/effects/flow.rs`) powers smooth speed curves (`SmoothSlowMotion`) and multi-sample vector motion blur (`editor-gpu/src/effects/blur.rs`).
- **Real-time `cpal` audio engine**: 48 kHz audio master clock with lock-free ring buffers, clip fades, parametric EQ, WSOLA time-stretching, pitch shifting, and ducking.
- **Typography & Lottie**: `harfrust` + `skrifa` font shaping over 20 bundled `@fontsource` families and OS fonts, plus `dotlottie-rs` (ThorVG) animations.

---

## AI agents via MCP

`@editor/mcp-server` gives any MCP client four tools (`search`, `run`, `frame`, `export`) backed by the same undo stack and native GPU renderer you use in the UI:

- **`search`**: Look up timeline commands, effects, and export presets.
- **`run`**: Apply atomic timeline edits with automatic rotating backups.
- **`frame`**: Render any timeline frame as PNG so the agent sees what it cut.
- **`export`**: Run a native 10-bit hardware export with audio muxing.

```sh
EDITOR_PROJECT=docs/examples/sample-project.json node desktop/packages/mcp-server/src/index.mjs
```

---

## Compile-time extensions

Instead of an unstable runtime plugin ABI, `video-editor` exposes typed compile-time extension seams that keep the core MIT-clean while letting downstream apps plug in copyleft or custom features:

- **`InputColorSpace`** (`crates/editor-gpu/src/input_color.rs`): Add custom WGSL camera log/HDR transforms plus CPU `f64` reference tests.
- **`ClipStageProvider`** (`crates/editor-engine/src/scene.rs`): Run custom pre-composite `wgpu` passes in preview and export (powers Gyroflow in DroneClean Studio).
- **`EditorExtensions`** (`desktop/packages/host-bridge/src/extensions.ts`): Inject custom branding, preview overlays, inspector panels, color profiles, and SDK namespaces.

Full Rust and TypeScript examples live in [`docs/EXTENDING.md`](docs/EXTENDING.md).

---

## Architecture

```mermaid
flowchart LR
  UI["React Timeline & UI (@editor/ui)"] -->|"HostBridge RPC"| Main["Electron Shell (@editor/electron-main)"]
  UI -->|"<VideoViewport/> WebGPU"| VP["Zero-Copy Presentation (IOSurface / DX12)"]
  Main -->|"utilityProcess"| Addon["editor-addon (N-API / editor-bridge)"]
  Agent["AI / Coding Agent"] -->|"stdio JSON-RPC"| MCP["@editor/mcp-server (search, run, frame, export)"]
  MCP -->|"frames / export"| Addon
  MCP -->|"fallback"| CLI["editor CLI (editor-cli)"]
  Addon --> Engine["editor-engine (playback, cpal mixer, export)"]
  CLI --> Engine
  Engine --> Core["editor-core (timeline, keyframes, expressions)"]
  Engine --> GPU["editor-gpu (wgpu 16f compositor, effects, optical flow, scopes)"]
  Engine --> Media["editor-media (FFmpeg 9.0.2 LGPL HW decode/encode)"]
  Engine --> Text["editor-text (harfrust + skrifa)"]
  Engine --> Lottie["editor-lottie (dotlottie + ThorVG)"]
```

Automated checks (`cargo xtask check-boundaries` and `desktop/scripts/check-boundaries.mjs`) enforce platform isolation, scoped `unsafe`, `<VideoViewport/>` frame ownership, and MIT file provenance ([`ORIGINS.md`](ORIGINS.md)). See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for the crate list.

---

## Quick start

### 1. Build vendored LGPL FFmpeg (once)

This repository refuses system or Homebrew FFmpeg installs so hardware paths and LGPL compliance stay reproducible.

**macOS (Apple Silicon):**

```sh
sh scripts/build-ffmpeg-shared.sh
```

**Windows 11 (x64, WSL + Visual Studio 2022 Build Tools):**

```sh
sh scripts/build-ffmpeg-shared-win.sh
sh scripts/fetch-dxc.sh
```

### 2. Verify and run

```sh
npm --prefix desktop ci
cargo xtask verify

# Build the standalone Electron app
npm --prefix desktop/apps/standalone run build

# Or render a frame from the CLI
cargo build --release -p editor-cli
./target/release/editor render docs/examples/sample-project.json \
  --frame 30 \
  --media clip-1=docs/media/demo-highlight.mp4 \
  --out /tmp/frame30.png
```

---

## License and credits

- **License**: [MIT License](LICENSE).
- **FFmpeg**: Dynamically links shared **LGPL-2.1-or-later** FFmpeg 9.0.2 built from source (`--disable-gpl`, zero non-free codecs).
- **Attributions**: Timeline UI foundations forked from [FreeCut](https://github.com/walterlow/freecut) (MIT). Full file provenance and third-party notices live in [`ORIGINS.md`](ORIGINS.md) and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
- **Contributing & Security**: See [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`SECURITY.md`](SECURITY.md).
