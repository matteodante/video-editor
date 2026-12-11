<div align="center">
  <img src="docs/media/logo.svg" width="112" height="112" alt="Video Editor logo" />
  <h1>Video Editor</h1>
  <p><strong>The open-source, true 10-bit GPU video editor for Mac &amp; Windows.<br/>Fast, local, zero subscriptions — edit by hand or let Claude Code edit for you.</strong></p>

  <p>
    <a href="https://github.com/matteodante/video-editor/releases/latest"><img src="https://img.shields.io/github/v/release/matteodante/video-editor?style=flat-square&color=111111&labelColor=222222&label=Release" alt="Latest Release" /></a>
    <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-111111?style=flat-square&labelColor=222222" alt="macOS Apple Silicon" />
    <img src="https://img.shields.io/badge/Windows-x64-111111?style=flat-square&labelColor=222222" alt="Windows x64" />
    <img src="https://img.shields.io/badge/GPU-Metal%20%26%20DX12%2010--bit-111111?style=flat-square&labelColor=222222" alt="Metal & DX12 10-bit" />
    <img src="https://img.shields.io/badge/AI%20Agents-MCP%20%2B%20Skill-111111?style=flat-square&labelColor=222222" alt="MCP and Skill Ready" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-AGPL--3.0%20%2F%20Commercial-111111?style=flat-square&labelColor=222222" alt="AGPL-3.0 / Commercial License" /></a>
  </p>

  <p>
    <a href="#download">Download</a> &nbsp;·&nbsp;
    <a href="#zero-hassle-setup-with-claude-code">Claude Code Setup</a> &nbsp;·&nbsp;
    <a href="#see-it-in-action-before--after">Before &amp; After</a> &nbsp;·&nbsp;
    <a href="#why-video-editor-where-it-beats-others">Why Video Editor?</a> &nbsp;·&nbsp;
    <a href="#everything-built-in">All Features</a> &nbsp;·&nbsp;
    <a href="#ai-agent-control-mcp--cli">AI &amp; CLI</a> &nbsp;·&nbsp;
    <a href="#benchmarks">Benchmarks</a>
  </p>
</div>

<br/>

![Video Editor 2.1 desktop UI framed on a dark studio backdrop](docs/media/hero-cover.jpg)

Video Editor is the open-source alternative to paid desktop NLEs and subscription editors. Built from scratch in **Rust + Metal (macOS) / DirectX 12 (Windows)**, it combines full editorial cutting, 10-bit ACES 2.0 color grading, 3D titles &amp; GPU particles, optical-flow slow motion, 180° motion blur, pro audio mixing, local Whisper captions, and native **Claude Code (MCP)** control in one fast local app.

Use Video Editor for **YouTube videos, Reels/TikToks, client commercials, log footage grading, 3D motion graphics, multicam podcasts, and automated AI-driven video workflows** — with zero watermarks, zero cloud lock-in, and zero paid plugins.

## Three Ways to Work

| Mode | Best for | How it works |
| :--- | :--- | :--- |
| **Desktop App** | Manual pro editing, grading, 3D &amp; sound mixing | Open the native app, drop clips on the 60 fps GPU timeline, switch between Editing / Color / Motion / Audio workspaces, and export true 10-bit. |
| **AI Agent (Claude Code / MCP)** | Fast rough cuts, beat-synced edits, batch tasks | Paste the setup prompt below, then describe what you want in plain English — the agent cuts, grades, inspects real GPU frames, and exports for you. |
| **Headless CLI (`editor`)** | Automated pipelines, CI renders, server scripts | Run any of the 18 native subcommands (`probe`, `apply`, `render`, `export`, `transcribe`, `interchange`) without opening a window. |

## Get Started in 60 Seconds

1. **Download** the installer for your OS below (no account or login required).
2. **Import your clips** — drag footage onto the timeline (plays natively on Metal / DX12).
3. **Edit by hand or connect Claude Code** — click **AI Agents › Connect Claude &amp; Cursor** in the top menu, or paste the one-line setup prompt below.
4. **Export in true 10-bit** — HEVC Main 10, ProRes 422/4444, H.264, AV1, DNxHR, or OpenEXR.

---

## Download

| Platform | Installer | First-launch note |
| :--- | :--- | :--- |
| **macOS** (Apple silicon) | [**Download DMG**](https://github.com/matteodante/video-editor/releases/latest) | Unsigned build: drag to **Applications**, open once, then **System Settings › Privacy &amp; Security › Open Anyway**. |
| **Windows 10 / 11** (x64) | [**Download EXE**](https://github.com/matteodante/video-editor/releases/latest) | Unsigned build: if SmartScreen asks the first time, click **More info › Run anyway**. |

---

## Zero-Hassle Setup with Claude Code

Don't want to configure anything by hand? Paste this prompt into **Claude Code** (or **Cursor** / **Codex**) — it downloads Video Editor for your OS, reads the documentation, connects the MCP server + skill, and checks that everything works:

```text
Read https://github.com/matteodante/video-editor/blob/main/skills/video-editor/SKILL.md and install Video Editor from https://github.com/matteodante/video-editor/releases/latest for my OS. Connect the MCP server and skill (or guide me to click AI Agents -> Connect Claude & Cursor inside the app), then verify everything works by running a quick probe test.
```

> **Already installed the app?** Open the top menu and click **AI Agents › Connect Claude &amp; Cursor (MCP + Skill)** — one click, zero terminal commands.

---

## See It In Action (Before &amp; After)

Every comparison below is rendered **directly by Video Editor's native Rust/wgpu GPU engine** on the exact same source clip — zero external plugins, zero intermediate files.

### 1. Smooth Slow Motion (`0.15x` GPU Optical Flow)

Slow down any shot without choppy frame repeats. Normally locked behind $295+ Studio editions or paid Twixtor plugins — **built in and free**.

![Original 1x vs Standard 0.15x vs Optical Flow 0.15x slow motion](docs/media/compare-slowmo.webp)

### 2. Cinematic 180° Vector Motion Blur (No Paid RSMB Plugin)

Natural bidirectional GPU motion blur for fast camera moves and speed ramps — **zero paid plugins required**.

![Original vs 180-degree GPU Vector Motion Blur](docs/media/compare-rsmb.webp)

### 3. True 10-bit Color Grading, ACES 2.0 &amp; Bloom

Turn flat footage into finished cinema color using Color Wheels, Hue Curves, `.cube` LUTs, OpenColorIO ACES 2.0, and GPU glow in one pass.

![Original footage vs 10-bit GPU Color Grade and Bloom](docs/media/compare-color-grade.webp)

### 4. Real 3D Extruded Titles, Lights &amp; 50,000 GPU Particles

No round-trip to After Effects: extrude 3D text and shapes with bevels, import `.glb` models, light the scene with soft shadows, and simulate up to 50k GPU particles on the same timeline.

![Original clip vs 3D Extruded Text, Lights, and GPU Particles](docs/media/compare-3d-particles.webp)

### 5. Kinetic Text Animators &amp; Layer Styles

Animate titles letter by letter with stackable Text Animators, Text-on-Path, HarfBuzz international shaping, Drop Shadow, Outer Glow, and procedural vector shapes.

![Original clip vs Kinetic Text Animators and Layer Styles](docs/media/compare-motion-fx.webp)

### 6. Dedicated Desktop Workspaces (Color Scopes, 3D &amp; Audio Mixer)

Switch between **Editing**, **Color** (live GPU RGB Parade, Waveform, Vectorscope, Wheels &amp; Curves), **Motion / 3D**, and **Audio** (48 kHz Track Mixer, Submix Buses, Voice Isolation &amp; LUFS) without leaving the app:

![Video Editor 2.1 Color Workspace with RGB Parade, Real 3D Particles, and 48 kHz Audio Mixer](docs/media/banner-color-3d.jpg)

---

## Why Video Editor? (Where It Beats Others)

Most free video editors either lock 10-bit / slow-mo / motion blur behind $295+ paywalls, watermark your exports, force cloud accounts, or crawl inside a browser tab. **Video Editor is built from scratch in Rust + Metal/DX12** to give you pro finishing tools locally, for free, and controllable by AI agents.

| What you actually need | **Video Editor** | DaVinci Resolve Free | CapCut Free | Premiere + AE | Browser / Other OSS |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **True 4K 10-bit HEVC / ProRes** | **Free** (verified 10-bit) | Limited on Win/Linux Free | Paywalled (Pro) | $35–$60/mo | Browser-bound or 8-bit |
| **Optical-Flow Slow-Mo** | **Free** (GPU) | Paid ($295 Studio) | Paywalled (Pro) | Slow / paid plugins | Usually missing |
| **180° Vector Motion Blur** | **Free** (GPU) | Paid ($295 Studio) | Paywalled (Pro) | Paid plugin ($100+ RSMB) | Usually missing |
| **3D Titles, Lights &amp; 50k Particles** | **Built in** (1 timeline) | Separate Fusion page | Basic templates | Separate app (AE) | Rarely combined |
| **Local Whisper Text-Based Cuts** | **Free &amp; local** | Paid ($295 Studio) | Cloud / Pro limits | Cloud / subscription | Rarely built in |
| **AI Agent Control (MCP + Frame Check)** | **Native** (7 tools, 89 ops) | Studio scripting only | None | None | Limited or none |
| **Peak RAM (4K timeline export)** | **708 MB** (Mac M4) | Heavy | Medium | Heavy | **5x–9x higher** (3.5–6.6 GB) |
| **Accounts, Cloud, Watermarks** | **Zero** | None | Account + watermarks | Mandatory account | Varies |

### Why it's faster and lighter

1. **One native Rust + GPU pipeline (no round-trips):** Editing, color grading, 3D compositing, optical flow, motion blur, and audio mixing all run in one Metal (macOS) or DirectX 12 (Windows) engine — zero temporary files on disk.
2. **True hardware 10-bit end-to-end:** Frames stay in GPU precision (`float16` / `float32`) straight into Apple VideoToolbox or NVIDIA NVENC 10-bit encoders.
3. **5x to 9x lower memory:** On Apple M4, exporting a multi-clip 4K timeline uses **708 MB** resident RAM vs **3.6 GB – 6.6 GB** in peer open-source editors ([see Benchmarks](#benchmarks)).
4. **Zero browser or cloud bottleneck:** Native desktop executable + persistent SSD render cache — works offline on airplanes with 4K footage.
5. **Real AI agent feedback loop:** Instead of writing fragile scripts blind, Claude Code runs typed Rust commands (`run`), renders real GPU frames (`frame`) to *see* its own edit, and exports natively (`export`).

> **When another tool is a better fit (honest take):** Use **DaVinci Resolve Studio** if you need node-based Hollywood DI grading or collaborative studio servers; use **Premiere/After Effects** if your client requires native `.prproj`/`.aep` Creative Cloud files; use a browser editor if you just need a 10-second trim without installing anything.

---

## Everything Built In

| Area | What's included out of the box |
| :--- | :--- |
| **Full NLE Editorial** | 60 fps multi-track GPU timeline · Source Monitor &amp; 3/4-point Insert/Overwrite (`fitToFill`) · 2-up Ripple, Roll, Slip &amp; Slide trim · J/K/L shuttle with reverse audio scrub · **Multicam** (FFT audio/timecode sync, live 2×2 / 3×3 grid, undoable flatten) · Nested Precomps (Time Remapping, Track Mattes) · **Local Whisper transcription &amp; text-based editing** (`.srt` / `.vtt` / `.ass`) |
| **67 GPU Effects, 45 Transitions &amp; 6 Layer Styles** | Optical-Flow Slow-Mo · 180° Vector Motion Blur · Chroma &amp; Luma Keyers (matte preview + spill suppression) · Animated Bezier Masks (boolean modes, feather, expansion) · Drop Shadow, Inner Shadow, Outer/Inner Glow, Bevel, Stroke · Glow, Vignette, Film Grain, RGB Split, Fluted/Ripple Glass, CRT, VHS, Pixel Sort, Glitch, Displacement Map |
| **2.5D/3D, Tracking, Warp &amp; Motion** | 1/2-node 3D Cameras with Depth of Field · Directional, Point, Spot &amp; Ambient Lights with 2×2 PCF soft shadows · Extruded 3D Text &amp; Shapes · `.glb`/`.gltf` PBR models with IBL · **50,000-particle deterministic GPU system** · 2D Point, 4-Corner Planar, Mask &amp; pure-Rust **3D Camera Tracker (SfM)** · ARAP Puppet Pin, Mesh/Bezier Warp &amp; Liquify · Text Animators, Text-on-Path, HarfBuzz (BiDi/Arabic/CJK/emoji), Procedural Shapes, Lottie, Value/Speed Graph, **AE-compatible Expressions**, Motion Graphics Templates |
| **Color, ACES 2.0 &amp; HDR** | Statically linked **OpenColorIO 2.5 (ACES 2.0)** · Optional `float32` scene-linear compositing · Color Wheels, RGB/Luma Curves, **Hue Curves** (Hue vs Hue/Sat/Lum, Lum vs Sat), Power Windows, **Shot Color Match**, `.cube` 3D LUTs · **HDR PQ/HLG** live preview (macOS EDR / Windows scRGB) &amp; export with BT.2390 SDR tone-mapping · Live GPU Waveform, RGB Parade, Vectorscope &amp; Histogram |
| **Pro Audio &amp; Third-Party Plugins** | Lock-free **48 kHz Track Mixer** with Submix Buses, pre/post-fader Sends, Read/Touch automation, multichannel mapping · **8-stage DSP strip** (EQ, compressor, gate, limiter, de-esser, loudness normalize) · Local **Voice Isolation** · **ITU-R BS.1770-5 / EBU R128 LUFS** meters · Crash-isolated out-of-process **CLAP, VST3 &amp; AudioUnit** audio plugins (with automatic PDC), **OpenFX 1.5** video effects, and sandboxed **WASM** (`wasmtime`) effects |
| **Export, Interchange &amp; Desktop** | **HEVC Main 10** (SDR + HDR PQ/HLG), **H.264**, **AV1** (NVENC / SVT-AV1), **ProRes 422 / HQ / 4444 Alpha** (macOS), **WebM VP9 Alpha**, **Avid DNxHR** HQ/HQX/444, **OpenEXR 16f/32f** &amp; **PNG 8/16** sequences · AAC, Opus, PCM 16/24-bit · Persistent **Render Queue** · Pure-Rust **OTIO, FCPXML 1.10, CMX 3600 EDL, AAF** &amp; After Effects JSON bridge · **Collect Project Files** · Dockable Workspaces + 2nd-monitor transmit · Persistent SSD cache · **10 languages** (`EN, IT, ES, FR, DE, PT-BR, TR, JA, KO, ZH`) |

<details>
<summary><strong>Expand full list of 67 built-in GPU &amp; warp effects</strong></summary>

- **Color &amp; Tone:** Color Wheels, Curves (RGB/Luma), Hue Curves, Secondary Qualifier, Power Window, Shot Color Match, 3D LUT (`.cube`), Gradient Map, Brightness, Contrast, Exposure, Levels, Saturation, Vibrance, Temperature, Hue Shift, Grayscale, Sepia, Invert, Posterize, Threshold, Sky Enhance
- **Blur, Glow &amp; Optics:** Optical-Flow Slow Motion, 180° Vector Motion Blur, Directional Motion Blur, Gaussian Blur, Box Blur, Radial Blur, Zoom Blur, Compound Blur, Glow / Bloom, Vignette, Sharpen
- **Keying &amp; Compositing:** Chroma Key (with matte &amp; spill), Luma Key, Set Matte, Displacement Map, Calculations
- **Warp &amp; Distort:** Puppet Pin (ARAP), Mesh Warp, Bezier Warp, Liquify, Twirl, Wave, Bulge, Kaleidoscope, Mirror, Droste, Trigger Wave, Fluted Glass, Ripple Glass, Glass Mosaic
- **Stylize &amp; Film:** Film Grain, RGB Split (Chromatic Aberration), CRT, VHS, Scanlines, Halftone, Dither, ASCII, Ink, Edge Detect, Pixelate, Blocks, Color Glitch, Block Glitch, Pixel Sort, Pixel Sort HQ

</details>

---

## AI Agent Control (MCP + CLI)

Tell Claude Code what you want in plain English — *"detect the music beats, cut these clips on the beat, slow down the drop with optical flow, grade them warm, add an extruded 3D title, and export 4K 10-bit"* — and it edits safely through **89 typed Rust `Session` commands** with automatic rotating backups.

![Preview zoom-out revealing Video Editor 2.1 live timeline edited by Claude Code over MCP](docs/media/meta-zoomout-mcp.webp)

<p align="center"><sub><strong>Edited by the agent, inside Video Editor</strong> — our launch video was assembled beat-synced via MCP (<code>beats</code> → <code>run</code> → <code>frame</code> → <code>export</code>), zooming out straight from the live Preview to reveal the editor and Claude Code session.</sub></p>

![Claude Code MCP terminal controlling Video Editor 2.1 live timeline](docs/media/banner-ai-mcp.jpg)

```mermaid
flowchart LR
  A["Your prompt in Claude Code"] --> B["probe & beats\n(inspect clips + detect BPM)"]
  B --> C["run (89 Rust commands)\n(cut, grade, 3D, audio, backups)"]
  C --> D["frame\n(GPU PNG visual check)"]
  D --> E["export\n(10-bit HEVC / ProRes / AV1)"]
```

### 7 Local MCP Tools

| Tool | What it does | Replaces |
| :--- | :--- | :--- |
| `catalog` | Lists all 89 native `Session` commands, 67 GPU &amp; warp effects, 45 transitions, and 6 layer styles | Guessing APIs |
| `search` | Searches built-in editing, color grading, vertical preset, codec, and SDK guides | Manual docs lookup |
| `probe` | Inspects video, audio, or image metadata natively in Rust | `ffprobe` / `mediainfo` |
| `beats` | Detects music beats natively in Rust and writes sorted timeline markers | Python / `librosa` |
| `run` | Executes atomic `Session` command batches with revision guards and rotating backups | Fragile JSON edits |
| `frame` | Renders any 0-based timeline frame on the GPU and returns a PNG to the agent | Editing blind |
| `export` | Hardware-encodes the timeline or a `[from, to)` range to 10-bit HEVC, ProRes, H.264, AV1, EXR | External `ffmpeg` |

The bundled [Agent Skill](skills/video-editor/SKILL.md) teaches Claude Code, Cursor, and Codex this loop automatically.

### Native CLI (`editor` — 18 Headless Commands)

Every engine capability also runs straight from the terminal with zero external `ffmpeg` or Python dependencies:

| Category | Commands |
| :--- | :--- |
| **Inspect &amp; Analyze** | `editor probe` · `editor loudness` · `editor waveform` · `editor audio-pcm` · `editor frame` · `editor thumbnail` · `editor filmstrip` · `editor proxy` |
| **Edit &amp; Render** | `editor catalog --json` · `editor apply` · `editor render` · `editor export` · `editor render-queue` · `editor template` |
| **Speech &amp; Interchange** | `editor transcribe` · `editor captions` · `editor subtitles` · `editor interchange export\|import` |

---

## Benchmarks

Every number below is the median of repeated runs on real hardware, and **every exported file is verified with `ffprobe` for its claimed bit depth**. Full methodology, scripts, and raw data live in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

<!-- bench:headline -->

| Exporting a 9-second 4K timeline | Apple M4 | RTX 5070 Ti |
|---|---|---|
| 10-bit HEVC, time | **10.2 s**, 1.7x faster than FilmCraft (H.264 High 10) | **6.0 s**, 2.8x faster than FilmCraft (H.264 High 10) |
| ProRes 422 HQ, time | **9.9 s**, 1.3x faster than FilmCraft, 4.0x faster than EffectCraft | not measured: video-editor exports ProRes only on macOS |
| 8-bit H.264, time | **10.0 s**, 1.1x slower than FilmCraft, 3.5x faster than EffectCraft | **5.9 s**, 1.4x faster than FilmCraft, 7.4x faster than EffectCraft |
| 8-bit H.264, peak memory | **708 MB resident**, 5.0x less than FilmCraft, 8.9x less than EffectCraft | **5,015 MB committed**, 1.5x less than FilmCraft, 1.5x less than EffectCraft |

**Peak memory is not counted the same way on these machines.** Apple M4 counts the resident memory of the largest process and RTX 5070 Ti counts the memory committed by the whole process tree. Compare the memory of two editors on one machine, never the memory of one editor on two machines.

<!-- /bench:headline -->

### Export speed (4K 59.94 fps multi-clip timeline — shorter bar is faster)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/chart-competitors-speed-dark.svg">
  <img alt="Bar chart of the seconds each editor takes to export the 4K timeline, for each of the three exports and each measured machine. The summary table below has the same numbers." src="docs/media/chart-competitors-speed-light.svg" width="100%">
</picture>

### Peak memory (shorter bar uses less RAM)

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
<summary><strong>More benchmarks (vs ffmpeg alone &amp; GPU FX export speed)</strong></summary>

<br/>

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

Run the benchmark on your own machine (generates its own 4K test clips): `node scripts/bench-competitors.mjs --runs=5`. See [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

</details>

---

## Documentation &amp; Developers

| Guide | What's inside |
| :--- | :--- |
| [**User Guide**](docs/USER_GUIDE.md) | Workspaces, NLE editing, color, 3D, audio, plugins, interchange, keyboard shortcuts |
| [**Benchmarks**](docs/BENCHMARKS.md) | Full methodology, codecs, hardware reports, and how to run on your machine |
| [**Architecture**](docs/ARCHITECTURE.md) | Rust/wgpu engine, crate layout, DAG render graph, process isolation |
| [**Extending Guide**](docs/EXTENDING.md) | Building OpenFX/WASM/CLAP plugins, desktop extensions, and MCP integrations |

<details>
<summary><strong>Build from source (for contributors &amp; developers)</strong></summary>

```sh
# 1. Build vendored native libraries into vendor/
sh scripts/build-ffmpeg-shared.sh        # macOS arm64 (or build-ffmpeg-shared-win.sh in WSL)
sh scripts/build-ocio-static.sh          # macOS arm64 (or build-ocio-static-win.sh in MSVC x64 shell)
sh scripts/fetch-onnxruntime.sh          # pinned ONNX Runtime for local Whisper transcription
sh scripts/fetch-dxc.sh                  # Windows x64 only (dxcompiler.dll)
export EDITOR_FFMPEG_DIR="$PWD/vendor/ffmpeg/macos-arm64" EDITOR_OCIO_DIR="$PWD/vendor/ocio/macos-arm64"

# 2. Install desktop dependencies & run full workspace verification
npm --prefix desktop ci
cargo xtask verify

# 3. Package standalone desktop app
npm --prefix desktop/apps/standalone run package:dmg   # or package:mac / package:win
npm --prefix desktop/apps/standalone run package:win-installer
```

See [ORIGINS.md](ORIGINS.md) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for clean-room origins and dependency attribution.

</details>

---

## Contributing

Contributions, bug reports, feature ideas, and plugins are always welcome:

- **Report bugs or request features:** [Open an issue](https://github.com/matteodante/video-editor/issues) with repro steps or a sample clip.
- **Build plugins or extensions:** See [docs/EXTENDING.md](docs/EXTENDING.md) for OpenFX 1.5, sandboxed WASM effects, CLAP/VST3/AU audio plugins, and desktop extension hooks.
- **Improve translations:** The UI ships in 10 languages (`EN, IT, ES, FR, DE, PT-BR, TR, JA, KO, ZH`).
- **Contribute code:** Start with [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and run `cargo xtask verify` before opening a PR.

## Sponsors &amp; Built With This Engine

Video Editor is sponsored by [**DroneClean**](https://droneclean.app). [**DroneClean Studio**](https://droneclean.app) extends `video-editor` with native Gyroflow stabilization, DJI color profiles, and optional AI shadow removal for drone &amp; FPV pilots.

## License

Dual-licensed under [**AGPL-3.0-or-later**](LICENSE) and an optional [**Commercial License**](LICENSE-COMMERCIAL.md). Keep [**NOTICE**](NOTICE) and [**THIRD_PARTY_NOTICES.md**](THIRD_PARTY_NOTICES.md) intact when redistributing or building upon this project.

<div align="center">
  <br/>
  <sub>If Video Editor saved you a subscription or sped up your workflow, consider leaving a ⭐ on GitHub.</sub>
</div>
