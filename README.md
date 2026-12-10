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

**Direct AI agent control.** Connect Claude or Cursor in one click from the app menu (`catalog`, `search`, `probe`, `beats`, `run`, `frame`, `export`).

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

**Included codecs.** 10-bit HEVC Main 10, H.264, Apple ProRes 422 and 422 HQ (ProRes export on macOS only), AV1, AAC, and uncompressed PCM (`16-bit` and `24-bit`).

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
| `crates/editor-core` | Timeline schema, math, optical-flow retiming, keyframe curves |
| `crates/editor-gpu` | Cross-platform `wgpu` Metal/DX12 compositor & color shaders |
| `crates/editor-ffmpeg-sys` | Vendored LGPL FFmpeg 9.0.2 (`VideoToolbox` / `NVENC` / `MediaFoundation`) |
| `crates/editor-color` | OpenColorIO colour management, statically linked, baked into 3D LUTs |
| `crates/editor-vision` | Local Whisper transcription over ONNX Runtime |
| `crates/editor-engine` | Real-time playback scheduler, cache rings, audio mixer |
| `crates/editor-addon` | Native Node-API (`napi`) bridge embedded in Electron |
| `desktop/packages/editor-ui` | React + Vite multi-track UI (`EN`, `IT`, `ES`, `FR`, `DE`, `PT-BR`, `TR`, `JA`, `KO`, `ZH`) |
| `desktop/packages/mcp-server` | Local stdio MCP server + [scripts/setup-agent.mjs](scripts/setup-agent.mjs) |
| `skills/video-editor/SKILL.md` | Agent Skill workflow instructions (`npx skills add matteodante/video-editor`) |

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
