# video-editor

A fast, local-first native video editor built with **Rust**, **wgpu** (Metal / DirectX 12), dynamically linked **FFmpeg 9.0.2 (LGPL-2.1)**, **Electron**, and a headless **Model Context Protocol (MCP)** server.

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![FFmpeg: LGPL-2.1](https://img.shields.io/badge/FFmpeg-LGPL--2.1-green.svg)](scripts/build-ffmpeg-shared.sh)

No accounts, no cloud uploads, no tracking: media stays on disk while hardware decoding, 16-bit half-float GPU color/effects compositing, real-time audio mixing, and hardware export run locally on your GPU and CPU.

---

## Visual Output & Demo

Rendered end-to-end by this native Rust + `wgpu` engine from 4K 10-bit (`yuv420p10le`, 59.94 fps) source clips:

| Alpine Flight (10-bit source -> GPU grade + transition) | Mountain Lake Sequence |
|---|---|
| ![Alpine flight frame](docs/media/hero-alpine-flight.jpg) | ![Lake edit frame](docs/media/hero-lake-edit.jpg) |

> **Demo video (1080p @ 59.94 fps, 10.0s, H.264 + AAC)**: [`docs/media/demo-highlight.mp4`](docs/media/demo-highlight.mp4)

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
  Engine --> GPU["editor-gpu (wgpu 16f compositor, effects, scopes)"]
  Engine --> Media["editor-media (FFmpeg 9.0.2 LGPL HW decode/encode)"]
  Engine --> Text["editor-text (harfrust + skrifa)"]
  Engine --> Lottie["editor-lottie (dotlottie + ThorVG)"]
```

- **Zero-Copy Hardware Video Path**: Hardware decode (`VideoToolbox` on macOS, `D3D11VA` / `NVDEC` on Windows) feeds native GPU textures (`IOSurface` -> Metal on macOS; `ID3D11Texture2D` NT shared handles -> DirectX 12 on Windows) directly into `wgpu` without CPU frame readback during preview or export.
- **Strict Boundary Checks**: `cargo xtask check-boundaries` and `desktop/scripts/check-boundaries.mjs` statically enforce platform isolation, scoped `unsafe`, `<VideoViewport/>` texture ownership, `HostBridge` separation, and MIT file provenance ([`ORIGINS.md`](ORIGINS.md)).
- See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) for the full crate breakdown.

---

## Key Capabilities

- **Hardware Decode & Export**: HEVC Main 10 (`P010`), H.264 (`NV12`), and Apple ProRes 422 / 422 HQ (macOS) with `AudioToolbox` / FFmpeg AAC & PCM audio muxing, exact CFR/VFR packet indexing (`O(log N)` seek), and hardware frame-accurate export.
- **16-Bit Half-Float GPU Pipeline**: Color grading, 1D/3D `.cube` LUTs, tone curves, optical flow, vector motion blur, blend modes, 28 GPU effects, WGSL transitions, keyframe graphs, expressions, corner-pin homography, and live GPU waveform / RGB parade / vectorscope scopes.
- **Real-Time Audio Engine**: `cpal` 48 kHz audio output synchronized via lock-free SPSC ring buffers (`ringbuf`) with multi-track mixing, clip fades, parametric biquad EQ, WSOLA time-stretching, pitch shifting, and ducking envelopes.
- **Typography, Vectors & Lottie**: Native `harfrust` text shaping + `skrifa` glyph outlines over 20 bundled `@fontsource` Latin families plus background-scanned OS system fonts, alongside `dotlottie-rs` (ThorVG) animation playback.
- **AI-Ready Headless MCP Server**: 4-tool Model Context Protocol stdio server (`search`, `run`, `frame`, `export`) allowing coding agents to inspect projects, run atomic JSON timeline mutations with rotating backups, render PNG frames for visual verification, and trigger hardware exports.

---

## Measured Performance

Measured on real 4K 10-bit 59.94 fps workloads after the standalone concurrency & caching hardening pass:

| Machine / OS | Workload | Measured Result |
|---|---|---|
| **Apple M4 (16 GB)** | 2,040-frame (`34.03s`) `3840x2160` 10-bit HEVC `P010` @ `59.94 fps` export with transitions, color grades & AAC audio | **43.6 fps** (`46.8 s`), `508.41 MB` |
| **Apple M4 (16 GB)** | 22-clip multi-codec playback, seek & scrub stress test | **PASS** — `0` leaked threads, decoders, or surface leases |
| **Windows 11 (RTX 5070 Ti)** | 4K HEVC + variable-frame-rate screen-recording zero-copy D3D11/D3D12 stress test | **PASS** — `0` leaked threads, decoders, or surface leases |

---

## Quick Start

### 1. Build Vendored LGPL FFmpeg (Required Once)

This repository intentionally refuses system or Homebrew FFmpeg installations so header bindings, hardware paths, and LGPL licensing stay reproducible.

**macOS (Apple Silicon):**

```sh
sh scripts/build-ffmpeg-shared.sh
```

**Windows 11 (x64, inside WSL + Visual Studio 2022 Build Tools):**

```sh
sh scripts/build-ffmpeg-shared-win.sh
sh scripts/fetch-dxc.sh
```

### 2. Verify Workspace & Tests

```sh
npm --prefix desktop ci
cargo xtask verify
```

`cargo xtask verify` runs `rustfmt`, `clippy --workspace --all-targets -- -D warnings`, all Rust workspace unit/integration tests, static MIT & architecture boundary checks, TypeScript `--noEmit`, and desktop node tests.

### 3. Build Desktop App / CLI / Run MCP

```sh
# Build the standalone Electron app (`desktop/apps/standalone/dist/`)
npm --prefix desktop/apps/standalone run build

# Or build and run the native CLI directly
cargo build --release -p editor-cli
./target/release/editor render docs/examples/sample-project.json \
  --frame 30 \
  --media clip-1=docs/media/demo-highlight.mp4 \
  --out /tmp/frame30.png

# Or launch the headless MCP server over stdio
EDITOR_PROJECT=docs/examples/sample-project.json node desktop/packages/mcp-server/src/index.mjs
```

---

## Extensibility & Plugin Hooks

To keep this core strictly **MIT** while supporting specialized or copyleft workflows cleanly in external repositories:

- **Custom GPU Video Stages (`VideoStage`)**: Register custom pre-composite GPU compute/render passes (e.g., third-party optical stabilization or AI denoising) cleanly via `editor-gpu`.
- **Custom Input Color Spaces (`ColorSpaceRegistry`)**: Plug camera-specific transfer functions into the 16-bit half-float pipeline without modifying core shaders.
- **Desktop Extensions (`EditorExtensions`)**: Inject branded tabs, inspector panels, or cloud integrations from a separate composition root (see `desktop/packages/host-bridge/src/extensions.ts`).

---

## License & Credits

- **License**: This repository's code is released under the [**MIT License**](LICENSE).
- **FFmpeg**: Dynamically links shared **LGPL-2.1-or-later** FFmpeg 9.0.2 libraries built from official source by [`scripts/build-ffmpeg-shared.sh`](scripts/build-ffmpeg-shared.sh) and [`scripts/build-ffmpeg-shared-win.sh`](scripts/build-ffmpeg-shared-win.sh) (`--disable-gpl` / no non-free codecs).
- **Attributions**: Built on UI/timeline foundations originally forked from [FreeCut](https://github.com/walterlow/freecut) (MIT). Full per-file provenance and third-party dependency notices live in [`ORIGINS.md`](ORIGINS.md) and [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).
