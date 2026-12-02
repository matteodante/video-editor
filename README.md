# video-editor

**A native desktop video editor built in Rust. Export 4K 10-bit video at full chip speed, with smooth slow motion, motion blur, and AI editing included.**

[![License: AGPL-3.0 / Commercial](https://img.shields.io/badge/License-AGPL--3.0%20%2F%20Commercial-blue.svg)](LICENSE)
[![FFmpeg: LGPL-2.1](https://img.shields.io/badge/FFmpeg-LGPL--2.1-green.svg)](scripts/build-ffmpeg-shared.sh)
[![Platform: macOS & Windows](https://img.shields.io/badge/Platform-macOS%20Apple%20Silicon%20%7C%20Windows%2011-lightgrey.svg)](#quick-start)

Most free video editors force a tradeoff. Browser editors struggle with large 4K 10-bit files, and commercial free tiers lock smooth slow motion, motion blur, or 10-bit exports behind paid upgrades. `video-editor` keeps everything local on your GPU with zero accounts, zero watermarks, and zero feature paywalls.

### Three reasons people use it

1. **Paid effects included free.** GPU optical-flow slow motion (Twixtor-style), directional vector motion blur (RSMB-style), and 10-bit HEVC or ProRes hardware export work out of the box.
2. **Hardware speed, zero bloat.** Exports 10 seconds of graded 4K 10-bit 60 fps video in **10.8 seconds** on Apple M4 (**9.4x faster** than CPU 10-bit, within 1% of the chip's raw limit).
3. **Built for AI agents and clean extensions.** Any MCP client (like Claude Code) can cut, grade, inspect frames, and export with full undo. Compile-time typed extension hooks let downstream apps add custom camera log transforms, GPU render stages, and UI panels without patching core shaders.

> **Standalone desktop installers:**
> Download ready-to-run **macOS (`.dmg`)** and **Windows (`.exe`)** builds of `Video Editor` from [GitHub Releases](https://github.com/matteodante/video-editor/releases), or package them locally with `npm --prefix desktop run package:mac && npm --prefix desktop run package:dmg` and `package:win-installer`.

---

## Faster exports, paid FX included

Measured on an **Apple M4 (16 GB)** over 5 runs (`3` for CPU `libx265`) using real 4K 10-bit 59.94 fps camera footage. Every file passed `ffprobe` validation with `0` errors.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-export-speed-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/media/chart-export-speed-light.svg">
    <img alt="Bar chart showing video-editor exporting 10 seconds of 4K 10-bit 60 fps graded video in 10.8 seconds (55.4 fps), compared to 10.7 seconds raw Apple M4 limit and 101.3 seconds CPU libx265." src="docs/media/chart-export-speed-dark.svg" width="100%">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-effects-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/media/chart-effects-light.svg">
    <img alt="Chart showing paid-tier GPU workloads included free in video-editor on Apple M4: 4K 10-bit graded export at 55.4 fps (10.8 s) and optical-flow slow motion with 180 degree vector motion blur at 24.9 fps (12.0 s) with zero watermarks and zero temp files." src="docs/media/chart-effects-dark.svg" width="100%">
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

| 10-bit Color Grade & Transition | Multi-Clip Graded Sequence |
|---|---|
| ![Graded frame](docs/media/hero-alpine-flight.jpg) | ![Sequence frame](docs/media/hero-lake-edit.jpg) |

> **Demo video (1080p @ 59.94 fps, 10.0s, H.264 + AAC)**: [`docs/media/demo-highlight.mp4`](docs/media/demo-highlight.mp4)

---

## How it compares

| What you need | `video-editor` | DaVinci Resolve Free | CapCut Free | Browser OSS (`FreeCut`, `OpenCut`, `OpenReel`) | Rust OSS (`FilmCraft`, `EffectCraft`) |
|---|---|---|---|---|---|
| **4K 10-bit hardware export** | ✅ Free (`P010` HEVC, ProRes) | ⚠️ Limited on Win/Linux Free | ❌ 1080p free; 4K is Pro | ⚠️ Browser-bound | ⚠️ 8-bit H.265 / ProRes |
| **Smooth slow motion (Twixtor-style)** | ✅ Free (GPU optical flow) | 💰 Studio only ($295) | 💰 Pro paywall | ❌ No | ⚠️ Time effects only |
| **Directional motion blur (RSMB-style)** | ✅ Free (GPU motion vectors) | 💰 Studio only ($295) | 💰 Pro paywall | ❌ No | ⚠️ EffectCraft VFX only |
| **100% local, zero watermarks** | ✅ Yes | ✅ Yes | ⚠️ Pro items watermark | ✅ Yes | ✅ Yes |
| **AI agent editing (MCP)** | ✅ Free (4 tools) | 💰 Scripting Studio-only | ❌ No | ❌ No | ✅ Yes |
| **Open-source & commercial license** | ✅ `AGPL-3.0` + Commercial | ❌ Closed source | ❌ Closed source | ✅ MIT | ✅ MIT / Apache-2.0 |

### When another editor fits better

- **Pick DaVinci Resolve Free** if you want node-based Hollywood color grading or Fusion compositing and do not need 10-bit hardware H.265, Speed Warp, or external scripting.
- **Pick FilmCraft or EffectCraft** if you need Linux desktop builds, FCPXML/OTIO/AAF timeline interchange, or After Effects-style 3D VFX layers.
- **Pick FreeCut, OpenCut, or OpenReel** if you want zero installation inside a browser tab (`video-editor` forked its React UI from MIT-licensed [FreeCut](https://github.com/walterlow/freecut)).
- **Pick `video-editor`** if you edit 4K 10-bit footage locally on macOS or Windows and want chip-speed hardware exports, free optical-flow slow motion and vector motion blur, and AI agent control.

---

## Built on `video-editor`

`video-editor` is a general-purpose desktop video editor. Downstream projects can extend it via its compile-time hooks (`InputColorSpace`, `ClipStageProvider`, `EditorExtensions`):

- **[DroneClean Studio](https://droneclean.app)** — a specialized desktop app for drone pilots built on top of `video-editor` that adds native Gyroflow stabilization, DJI D-Log / D-Log M presets, and optional cloud shadow removal.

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

Instead of an unstable runtime plugin ABI, `video-editor` exposes typed compile-time extension seams so downstream apps can plug in custom features without modifying core shaders:

- **`InputColorSpace`** (`crates/editor-gpu/src/input_color.rs`): Add custom WGSL camera log/HDR transforms plus CPU `f64` reference tests.
- **`ClipStageProvider`** (`crates/editor-engine/src/scene.rs`): Run custom pre-composite `wgpu` passes in preview and export.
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

Automated checks (`cargo xtask check-boundaries` and `desktop/scripts/check-boundaries.mjs`) enforce platform isolation, scoped `unsafe`, `<VideoViewport/>` frame ownership, and provenance (`ORIGINS.md`). See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for the crate list.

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

### 2. Verify, run, and package installers

```sh
npm --prefix desktop ci
cargo xtask verify

# Package standalone desktop installers
npm --prefix desktop run package:mac && npm --prefix desktop run package:dmg   # macOS (.app + .dmg)
npm --prefix desktop run package:win && npm --prefix desktop run package:win-installer   # Windows (.exe installer)

# Or render a frame from the CLI
cargo build --release -p editor-cli
./target/release/editor render docs/examples/sample-project.json \
  --frame 30 \
  --media clip-1=docs/media/demo-highlight.mp4 \
  --out /tmp/frame30.png
```

---

## License & Commercial Licensing

Copyright (C) 2026 Matteo Dante. See [`NOTICE`](NOTICE).

`video-editor` is dual-licensed:

- **Open Source (`AGPL-3.0-or-later`)**: Free for personal use, editing and exporting your own videos with the desktop app, and open-source `AGPL-3.0-or-later` projects (including network source disclosure under Section 13). See [`LICENSE`](LICENSE).
- **Commercial License**: Required if you embed, distribute, or host `video-editor` (engine, N-API addon, CLI, MCP server, or UI) in a closed-source product, OEM application, or proprietary SaaS without releasing your source under AGPL-3.0. See [`LICENSE-COMMERCIAL.md`](LICENSE-COMMERCIAL.md).
- **FFmpeg**: Dynamically links shared **LGPL-2.1-or-later** FFmpeg 9.0.2 built from source (`--disable-gpl`, zero non-free codecs).
- **Attributions**: Timeline UI foundations forked from [FreeCut](https://github.com/walterlow/freecut) (MIT). Full file provenance and third-party notices live in [`ORIGINS.md`](ORIGINS.md) and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
- **Contributing & Security**: See [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`SECURITY.md`](SECURITY.md).
