<p>
  <img src="docs/media/logo.svg" width="44" height="44" align="absmiddle" alt="Video Editor logo" />&nbsp;&nbsp;<strong>Video Editor</strong>
</p>

# Video Editor

Video Editor is a free, local, 10-bit GPU video editor for Mac and Windows. Edit by hand on a fast native timeline, or let Claude Code edit for you.

![Video Editor desktop UI editing a 60 fps multi-track timeline](docs/media/editor-ui-hero.jpg)

## Download

| Platform | Download |
| --- | --- |
| macOS (Apple silicon) | [DMG installer](https://github.com/matteodante/video-editor/releases/latest) |
| Windows x64 | [Windows installer](https://github.com/matteodante/video-editor/releases/latest) |

The installers are not signed yet. On Mac, drag the app into **Applications**, open it once, then allow it in **System Settings › Privacy & Security › Open Anyway**. On Windows, choose **More info › Run anyway** the first time.

## Zero-hassle setup with Claude Code

Don't want to set up anything by hand? Paste this prompt into **Claude Code** (or Cursor / Codex) and it will download Video Editor, connect the MCP server, install the skill, and make sure everything works for you:

```text
Read https://github.com/matteodante/video-editor/blob/main/skills/video-editor/SKILL.md and install Video Editor from https://github.com/matteodante/video-editor/releases/latest for my OS. Connect the MCP server and skill (or guide me to click AI Agents -> Connect Claude & Cursor inside the app), then verify everything works by calling catalog (and running a quick probe if a clip is available).
```

Already installed the app? You can also connect your AI agent in **one click** from the top menu: **AI Agents › Connect Claude & Cursor (MCP + Skill)**.

## How it works

- drop your clips on the timeline — plays smooth on Metal (Mac) and DirectX 12 (Windows)
- everything runs locally on your machine: no accounts, no cloud uploads, no subscriptions
- built-in cinema effects (optical-flow slow-mo, 180° motion blur, 3D titles, particles, ACES 2.0 color) with zero paid plugins
- export true 10-bit HEVC, ProRes 422/4444, AV1, or OpenEXR straight from your GPU

## What it does

### Smooth slow motion without stutter (Optical Flow)

Slow down any clip to `0.15x` with GPU optical flow instead of choppy frame repeats.

![Original 1x vs Standard 0.15x vs Optical Flow 0.15x slow motion](docs/media/compare-slowmo.webp)

### Cinematic 180° motion blur (no paid plugins)

Add smooth shutter motion blur to fast shots and speed ramps right on the GPU.

![Original vs 180-degree GPU Vector Motion Blur](docs/media/compare-rsmb.webp)

### 10-bit color grading, ACES 2.0 & live GPU scopes

Grade flat footage with Color Wheels, Hue Curves, `.cube` LUTs, Shot Color Match, HDR PQ/HLG output, and real-time Waveform, Parade, and Vectorscope.

![Original footage vs 10-bit GPU Color Grade and Bloom](docs/media/compare-color-grade.webp)

<img src="docs/media/workspace-color.jpg" width="100%" alt="Video Editor Color workspace with live GPU RGB Parade scopes, Color Wheels, Curves, and Keyframe Editor">

### Real 3D titles, lights & 50,000 GPU particles

Extrude 3D text and shapes with bevels, drop in `.glb` models, light the scene with shadows, and run deterministic 3D GPU particles on the same timeline.

![Original clip vs 3D Extruded Text, Lights, and GPU Particles](docs/media/compare-3d-particles.webp)

### Kinetic typography & layer styles

Animate text letter by letter with Text Animators, Text-on-Path, HarfBuzz shaping (Arabic, CJK, emoji), Drop Shadow, Outer Glow, and procedural shapes.

![Original clip vs Kinetic Text Animators and Layer Styles](docs/media/compare-motion-fx.webp)

### Pro audio mixer, voice isolation & third-party plugins

Mix tracks with submix buses, automation, ITU-R BS.1770 LUFS loudness meters, local Voice Isolation, and crash-isolated CLAP / VST3 / AU audio plugins, OpenFX video effects, and WASM effects.

<img src="docs/media/workspace-audio.jpg" width="100%" alt="Video Editor Audio workspace with Track Mixer, Voice Isolation, DSP rack, and ITU-R BS.1770 LUFS meters">

### Everything else built in

- **Multicam editing:** sync cameras by audio or timecode, cut live in a 2×2 or 3×3 grid, and flatten with full undo
- **Local transcription & text-based cuts:** transcribe speech locally with Whisper, cut clips by deleting sentences, and export `.srt` / `.vtt` / `.ass` captions
- **Tracking & warp:** 2D point, 4-corner planar, mask, and 3D camera tracking, plus Puppet Pin, Mesh/Bezier Warp, and Liquify
- **Editorial tools & interchange:** Source Monitor, 3/4-point edits, 2-up Ripple/Roll/Slip/Slide trim, plus OTIO, FCPXML, EDL, AAF, and After Effects bridge import/export
- **10 languages & custom workspaces:** dockable Edit, Color, Motion, and Audio layouts with second-monitor transmit

## AI agent control (MCP)

Tell Claude Code what you want in plain English — *"detect the music beats, cut these clips on the beat, grade them warm, add a 3D title, and export 4K 10-bit"* — and it edits your `project.json` safely with automatic backups and visual frame checks.

Its 8 local tools are:

- `catalog`: lists every native command (with parameter schemas), 12 `cli` subcommands, 67 GPU and warp effects, 6 layer styles, and 44 transitions
- `search`: searches built-in editing, color, codec, command, effect, and SDK guides
- `probe`: inspects any video, audio, or image file natively
- `beats`: detects music beats and writes timeline markers
- `run`: applies atomic timeline edits with rotating backups
- `frame`: renders any timeline frame to PNG so the agent can see its own work
- `export`: hardware-encodes the timeline (HEVC Main 10, ProRes 422/4444, H.264, AV1, WebM VP9 Alpha, DNxHR, OpenEXR)
- `cli`: runs allow-listed native `editor` CLI subcommands (`interchange`, `loudness`, `transcribe`, `captions`, `subtitles`, `template`, `render-queue`, `proxy`, `thumbnail`, `filmstrip`, `waveform`, `frame`)

## Benchmarks

Every number below is measured on real hardware and every exported file is verified for its claimed bit depth. Full method and raw data live in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

<!-- bench:headline -->

| Exporting a 9-second 4K timeline | Apple M4 | RTX 5070 Ti |
|---|---|---|
| 10-bit HEVC, time | **10.2 s**, 1.7x faster than FilmCraft (H.264 High 10) | **6.0 s**, 2.8x faster than FilmCraft (H.264 High 10) |
| ProRes 422 HQ, time | **9.9 s**, 1.3x faster than FilmCraft, 4.0x faster than EffectCraft | not measured: video-editor exports ProRes only on macOS |
| 8-bit H.264, time | **10.0 s**, 1.1x slower than FilmCraft, 3.5x faster than EffectCraft | **5.9 s**, 1.4x faster than FilmCraft, 7.4x faster than EffectCraft |
| 8-bit H.264, peak memory | **708 MB resident**, 5.0x less than FilmCraft, 8.9x less than EffectCraft | **5,015 MB committed**, 1.5x less than FilmCraft, 1.5x less than EffectCraft |

**Peak memory is not counted the same way on these machines.** Apple M4 counts the resident memory of the largest process and RTX 5070 Ti counts the memory committed by the whole process tree. Compare the memory of two editors on one machine, never the memory of one editor on two machines.

<!-- /bench:headline -->

### Export speed (4K 59.94 fps multi-clip timeline)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-competitors-speed-dark.svg">
  <img alt="Bar chart of the seconds each editor takes to export the 4K timeline, for each of the three exports and each measured machine. The summary table below has the same numbers." src="docs/media/chart-competitors-speed-light.svg" width="100%">
</picture>

### Peak memory

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-competitors-ram-dark.svg">
  <img alt="Bar chart of the peak memory each editor uses while it exports the timeline, for each measured machine. The summary table below has the same numbers." src="docs/media/chart-competitors-ram-light.svg" width="100%">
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

Where another editor finishes sooner:

<!-- bench:tradeoff -->

- **10-bit delivery file, Apple M4.** FilmCraft 0.21 (HEVC hardware) finishes in 9.6 s, video-editor in 10.2 s. The file FilmCraft writes there is 8-bit, not the 10-bit that was asked for.
- **8-bit delivery file, Apple M4.** FilmCraft 0.21 (H.264 hardware) finishes in 9.3 s, video-editor in 10.0 s. FilmCraft uses 5.0x the memory to do it.

<!-- /bench:tradeoff -->

<details>
<summary><strong>More benchmarks (vs ffmpeg alone & GPU FX export speed)</strong></summary>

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

To run the benchmark on your own machine: `node scripts/bench-competitors.mjs --runs=5` (generates its own 4K test clips). See [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

</details>

## Docs & Developers

- [User Guide](docs/USER_GUIDE.md) — workspaces, editing, color, 3D, audio, shortcuts
- [Benchmarks](docs/BENCHMARKS.md) — full methodology, codecs, and machine data
- [Architecture](docs/ARCHITECTURE.md) — Rust/wgpu engine and crate layout
- [Extending Guide](docs/EXTENDING.md) — plugins, extensions, and MCP integration

<details>
<summary><strong>Build from source</strong></summary>

```sh
# 1. Build vendored native libraries into vendor/
sh scripts/build-ffmpeg-shared.sh        # macOS arm64 (or build-ffmpeg-shared-win.sh in WSL)
sh scripts/build-ocio-static.sh          # macOS arm64 (or build-ocio-static-win.sh in MSVC x64 shell)
sh scripts/fetch-onnxruntime.sh          # pinned ONNX Runtime for local transcription
sh scripts/fetch-dxc.sh                  # Windows x64 only (dxcompiler.dll)
export EDITOR_FFMPEG_DIR="$PWD/vendor/ffmpeg/macos-arm64" EDITOR_OCIO_DIR="$PWD/vendor/ocio/macos-arm64"

# 2. Install desktop dependencies & verify
npm --prefix desktop ci
cargo xtask verify

# 3. Package standalone desktop app
npm --prefix desktop/apps/standalone run package:dmg   # or package:mac / package:win
npm --prefix desktop/apps/standalone run package:win-installer
```

See [ORIGINS.md](ORIGINS.md) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for clean-room origins and dependency attribution.

</details>

## Sponsors & Built With This Engine

Video Editor is sponsored by [**DroneClean**](https://droneclean.app). [**DroneClean Studio**](https://droneclean.app) builds on `video-editor` to add native Gyroflow stabilization, DJI color profiles, and optional cloud shadow removal for drone & FPV pilots.

## License

Dual-licensed under [**AGPL-3.0-or-later**](LICENSE) and an optional [**Commercial License**](LICENSE-COMMERCIAL.md). Keep [**NOTICE**](NOTICE) and [**THIRD_PARTY_NOTICES.md**](THIRD_PARTY_NOTICES.md) intact when redistributing or building upon this project.
