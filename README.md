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
Read https://github.com/matteodante/video-editor/blob/main/skills/video-editor/SKILL.md and install Video Editor from https://github.com/matteodante/video-editor/releases/latest for my OS. Connect the MCP server and skill (or guide me to click AI Agents -> Connect Claude & Cursor inside the app), then verify everything works by running a quick probe test.
```

Already installed the app? Connect your AI agent in **one click** from the top menu: **AI Agents › Connect Claude & Cursor (MCP + Skill)**.

## How it works

- drop your clips on the timeline — plays smooth on Metal (Mac) and DirectX 12 (Windows)
- everything runs locally on your machine: no accounts, no cloud uploads, no subscriptions
- 67 GPU effects, 45 transitions, 3D titles, particles, ACES 2.0 color, and optical-flow slow-mo built in — zero paid plugins
- export true 10-bit HEVC, ProRes 422/4444, AV1, DNxHR, or OpenEXR straight from your GPU

## Visual Showcase (Before & After)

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

Extrude 3D text and shapes with bevels, drop in `.glb` models, light the scene with soft shadows, and run deterministic 3D GPU particles on the same timeline.

![Original clip vs 3D Extruded Text, Lights, and GPU Particles](docs/media/compare-3d-particles.webp)

### Kinetic typography & layer styles

Animate text letter by letter with Text Animators, Text-on-Path, HarfBuzz shaping (Arabic, CJK, emoji), Drop Shadow, Outer Glow, and procedural shapes.

![Original clip vs Kinetic Text Animators and Layer Styles](docs/media/compare-motion-fx.webp)

### Pro audio mixer, voice isolation & third-party plugins

Mix tracks with submix buses, automation, ITU-R BS.1770 LUFS loudness meters, local Voice Isolation, and crash-isolated CLAP / VST3 / AU, OpenFX, and WASM plugins.

<img src="docs/media/workspace-audio.jpg" width="100%" alt="Video Editor Audio workspace with Track Mixer, Voice Isolation, DSP rack, and ITU-R BS.1770 LUFS meters">

## Everything Built In

### Editorial & Timeline (Full NLE)

- **Multi-track GPU timeline** with real-time Metal & DirectX 12 playback, persistent SSD disk cache, snapping, markers, and undoable history
- **Source Monitor & 3/4-point editing:** mark In/Out (`I`/`O`), track targeting, sync locks, Insert/Overwrite, and `fitToFill` speed matching
- **Dynamic 2-up trim tools:** Ripple, Roll, Slip, and Slide trim (`T`/`Y`/`U`), Razor (`C`), Rate Stretch (`R`), and Ripple Delete with automatic transition handle repair
- **J / K / L shuttle** forward and backward with reverse audio scrubbing
- **Multicam editing:** sync angles by audio FFT or timecode, switch live in a 2×2 or 3×3 grid, and flatten with full undo
- **Nested compositions (Precomps):** Time Remapping, Continuous Rasterization, and Alpha/Luma Track Mattes
- **Local Whisper transcription & text-based cuts:** transcribe speech locally (zero cloud), cut clips by deleting sentences or pauses from the transcript, and export `.srt` / `.vtt` / `.ass` captions

### Effects, Motion Graphics, 3D & VFX

- **67 GPU & warp effects:** Color Wheels, Curves, Hue Curves, `.cube` LUTs, Glow, Vignette, Film Grain, RGB Split, Fluted/Ripple Glass, CRT, VHS, Pixel Sort, Glitch, Blur/Sharpen, Displacement Map, and more
- **45 GPU transitions & 6 Layer Styles:** Drop Shadow, Inner Shadow, Outer Glow, Inner Glow, Bevel, and Stroke
- **Keying & masks:** upgraded Chroma Key and Luma Key with matte view & spill suppression, animated Bezier masks with boolean modes and feather/expansion
- **Tracking & warp:** 2D point, 4-corner planar, mask tracking, pure-Rust **3D Camera Tracker (SfM)**, ARAP Puppet Pin, Mesh Warp, Bezier Warp, and Liquify
- **2.5D/3D compositor & particles:** 1/2-node cameras with Depth of Field, Directional/Point/Spot/Ambient lights with 2×2 PCF soft shadows, 3D extruded text/shapes, `.glb`/`.gltf` PBR models with IBL, and up to 50k deterministic GPU particles
- **Typography, expressions & templates:** stackable Text Animators (Range/Wiggly), Text-on-Path, HarfBuzz shaping (BiDi, Arabic, CJK, variable fonts, emoji), procedural shape operators (Repeater, Trim Paths, Taper, Wiggle, Merge Paths), Lottie/dotLottie, Value & Speed Graph Editor, After Effects–compatible expressions (`wiggle`, `loopOut`, `sourceRectAtTime`...), and reusable Motion Graphics Templates

### Color, ACES 2.0 & HDR

- **OpenColorIO 2.5 (ACES 2.0)** statically linked with optional `float32` scene-linear compositing
- **Primary & secondary grading:** Color Wheels, RGB/Luma Curves, Hue Curves (Hue vs Hue/Sat/Lum, Lum vs Sat), Power Windows, Shot Color Match, and `.cube` 3D LUTs
- **HDR PQ / HLG** live viewport (macOS EDR / Windows scRGB) and export, with automatic BT.2390 SDR tone-mapping
- **Live GPU Scopes:** Waveform, RGB Parade, Vectorscope, and Histogram

### Pro Audio & Third-Party Plugins

- **48 kHz lock-free Track Mixer:** Submix Buses, pre/post-fader Sends, Read/Touch automation, multichannel clip mapping, and ITU-R BS.1770-5 / EBU R128 LUFS loudness meters
- **8-stage DSP rack & local Voice Isolation:** EQ, compressor, gate, limiter, de-esser, loudness normalize, and dialogue cleanup
- **Crash-isolated runtime plugins (out-of-process):** CLAP, VST3, and AudioUnit audio plugins (with automatic latency compensation / PDC), OpenFX 1.5 video effects, and sandboxed WASM effects (`wasmtime`)

### Export, Interchange & Workspaces

- **Mastering & delivery codecs:** HEVC Main 10 (SDR + HDR PQ/HLG), H.264, AV1 (NVENC / SVT-AV1), Apple ProRes 422 / 422 HQ / **ProRes 4444 Alpha** (macOS), **WebM VP9 Alpha**, Avid **DNxHR** HQ / HQX / 444, **OpenEXR 16f/32f** & **PNG 8/16** RGBA image sequences, plus AAC, Opus, and PCM 16/24-bit audio
- **Persistent Render Queue:** survives restarts, supports pause/resume/retry and marker-based segment export
- **Editorial interchange:** pure-Rust import/export for **OTIO**, **FCPXML 1.10**, **CMX 3600 EDL**, **AAF** (audio stems), and **After Effects ExtendScript JSON**, plus **Collect Project Files** archiving
- **Desktop workspaces & languages:** dockable Editing, Color, Motion, and Audio layouts with second-monitor transmit, in **10 languages** (`EN`, `IT`, `ES`, `FR`, `DE`, `PT-BR`, `TR`, `JA`, `KO`, `ZH`)

## AI Agent Control (MCP + Skill)

Tell Claude Code what you want in plain English — *"detect the music beats, cut these clips on the beat, grade them warm, add a 3D title, and export 4K 10-bit"* — and it edits your `project.json` through **89 typed Rust `Session` commands** with automatic rotating backups and visual frame checks.

Its 7 local MCP tools are:

- `catalog`: lists all 89 native `Session` commands, 67 GPU & warp effects, 45 transitions, and 6 layer styles
- `search`: searches built-in editing, color, codec, and SDK guides
- `probe`: inspects any video, audio, or image file natively (zero external `ffprobe`)
- `beats`: detects music beats natively in Rust and writes sorted timeline markers
- `run`: executes atomic `Session` command batches with optimistic revision checks and rotating backups
- `frame`: renders any timeline frame to PNG on the GPU so the agent can visually verify its own edit
- `export`: hardware-encodes the timeline (HEVC Main 10, ProRes, H.264, AV1, WebM VP9 Alpha, DNxHR, OpenEXR)

The bundled [Agent Skill](skills/video-editor/SKILL.md) teaches Claude Code, Cursor, and Codex the full editing loop automatically.

## Command Line (`editor` CLI)

Every engine capability also runs headless from the terminal — 18 native subcommands with zero external `ffmpeg` or Python dependencies:

- **Inspect & analyze:** `editor probe`, `editor loudness`, `editor waveform`, `editor audio-pcm`, `editor frame`, `editor thumbnail`, `editor filmstrip`, `editor proxy`
- **Edit & render:** `editor catalog --json`, `editor apply`, `editor render`, `editor export`, `editor render-queue`, `editor template`
- **Transcription & interchange:** `editor transcribe`, `editor captions`, `editor subtitles`, `editor interchange export|import`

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
  <img alt="Bar chart of the peak memory each editor uses while it exports the timeline, for each measured machine. The summary table above has the same numbers." src="docs/media/chart-competitors-ram-light.svg" width="100%">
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
