# video-editor

A fast, local-first native video editor built with Rust, `wgpu` (Metal and DirectX 12), dynamically linked FFmpeg 9.0.2 (`LGPL-2.1`), Electron, and a headless Model Context Protocol (MCP) server.

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![FFmpeg: LGPL-2.1](https://img.shields.io/badge/FFmpeg-LGPL--2.1-green.svg)](scripts/build-ffmpeg-shared.sh)
[![Platform: macOS & Windows](https://img.shields.io/badge/Platform-macOS%20Apple%20Silicon%20%7C%20Windows%2011-lightgrey.svg)](#quick-start)

No accounts, no cloud uploads, and no 10-bit or optical-flow paywalls. Media stays on disk while hardware decoding, 16-bit half-float GPU compositing, optical-flow speed ramps, vector motion blur, `cpal` audio mixing, and 10-bit hardware export run locally.

> **Looking for ready-to-use Mac and Windows installers?**
> [DroneClean Studio](https://droneclean.app/#get-studio) is a free desktop app built on top of this MIT core. It adds built-in Gyroflow stabilization (`GPL-3.0-or-later`), DJI D-Log / D-Log M transforms, and an optional paid cloud shadow-removal effect (see [Open core vs DroneClean Studio](#open-core-vs-droneclean-studio) below).

---

## Visual output and demo

Rendered end-to-end by this native Rust + `wgpu` engine from 4K 10-bit (`yuv420p10le`, 59.94 fps) source clips:

| Alpine Flight (10-bit source to GPU grade and transition) | Mountain Lake Sequence |
|---|---|
| ![Alpine flight frame](docs/media/hero-alpine-flight.jpg) | ![Lake edit frame](docs/media/hero-lake-edit.jpg) |

> **Demo video (1080p @ 59.94 fps, 10.0s, H.264 + AAC)**: [`docs/media/demo-highlight.mp4`](docs/media/demo-highlight.mp4)

---

## Measured performance

Measured on **Apple M4 (10 cores, 16 GB unified memory)** over 5 runs per workload after 1 discarded warmup (`3` runs for CPU `libx265`), on a real `3840x2880` 10-bit HEVC 59.94 fps DJI Avata 2 source with 48 kHz AAC audio. Every output passed `ffprobe` validation (`hevc`, `yuv420p10le`, exact frame count, `0` errors). Full methodology and hardware limiters live in [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).

| Workload | Output | Median speed | Range | Wall time | Notes |
|---|---|---|---|---|---|
| `core-4k10` (GPU color wheels + vignette + AAC) | `3840x2160` 10-bit @ `59.94 fps` (`600` frames) | **55.44 fps** | 53.90 to 55.54 fps (`n=5`) | 10.82 s (`0.92x` real-time) | Within 1% of raw `hevc_videotoolbox` hardware ceiling (`55.97 fps`) |
| `flow-rsmb-1080p` (optical-flow speed ramp + 180 deg vector motion blur + grade) | `1080x1920` 10-bit @ `59.94 fps` (`300` frames) | **24.91 fps** | 24.72 to 24.94 fps (`n=5`) | 12.04 s (`0.42x` real-time) | Full `3840x2880` flow pass before downscale |
| `stabilized-flow-1080p` (DroneClean Studio: Gyroflow `ClipStageProvider` + D-Log M + flow ramp + vector blur, 1 pass) | `1080x1920` 10-bit @ `59.94 fps` (`300` frames) | **43.08 fps** | 42.91 to 43.17 fps (`n=5`) | 6.96 s (`0.72x` real-time) | **0 GB** intermediate files; Gyroflow reframes to `1080x1920` before optical flow |
| `ffmpeg` CPU `libx265 -preset medium` (reference baseline, scale only) | `3840x2160` 10-bit (`600` frames) | **5.92 fps** | 5.90 to 5.97 fps (`n=3`) | 101.29 s | `core-4k10` is **9.36x faster** |

Reproduce on your own machine with synthetic 4K 10-bit media (no external clips required):

```sh
node scripts/bench-showcase.mjs --runs=5 --ffmpeg-baseline
```

---

## Honest comparison

### Compared to commercial free tiers and plugins

| Capability | `video-editor` (and downstream builds) | DaVinci Resolve Free | CapCut Free | Premiere / AE + Twixtor + RSMB |
|---|---|---|---|---|
| **10-bit HEVC & ProRes HW export** | Free (`P010` HEVC, ProRes 422/HQ on macOS) | Limited on Windows/Linux Free (Studio USD 295 unlocks full 10-bit H.264/H.265) | Capped at 1080p free; 4K requires Pro | Paid subscription |
| **GPU Optical Flow speed ramps (Twixtor-style)** | Free, native WGSL Lucas-Kanade flow | Speed Warp locked to Studio (USD 295) | Optical flow / smooth slow-mo locked to Pro | Paid third-party plugin (Twixtor) |
| **GPU Vector Motion Blur (RSMB-style)** | Free, multi-sample tile-max WGSL blur | Resolve FX Motion Blur locked to Studio | Pro effects trigger watermarks or upgrade prompts | Paid third-party plugin (RSMB) |
| **Pre-composite GPU stage hook** | Typed `ClipStageProvider` (powers native Gyroflow in DroneClean Studio) | No (requires external Gyroflow export) | No | Requires external Gyroflow or plugin |
| **AI Agent / CLI automation** | Free headless 4-tool MCP + CLI | External Python/Lua scripting restricted to Studio | No | ExtendScript / UXP (no built-in MCP) |
| **Local-first privacy** | 100% local (core has zero network calls) | Local | Account / cloud prompts for Pro features | Cloud subscription |

DaVinci Resolve remains the industry benchmark for node-based color grading and Fusion compositing. `video-editor` targets a different need: zero-paywall 10-bit hardware speed, native retiming and vector motion blur, and scriptable local automation.

### Compared to open-source video editors

| Project | Stars (Dec 2026) | Runtime & GPU | 10-bit HEVC / ProRes HW Export | GPU Optical Flow + Vector Blur | Extensible `ClipStageProvider` | Headless MCP | License |
|---|---|---|---|---|---|---|---|
| **`video-editor`** | — | **Rust + `wgpu` (Metal/DX12) + Electron** | **Yes** (`P010` HEVC, ProRes 422/HQ) | **Yes** (built-in WGSL) | **Yes** (compile-time MIT seam) | **Yes** (4 tools) | **MIT** |
| **FreeCut** (`walterlow/freecut`) | ~2.4k | Browser (WebGPU + WebCodecs) | Browser-bound | No | No | No | MIT |
| **OpenCut** (`OpenCut-app/OpenCut`) | ~100k | Browser (WebCodecs / Canvas) | Browser-bound | No | No | No | MIT |
| **OpenReel** (`Augani/openreel-video`) | ~6.7k | Browser (WebGPU + WebCodecs) | Browser-bound | No | No | No | MIT |
| **FilmCraft** (`storytold/filmcraft`) | ~19.4k | Pure Rust (`wgpu` + `egui`, macOS/Win/Linux/Wasm) | H.265 8-bit Main + ProRes 422 HQ | No | No | Yes | MIT OR Apache-2.0 |
| **EffectCraft** (`storytold/effectcraft`) | ~9.5k | Pure Rust compositor (`wgpu`, macOS/Win/Linux/Wasm) | Pure-Rust VP9/AV1/HEVC/Opus | Time effects; no RSMB/flow stage | No | Yes | MIT OR Apache-2.0 |

`video-editor` forked its original React timeline UI from [FreeCut](https://github.com/walterlow/freecut) (MIT) and replaced the browser WebCodecs/Canvas runtime with a native Rust, `wgpu`, and dynamically linked LGPL FFmpeg engine. FilmCraft excels at cross-platform Linux support and NLE interchange (FCPXML, OTIO, AAF), while EffectCraft excels at After Effects-style 3D compositing and 308 VFX shaders. `video-editor` focuses on native hardware 10-bit video, zero-copy `IOSurface`/DX12 frame presentation, GPU optical-flow retiming and vector motion blur, and clean MIT/copyleft composition boundaries.

---

## Key capabilities

- **Zero-copy hardware decode and export**: `VideoToolbox` (macOS) and `D3D11VA` / `NVDEC` (Windows) decode directly into `IOSurface` (Metal) and shared `ID3D11Texture2D` NT handles (DirectX 12) with no CPU frame readback. Exports HEVC Main 10 (`P010`), H.264 (`NV12`), and Apple ProRes 422 / 422 HQ with `O(log N)` VFR seek indexing.
- **16-bit half-float GPU pipeline**: `Rgba16Float` compositor with 28 GPU effects, `.cube` 1D/3D LUTs, color wheels, curves, blend modes, WGSL transitions, corner-pin homography, and live GPU waveform, RGB parade, and vectorscope scopes.
- **Optical-flow retiming and vector motion blur**: Coarse-to-fine bidirectional Lucas-Kanade optical flow (`editor-gpu/src/effects/flow.rs`) drives smooth speed-curve slow motion (`SmoothSlowMotion`) and multi-sample tile-max vector motion blur (`editor-gpu/src/effects/blur.rs`).
- **Real-time `cpal` audio engine**: 48 kHz audio master clock backed by lock-free SPSC ring buffers (`ringbuf`), clip fades, parametric biquad EQ, WSOLA time-stretching, pitch shifting, and ducking envelopes.
- **Typography and Lottie**: `harfrust` text shaping + `skrifa` glyph outlines over 20 bundled `@fontsource` Latin families and background-scanned OS system fonts, alongside `dotlottie-rs` (ThorVG) animations.

---

## Headless MCP for AI agents

`@editor/mcp-server` exposes four deterministic stdio JSON-RPC tools (`search`, `run`, `frame`, `export`) over the same TypeScript timeline commands, undo stack, and native Rust renderer used by the desktop UI:

- **`search`**: Queries the SDK reference and editing/export guides.
- **`run`**: Executes `(project, studio) => ...` mutations atomically (`tmp` -> `fsync` -> `rename`) with rotating backups.
- **`frame`**: Renders any integer frame through the native GPU engine and returns an inline PNG for visual inspection.
- **`export`**: Runs native hardware export (`hevc_main10`, `h264`, `prores_422`, `prores_422_hq`) with AAC/PCM audio muxing.

```sh
# Launch the headless MCP server against a project file
EDITOR_PROJECT=docs/examples/sample-project.json node desktop/packages/mcp-server/src/index.mjs
```

---

## Typed extension architecture

Instead of an unstable runtime plugin ABI, `video-editor` provides **compile-time typed extension points** that keep the core MIT-clean while letting downstream applications inject copyleft or proprietary stages at the composition root. [DroneClean Studio](https://droneclean.app) uses these exact hooks to plug in Gyroflow stabilization (`GPL-3.0-or-later`), DJI D-Log / D-Log M transforms, and optional cloud shadow removal without modifying core shaders:

- **Input color transforms (`InputColorSpace`)**: Register custom WGSL camera log/HDR transforms plus CPU `f64` references into `ColorSpaceRegistry` via `editor_bridge::register_color_space` (`crates/editor-gpu/src/input_color.rs`).
- **Pre-composite GPU video stages (`ClipStageProvider`)**: Intercept decoded `Rgba16Float` textures on the shared `wgpu::Device` in both preview and export via `editor_bridge::register_clip_stage_provider` (`crates/editor-engine/src/scene.rs`).
- **Desktop UI & SDK slots (`EditorExtensions`)**: Inject custom branding, preview overlays, inspector sections, media lifecycle hooks, color profile options, and SDK namespaces via `desktop/packages/host-bridge/src/extensions.ts`.

See [`docs/EXTENDING.md`](docs/EXTENDING.md) for complete Rust and TypeScript code examples.

---

## Open core vs DroneClean Studio

This repository follows an open-core split so the generic video engine stays **100% MIT** while copyleft stabilization and paid cloud GPU inference live cleanly outside it:

| Layer | Where | License & Privacy | What it includes |
|---|---|---|---|
| **MIT core (`video-editor`)** | This public repo (`matteodante/video-editor`) | **MIT**, 100% local, zero network calls or accounts | Rust + `wgpu` 16f compositor, zero-copy HW decode/export (`P010` HEVC, H.264, ProRes), optical-flow speed ramps, vector motion blur, 28 GPU effects, `cpal` audio, React UI, CLI, 4-tool MCP server, and typed extension seams. |
| **Desktop drone layer (DroneClean Studio)** | Private downstream app ([`droneclean.app`](https://droneclean.app/#get-studio)) | **GPL-3.0-or-later** desktop build (required by `gyroflow-core`) | Composes this MIT core via `ClipStageProvider`, `InputColorSpace`, and `EditorExtensions` to embed native Rust Gyroflow stabilization, DJI D-Log / D-Log M color presets, and packaged `.dmg` / `.exe` installers. Free to use locally with no watermarks or paywalls. |
| **Cloud shadow removal (optional)** | DroneClean cloud GPU service | Private service, pay-per-second in credits (600 free credits on sign-up) | Only when a pilot clicks a drone's shadow and presses Clean: the trimmed clip piece is uploaded, tracked, inpainted on cloud GPUs, and dropped back onto the local timeline. Everything else in Studio runs locally on your machine. |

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

Static boundary invariants (`cargo xtask check-boundaries` and `desktop/scripts/check-boundaries.mjs`) enforce platform isolation, scoped `unsafe`, `<VideoViewport/>` frame ownership, `HostBridge` separation, and MIT file provenance ([`ORIGINS.md`](ORIGINS.md)). See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for the crate map.

---

## Quick start

### 1. Build vendored LGPL FFmpeg (required once)

This repository refuses system or Homebrew FFmpeg installations so header bindings, hardware paths, and LGPL compliance stay reproducible.

**macOS (Apple Silicon):**

```sh
sh scripts/build-ffmpeg-shared.sh
```

**Windows 11 (x64, inside WSL + Visual Studio 2022 Build Tools):**

```sh
sh scripts/build-ffmpeg-shared-win.sh
sh scripts/fetch-dxc.sh
```

### 2. Verify workspace and tests

```sh
npm --prefix desktop ci
cargo xtask verify
```

### 3. Run the CLI, standalone app, or benchmark

```sh
# Build the standalone Electron app (`desktop/apps/standalone/dist/`)
npm --prefix desktop/apps/standalone run build

# Render a frame with the native CLI
cargo build --release -p editor-cli
./target/release/editor render docs/examples/sample-project.json \
  --frame 30 \
  --media clip-1=docs/media/demo-highlight.mp4 \
  --out /tmp/frame30.png

# Run the reproducible 4K 10-bit & optical-flow benchmark suite
node scripts/bench-showcase.mjs --runs=5 --ffmpeg-baseline
```

---

## License and credits

- **License**: This repository is released under the [**MIT License**](LICENSE).
- **FFmpeg**: Dynamically links shared **LGPL-2.1-or-later** FFmpeg 9.0.2 libraries built from official source by [`scripts/build-ffmpeg-shared.sh`](scripts/build-ffmpeg-shared.sh) and [`scripts/build-ffmpeg-shared-win.sh`](scripts/build-ffmpeg-shared-win.sh) (`--disable-gpl`, zero non-free codecs).
- **Attributions**: Timeline UI foundations forked from [FreeCut](https://github.com/walterlow/freecut) (MIT). Full per-file provenance and third-party dependency notices live in [`ORIGINS.md`](ORIGINS.md) and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
- **Contributing & Security**: See [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`SECURITY.md`](SECURITY.md).
