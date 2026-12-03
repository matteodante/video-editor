# Video Editor

**True 10-bit GPU desktop video editor and Rust/wgpu engine, built for both manual editing and AI agent workflows.**

![Video Editor desktop UI editing a 60 fps multi-track timeline](docs/media/editor-ui-hero.jpg)

- **3.2x faster true 10-bit export:** `11.6 s` HEVC Main 10 (`46.5 fps`) and `12.0 s` ProRes 422 HQ on a 9 s 4K mixed-codec timeline (Apple M4).
- **4.1x to 7.8x less RAM:** `872 MB` peak RAM (`6.7 s` CPU work) vs `3.6 to 6.8 GB` (`251 to 382 s` CPU) for headless browser/FFmpeg pipelines.
- **Direct AI agent control:** Connect Claude or Cursor in one click from the app menu (`search`, `run`, `frame`, `export`).

---

## Quick Start

### 1. Open the Desktop App (No Terminal Needed)

Download **Video Editor** from the [latest release](https://github.com/matteodante/video-editor/releases/latest): `Video-Editor-arm64.dmg` for Apple silicon Macs, `Video-Editor-x64.exe` for Windows 10 and 11. Or build it from source (below). Import clips, edit on the GPU timeline, and export in 10-bit HEVC, H.264, or ProRes (on macOS).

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

## Benchmarks (Public & Reproducible)

Run the exact 5-round mixed-codec 4K @ 59.94 fps benchmark yourself (it generates synthetic 4K 10-bit HEVC, 8-bit H.264, ProRes 422 HQ, transitions, PNG overlay, text, color grade, and stereo audio automatically):

```sh
node scripts/bench-competitors.mjs --runs=5
```

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-competitors-speed-dark.svg">
  <img alt="Real 4K 10-bit mixed timeline export speed vs competitors on Apple M4" src="docs/media/chart-competitors-speed-light.svg" width="800">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-competitors-ram-dark.svg">
  <img alt="Peak RAM and CPU work vs competitors on Apple M4" src="docs/media/chart-competitors-ram-light.svg" width="800">
</picture>

### Summary vs Alternatives (Apple M4 16 GB, 5-Run Median)

| Editor | True 10-bit Deliverable | ProRes 422 HQ | Peak RAM (ProRes) | Open Source & AI MCP |
|---|---|---|---|---|
| **video-editor (this repo)** | **11.6 s (`46.5 fps`, HEVC 10)** | **12.0 s (`45.1 fps`)** | **872 MB (`6.7 s` CPU)** | **Yes (AGPL / Commercial + MCP)** |
| **FilmCraft v0.21.0** | `37.2 s` (`14.5 fps`, H.264-10) | `30.3 s` (`17.8 fps`) | `3,569 MB` (`251 s` CPU) | Proprietary CLI (`HEVC HW = 8-bit`) |
| **EffectCraft CLI v0.26.0** | `0.74 fps` (HEVC 10 CPU) | `48.0 s` (`11.3 fps`) | `6,838 MB` (`382 s` CPU) | Open Source CLI |
| **DaVinci Resolve Free** | N/A (`Windows locks 10-bit H.264/HEVC`) | GUI-only | GUI-only | Closed (`Scripting locks at $295 Studio`) |

> **Honest 8-bit trade-off:** When 10-bit precision is not needed (`H.264 8-bit`), FilmCraft runs slightly faster on Apple M4 (`10.1 s` vs `11.5 s` here) while consuming `4.8x` more RAM (`3,804 MB` vs `795 MB`). Full hardware ceilings, commands, and per-codec tables live in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

---

## Deep Dive (Expandable)

<details>
<summary><strong>Hardware Export Ceiling & Included GPU Effects (No Plugins Needed)</strong></summary>

<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-export-speed-dark.svg">
  <img alt="4K 10-bit HEVC export speed vs raw VideoToolbox and CPU libx265" src="docs/media/chart-export-speed-light.svg" width="800">
</picture>

- **GPU Effects Built-In:** `55.4 fps` graded 4K 10-bit export; `24.9 fps` optical-flow speed ramping, 180-degree vector motion blur, LUTs, and color wheels with `0 GB` intermediate disk files.
- **Included Codecs:** 10-bit HEVC Main 10, H.264, Apple ProRes 422 and 422 HQ, AV1, AAC, and uncompressed PCM (`16-bit` and `24-bit`).

</details>

<details>
<summary><strong>How the 4 MCP Tools Work (`search`, `run`, `frame`, `export`)</strong></summary>

1. `search`: searches the local Studio SDK reference, vertical presets (TikTok / Shorts), color grading docs, and codec flags.
2. `run`: applies atomic timeline transforms to `project.json` with automatic rotating backups.
3. `frame`: renders any timeline frame via the Rust GPU engine and returns a PNG straight to the AI agent.
4. `export`: hardware-encodes the full timeline or a `[from, to)` subrange to MP4 or MOV.

</details>

<details>
<summary><strong>Architecture & Repository Layout</strong></summary>

| Path | Role |
|---|---|
| `crates/editor-core` | Timeline schema, math, optical-flow retiming, keyframe curves |
| `crates/editor-renderer` | Cross-platform `wgpu` Metal/Vulkan/DX12 compositor & color shaders |
| `crates/editor-ffmpeg` | Vendored LGPL FFmpeg 8.1 (`VideoToolbox` / `NVENC` / `MediaFoundation`) |
| `crates/editor-engine` | Real-time playback scheduler, cache rings, audio mixer |
| `crates/editor-addon` | Native Node-API (`napi`) bridge embedded in Electron |
| `desktop/packages/editor-ui` | React + Vite multi-track UI (`EN`, `IT`, `ES`, `FR`, `DE`, `PT-BR`, `TR`, `JA`, `KO`, `ZH`) |
| `desktop/packages/mcp-server` | Local stdio MCP server + [scripts/setup-agent.mjs](scripts/setup-agent.mjs) |
| `skills/video-editor/SKILL.md` | Agent Skill workflow instructions (`npx skills add matteodante/video-editor`) |

</details>

<details>
<summary><strong>Build & Verify From Source</strong></summary>

```sh
# 1. Build vendored LGPL FFmpeg shared libraries
sh scripts/build-ffmpeg-shared.sh        # macOS arm64 (or build-ffmpeg-shared-win.sh in WSL)

# 2. Install desktop dependencies & run full workspace verification
npm --prefix desktop ci
cargo xtask verify

# 3. Package standalone desktop app
npm --prefix desktop/apps/standalone run package:dmg   # or package:mac / package:win
```

See [ORIGINS.md](ORIGINS.md) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for clean-room origins and dependency attribution.

</details>

---

## Built With This Engine

[**DroneClean Studio**](https://droneclean.app) extends `video-editor` with Gyroflow stabilization and optional cloud shadow removal for FPV & aerial creators.

## License & Attribution

Dual-licensed under [**AGPL-3.0-or-later**](LICENSE) and an optional [**Commercial License**](LICENSE-COMMERCIAL.md). If you fork, redistribute, or build upon this project, preserve the copyright notice and attributions in [**NOTICE**](NOTICE).

<details>
<summary>Notice preview (`NOTICE`)</summary>

> Video Editor: Copyright (C) 2026 Matteo Dante (`https://github.com/matteodante/video-editor`).
> Original clean-room Rust, wgpu, and FFmpeg engine, desktop UI shell, and MCP control server. Keep `NOTICE` and `THIRD_PARTY_NOTICES.md` intact.

</details>
