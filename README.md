# Video Editor

**True 10-bit GPU desktop video editor and Rust/wgpu engine, built for both manual editing and AI agent workflows.**

![Video Editor desktop UI editing a 60 fps multi-track timeline](docs/media/editor-ui-hero.jpg)

<!-- bench:headline -->

| Exporting a 9-second 4K timeline | Apple M4 | RTX 5070 Ti |
|---|---|---|
| 10-bit HEVC, time | **10.2 s**, 1.7x faster than FilmCraft (H.264 High 10) | **6.0 s**, 2.8x faster than FilmCraft (H.264 High 10) |
| ProRes 422 HQ, time | **9.9 s**, 1.3x faster than FilmCraft, 4.0x faster than EffectCraft | not measured: video-editor exports ProRes only on macOS |
| 8-bit H.264, time | **10.0 s**, 1.1x slower than FilmCraft, 3.5x faster than EffectCraft | **5.9 s**, 1.4x faster than FilmCraft, 7.4x faster than EffectCraft |
| 8-bit H.264, peak memory | **708 MB resident**, 5.0x less than FilmCraft, 8.9x less than EffectCraft | **5,015 MB committed**, 1.5x less than FilmCraft, 1.5x less than EffectCraft |

**Peak memory is not counted the same way on these machines.** Apple M4 counts the resident memory of the largest process and RTX 5070 Ti counts the memory committed by the whole process tree. Compare the memory of two editors on one machine, never the memory of one editor on two machines.

<!-- /bench:headline -->

These numbers are measured, and every file is checked for the bit depth it claims. [Benchmarks](#benchmarks) shows the charts. [docs/BENCHMARKS.md](docs/BENCHMARKS.md) has the method, every result, and what was not measured.

**Direct AI agent control.** Connect Claude or Cursor in one click from the app menu (`catalog`, `search`, `probe`, `beats`, `run`, `frame`, `export`). See the [User Guide](docs/USER_GUIDE.md), [Architecture](docs/ARCHITECTURE.md), and [Extending Guide](docs/EXTENDING.md).

---

## What's New in 2.1.0

`2.1.0` moves the editor to a Rust-owned `Session` and DAG `RenderGraph` with full editorial, motion-design, color, audio, VFX, and plugin workflows on Metal (macOS) and DX12 (Windows):

- **2.5D/3D Compositor & GPU Particles:** 1-node and 2-node cameras with depth of field, directional/point/spot/ambient lights with 2×2 PCF shadow atlas, watertight 3D text/shape extrusion, glTF 2.0 PBR models with studio IBL, and a 50k-particle WGSL compute system.
- **Tracking & Warp:** 2D point, 4-corner planar, and mask tracking, a pure-Rust bundle-adjusted SfM 3D Camera Tracker solving directly to native 3D cameras, plus ARAP Puppet Pin, Mesh/Bezier Warp, and Liquify.
- **Multicam Editing:** Audio FFT and timecode multi-angle sync, live 2×2 / 3×3 multi-angle switching grid, and lossless undoable flatten.
- **Secondary Color, OCIO ACES 2.0 & HDR:** Hue vs Hue/Sat/Lum and Lum vs Sat curves, shot-to-shot color match, upgraded Chroma and Luma keyers, pluggable `RotoProvider` foundation (opt-in SAM 2.1 in `editor-vision`), static OpenColorIO 2.5 ACES 2.0 configs, optional `Rgba32Float` scene-linear compositing, HDR PQ/HLG output, and GPU scopes.
- **Motion Graphics & Typography:** Stackable AE-style Text Animators and Text-on-Path, HarfBuzz BiDi/CJK/Arabic/emoji shaping, procedural Shape Operators (Repeater, Trim, Boolean Merge Paths, Auto-Orient), Value/Speed graph parity, and AE-compatible expressions + Motion Graphics Templates.
- **Pro Audio & Runtime Plugins:** Lock-free 48 kHz Track Mixer with submix buses, sends, automation, ITU-R BS.1770-5 LUFS loudness, 8-stage DSP strip, local Voice Isolation, crash-isolated out-of-process CLAP/VST3/AU audio plugins with automatic PDC, out-of-process OpenFX 1.5 effects, sandboxed `wasmtime` WASM effects, and an After Effects ExtendScript JSON bridge.
- **Editorial, Interchange & Delivery:** GPU Source Monitor, 3/4-point Insert/Overwrite, Ripple/Roll/Slip/Slide 2-up trim, local Whisper transcription & text-based cuts, pure-Rust OTIO/FCPXML 1.10/CMX 3600 EDL/MS-CFB AAF interchange, Collect Project Files, persistent Render Queue, and alpha/mastering delivery (ProRes 4444, WebM VP9 Alpha, DNxHR, AV1, OpenEXR 16f/32f, PNG 8/16).
- **Desktop-First UI:** Dockable Workspaces with second-monitor transmit, compact Icon-Tab Inspector, persistent SSD disk cache, and 10 languages.

---

## Quick Start

### 1. Open the Desktop App (No Terminal Needed)

Download **Video Editor** from the [latest release](https://github.com/matteodante/video-editor/releases/latest): `Video-Editor-arm64.dmg` for Apple silicon Macs, `Video-Editor-x64.exe` for Windows 10 and 11. Or build it from source (below). Import clips, edit on the GPU timeline, and export in 10-bit HEVC or 8-bit H.264, and in 10-bit ProRes on macOS.

The installers are not signed yet. On macOS, drag the app into Applications, open it once, then choose **System Settings › Privacy & Security › Open Anyway**. On Windows, choose **More info › Run anyway** if SmartScreen warns the first time.

### 2. Connect Your AI Agent (1 Click)

- **Inside the app (macOS & Windows):** Open **AI Agents → Connect Claude & Cursor (MCP + Skill)** in the top menu bar.
- **Windows installer:** Check **Configure MCP & Agent Skill** during setup.
- **Optional terminal setup (from a source checkout):**

```sh
npx skills add matteodante/video-editor
node scripts/setup-agent.mjs
```

Preview changes safely with `--dry-run`, or disconnect anytime via **AI Agents → Disconnect AI Agents**.

---

## Built-In Cinema Effects (No Paid Plugins)

All comparisons below come straight from the Rust/wgpu GPU pipeline on the same source clip.

**Optical Flow Slow-Mo (`0.15x` vs `1x` & frame repeat):** smooth motion-compensated interpolation compared against choppy frame repeats.

![Original 1x vs Standard 0.15x vs Optical Flow 0.15x slow motion](docs/media/compare-slowmo.webp)

**180° Vector Motion Blur (RSMB-style):** `24 fps`, `1x to 2.6x` speed ramp, `180°` GPU shutter blur with no extra plugins.

![Original vs 180-degree GPU Vector Motion Blur](docs/media/compare-rsmb.webp)

---

## Benchmarks

Each number is the median of repeated runs of a script in this repository, on the machine named next to it. A machine appears here when its report is in [`docs/bench-data/`](docs/bench-data/).

### A 4K timeline, against other editors

The timeline is 9 seconds of 4K at 59.94 fps. It holds three clips in three codecs with two cross-dissolves, a logo, a title, a colour grade, and an audio mix. Each editor exports it as a 10-bit delivery file, as a 10-bit ProRes master, and as an 8-bit H.264 file.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-competitors-speed-dark.svg">
  <img alt="Bar chart of the seconds each editor takes to export the 4K timeline, for each of the three exports and each measured machine. The summary table below has the same numbers." src="docs/media/chart-competitors-speed-light.svg" width="100%">
</picture>

<!-- bench:summary -->

**Apple M4** (16 GB, macOS 27.2.1), median of 5 runs:

| Editor | 10-bit delivery file | 10-bit master | 8-bit delivery file | Peak memory, resident |
|---|---:|---:|---:|---:|
| **video-editor** | 10.2 s | 9.9 s | 10.0 s | 708 to 731 MB |
| FilmCraft 0.21 | 9.6 s (HEVC hardware, wrote 8-bit)<br>17.2 s (H.264 High 10) | 12.4 s | 9.3 s | 3,566 to 3,778 MB |
| EffectCraft 0.26 | not run | 39.3 s | 35.1 s | 6,274 to 6,636 MB |

**RTX 5070 Ti** (AMD Ryzen 7 9800X3D, 31 GB, Windows 11 Pro), median of 5 runs:

| Editor | 10-bit delivery file | 10-bit master | 8-bit delivery file | Peak memory, committed |
|---|---:|---:|---:|---:|
| **video-editor** | 6.0 s | not measured (video-editor exports ProRes only on macOS) | 5.9 s | 5,015 to 5,549 MB |
| FilmCraft 0.21 | 6.4 s (HEVC hardware, wrote 8-bit)<br>16.8 s (H.264 High 10) | 14.6 s | 8.1 s | 6,618 to 7,431 MB |
| EffectCraft 0.26 | not run | 53.3 s | 43.9 s | 7,440 to 9,038 MB |

**Peak memory is not counted the same way on these machines.** Apple M4 counts the resident memory of the largest process and RTX 5070 Ti counts the memory committed by the whole process tree. Compare the memory of two editors on one machine, never the memory of one editor on two machines.

<!-- /bench:summary -->

Another editor finishes sooner in these cases:

<!-- bench:tradeoff -->

- **10-bit delivery file, Apple M4.** FilmCraft 0.21 (HEVC hardware) finishes in 9.6 s, video-editor in 10.2 s. The file FilmCraft writes there is 8-bit, not the 10-bit that was asked for.
- **8-bit delivery file, Apple M4.** FilmCraft 0.21 (H.264 hardware) finishes in 9.3 s, video-editor in 10.0 s. FilmCraft uses 5.0x the memory to do it.

<!-- /bench:tradeoff -->

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-competitors-ram-dark.svg">
  <img alt="Bar chart of the peak memory each editor uses while it exports the timeline, for each measured machine. The summary table above has the same numbers." src="docs/media/chart-competitors-ram-light.svg" width="100%">
</picture>

### Run it yourself

The script generates its own 4K test clips, so it needs no footage. It loads the built engine, so package the standalone app first or pass `--addon=/path/to/editor_bridge.node`.

```sh
node scripts/bench-competitors.mjs --runs=5
```

Pass `--filmcraft=/path/to/filmcraft-cli` and `--effectcraft=/path/to/effectcraft-cli` to time the other editors too. [docs/BENCHMARKS.md](docs/BENCHMARKS.md) explains how to add your machine to the charts.

---

## Deep Dive (Expandable)

<details>
<summary><strong>One Clip Next to ffmpeg Alone & Included GPU Effects (No Plugins Needed)</strong></summary>

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-export-speed-dark.svg">
  <img alt="Bar chart of frames per second for a graded 4K 10-bit export next to ffmpeg alone on the hardware encoder and ffmpeg alone on a CPU encoder, for each measured machine. The list below has the same numbers." src="docs/media/chart-export-speed-light.svg" width="100%">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-effects-dark.svg">
  <img alt="Frames per second for a full export with an optical-flow speed ramp and 180 degree motion blur, for each measured machine. The list below has the same numbers." src="docs/media/chart-effects-light.svg" width="100%">
</picture>

<!-- bench:ceiling -->

- **4K 10-bit graded export, Apple M4:** 57.4 fps (10.5 s for a 10 s clip). Level with ffmpeg alone on the hardware encoder and 9.4x as fast as ffmpeg alone on the CPU encoder.
- **Optical-flow speed ramp with 180° motion blur, Apple M4:** 26.2 fps (11.5 s for a 5 s clip). One pass, no intermediate file.
- **4K 10-bit graded export, RTX 5070 Ti:** 108.5 fps (5.5 s for a 10 s clip). At 84% of the speed of ffmpeg alone on the hardware encoder and 9.9x as fast as ffmpeg alone on the CPU encoder.
- **Optical-flow speed ramp with 180° motion blur, RTX 5070 Ti:** 144.7 fps (2.1 s for a 5 s clip). One pass, no intermediate file.

<!-- /bench:ceiling -->

The `ffmpeg` rows are a reference, not the limit of the hardware: `ffmpeg` scales the clip on the CPU before the hardware encoder gets it. [docs/BENCHMARKS.md](docs/BENCHMARKS.md) says where each row decoded the clip and what limits each number.

**Included codecs.** 10-bit HEVC Main 10 (SDR + HDR PQ/HLG), H.264, Apple ProRes 422 / 422 HQ / 4444 alpha (ProRes export on macOS; `prores_4444` preserves 10-bit 4:4:4:4 alpha), WebM VP9 Alpha, Avid DNxHR HQ / HQX / 444, AV1 (NVENC / SVT-AV1), OpenEXR 16f/32f and PNG 8/16 RGBA image sequences, plus AAC, Opus, and uncompressed PCM (`16-bit` / `24-bit`) audio.

</details>

<details>
<summary><strong>How the 7 MCP Tools Work (`catalog`, `search`, `probe`, `beats`, `run`, `frame`, `export`)</strong></summary>

1. `catalog`: lists built-in native capabilities and `studio.*` SDK helpers by category, namespace, or substring.
2. `search`: searches the local Studio SDK reference, vertical presets (TikTok / Shorts), color grading docs, and codec flags.
3. `probe`: inspects video, audio, or image metadata natively via the Rust engine (`editor probe`).
4. `beats`: detects music beats and writes sorted timeline markers natively via Rust audio decode.
5. `run`: applies atomic timeline transforms to `project.json` with automatic rotating backups.
6. `frame`: renders any timeline frame via the Rust GPU engine and returns a PNG straight to the AI agent.
7. `export`: hardware-encodes the full timeline or a `[from, to)` subrange to MP4 or MOV.

</details>

<details>
<summary><strong>Architecture & Repository Layout</strong></summary>

| Path | Role |
|---|---|
| `crates/editor-types` | Zero-dependency shared value types, unified `PropertyId`, 3D transforms, blend/color/error enums |
| `crates/editor-core` | Pure deterministic domain crate: `Session`, `commands/`, `compose/`, `render_plan/`, expressions, templates, OTIO/FCPXML/EDL/AAF/AE interchange |
| `crates/editor-media` | FFmpeg demuxer, VFR seek index, lossless trim remux, hardware/software decode & encode |
| `crates/editor-text` | HarfBuzz shaping, BiDi/CJK/Arabic/emoji fallback, `skrifa` glyph outlines, pluggable `FontProvider` |
| `crates/editor-lottie` | `dotlottie-rs` + ThorVG vector animation rasterizer |
| `crates/editor-gpu` | Cross-platform `wgpu` Metal/DX12 compositor, 60+ effects (`effect_chain/`), `scene3d/`, particles, scopes, HDR |
| `crates/editor-ffmpeg-sys` | Vendored LGPL FFmpeg 9.0.2 (`VideoToolbox` / `NVENC` / `D3D11VA` / `libvpx` / `dav1d` / `SVT-AV1` / `Opus`) |
| `crates/editor-color` | Statically linked OpenColorIO 2.5 ACES 2.0 colour management baked into 3D LUTs |
| `crates/editor-vision` | Local ONNX Runtime host for Whisper base transcription and opt-in SAM 2.1 segmentation |
| `crates/editor-audio-host` | Crash-isolated out-of-process CLAP / VST3 / AU audio plugin host (`editor-audio-worker`) with PDC |
| `crates/editor-plugins` | Crash-isolated OpenFX 1.5 host (`editor-ofx-worker`) + sandboxed `wasmtime` WASM effect runtime |
| `crates/editor-engine` | `EngineApi`, DAG `render_graph/`, VRAM+SSD disk cache, `playback/`, 48 kHz audio mixer, trackers, SfM camera solver, `RenderQueue`, `project_collect` |
| `crates/editor-bridge` | Modular N-API bridge exposing `EngineApi` and keyed viewport streams to Electron workers |
| `crates/editor-cli` | Standalone `editor` binary (`probe`, `apply`, `catalog`, `frame`, `render`, `export`, `interchange`, `render-queue`, `transcribe`, `captions`) |
| `crates/editor-addon` | Native Node-API (`.node`) cdylib wrapper over `editor-bridge` |
| `desktop/packages/editor-ui` | Desktop-first React + Vite UI (`EN`, `IT`, `ES`, `FR`, `DE`, `PT-BR`, `TR`, `JA`, `KO`, `ZH`) |
| `desktop/packages/mcp-server` | Local stdio MCP server + [scripts/setup-agent.mjs](scripts/setup-agent.mjs) |
| `skills/video-editor/SKILL.md` | Agent Skill workflow instructions (`npx skills add matteodante/video-editor`) |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/EXTENDING.md](docs/EXTENDING.md), and [docs/USER_GUIDE.md](docs/USER_GUIDE.md) for deep architecture, plugin/extension APIs, and end-to-end workflows.

</details>

<details>
<summary><strong>Build & Verify From Source</strong></summary>

```sh
# 1. Build the vendored native libraries into vendor/
sh scripts/build-ffmpeg-shared.sh        # LGPL FFmpeg, macOS arm64 (or build-ffmpeg-shared-win.sh in WSL)
sh scripts/build-ocio-static.sh          # static OpenColorIO, macOS arm64 (or build-ocio-static-win.sh from Git Bash in an MSVC x64 developer shell)
sh scripts/fetch-onnxruntime.sh          # pinned ONNX Runtime for local transcription; the packagers ship it
sh scripts/fetch-dxc.sh                  # Windows x64 only (dxcompiler.dll)
export EDITOR_FFMPEG_DIR="$PWD/vendor/ffmpeg/macos-arm64" EDITOR_OCIO_DIR="$PWD/vendor/ocio/macos-arm64"  # Windows: windows-x86_64 and windows-x64

# 2. Install desktop dependencies & run full workspace verification
npm --prefix desktop ci
cargo xtask verify

# 3. Package standalone desktop app (macOS needs Google Chrome / CHROME_PATH for the app icon; Windows needs Inno Setup 6)
npm --prefix desktop/apps/standalone run package:dmg   # or package:mac / package:win
npm --prefix desktop/apps/standalone run package:win-installer
```

See [ORIGINS.md](ORIGINS.md) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for clean-room origins and dependency attribution.

</details>

---

## Sponsors

Video Editor is sponsored by [**DroneClean**](https://droneclean.app).

## Built With This Engine

[**DroneClean Studio**](https://droneclean.app) extends `video-editor` with Gyroflow stabilization and optional cloud shadow removal for FPV & aerial creators.

## License & Attribution

Dual-licensed under [**AGPL-3.0-or-later**](LICENSE) and an optional [**Commercial License**](LICENSE-COMMERCIAL.md). If you fork, redistribute, or build upon this project, preserve the copyright notice and attributions in [**NOTICE**](NOTICE).

<details>
<summary>Notice preview (`NOTICE`)</summary>

> Video Editor: Copyright (C) 2026 Matteo Dante (`https://github.com/matteodante/video-editor`).
> Original clean-room Rust, wgpu, and FFmpeg engine, desktop UI shell, and MCP control server. Keep `NOTICE` and `THIRD_PARTY_NOTICES.md` intact.

</details>
