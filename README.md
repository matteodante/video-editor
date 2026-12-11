<div align="center">
  <img src="docs/media/logo.svg" width="112" height="112" alt="Video Editor logo" />
  <h1>Video Editor</h1>
  <p><strong>A fast, free desktop video editor for Mac &amp; Windows.<br/>Edit by hand like a pro, or describe what you want and let Claude Code edit for you.</strong></p>

  <p>
    <a href="https://github.com/matteodante/video-editor/releases/latest"><img src="https://img.shields.io/github/v/release/matteodante/video-editor?style=flat-square&color=111111&labelColor=222222&label=Release" alt="Latest Release" /></a>
    <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-111111?style=flat-square&labelColor=222222" alt="macOS Apple Silicon" />
    <img src="https://img.shields.io/badge/Windows-x64-111111?style=flat-square&labelColor=222222" alt="Windows x64" />
    <img src="https://img.shields.io/badge/AI%20Agents-Claude%20Code%20%2B%20MCP-111111?style=flat-square&labelColor=222222" alt="Claude Code Ready" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-AGPL--3.0%20%2F%20Commercial-111111?style=flat-square&labelColor=222222" alt="AGPL-3.0 / Commercial License" /></a>
  </p>

  <p>
    <a href="#download">Download</a> &nbsp;·&nbsp;
    <a href="#let-claude-code-install-it-for-you">Claude Code Setup</a> &nbsp;·&nbsp;
    <a href="#what-you-can-make">What You Can Make</a> &nbsp;·&nbsp;
    <a href="#how-it-compares">How It Compares</a> &nbsp;·&nbsp;
    <a href="#benchmarks">Benchmarks</a>
  </p>
</div>

<br/>

![Video Editor 2.1 desktop UI framed on a dark studio backdrop](docs/media/hero-cover.jpg)

Most video editors make you pick a frustrating tradeoff: pay $300+ for basic finishing tools, get stuck with watermarks and cloud accounts, or bounce between two or three separate apps just to color a shot, animate a title, and export clean 4K.

**Video Editor** puts the whole studio inside one fast, free desktop app that runs right on your computer. Open it, drop your clips on the timeline, and finish your video without paying a monthly subscription or uploading a single gigabyte to the cloud.

## Sponsored by

<table>
  <tr>
    <td align="center" width="84">
      <a href="https://droneclean.app">
        <img src="docs/media/sponsor-mark.svg" width="52" height="52" alt="DroneClean Studio logo" />
      </a>
    </td>
    <td>
      <a href="https://droneclean.app"><strong>DroneClean Studio</strong></a> — <strong>The video editor made for people who fly drones.</strong><br/>
      Built directly on top of this open-source <code>video-editor</code> engine, adding built-in Gyroflow stabilization, DJI color profiles, and one-click AI drone shadow removal. Free for Mac &amp; Windows → <a href="https://droneclean.app"><strong>droneclean.app</strong></a>
    </td>
  </tr>
</table>

---

## Download

| Platform | Installer | First-launch note |
| :--- | :--- | :--- |
| **macOS** (Apple silicon) | [**Download DMG**](https://github.com/matteodante/video-editor/releases/latest) | Unsigned build: drag to **Applications**, open once, then **System Settings › Privacy &amp; Security › Open Anyway**. |
| **Windows 10 / 11** (x64) | [**Download EXE**](https://github.com/matteodante/video-editor/releases/latest) | Unsigned build: if SmartScreen asks the first time, click **More info › Run anyway**. |

### Let Claude Code install it for you

Prefer not to set up anything by hand? Paste this into **Claude Code** (or **Cursor** / **Codex**) — it downloads the right version for your computer, connects the editor automatically, and checks that everything works:

```text
Read https://github.com/matteodante/video-editor/blob/main/skills/video-editor/SKILL.md and install Video Editor from https://github.com/matteodante/video-editor/releases/latest for my OS. Connect the MCP server and skill (or guide me to click AI Agents -> Connect Claude & Cursor inside the app), then verify everything works by running a quick probe test.
```

> **Already installed the app?** Open the top menu and click **AI Agents › Connect Claude &amp; Cursor** — one click, zero terminal commands.

---

## What You Can Make

Every screenshot and before/after below comes straight out of Video Editor's own engine — the exact same app you download above.

### Cut smoothly, without waiting on proxies or lag

Drop 4K footage straight onto the timeline and scrub through it at a steady 60 fps. Trim clips cleanly with precision tools, sync multi-camera shoots in one click, or transcribe interviews right on your machine and edit the video simply by deleting words — like editing a text document.

![Video Editor 2.1 Color Workspace with RGB Parade, Real 3D Particles, and 48 kHz Audio Mixer](docs/media/banner-color-3d.jpg)

### Color that looks like cinema, not a cheap filter

Flat footage straight off a camera comes alive in seconds. Shape skin tones, shadows, and highlights with Color Wheels, Curves, and `.cube` LUTs while watching live color scopes update in real time — and export in true 10-bit so skies and gradients stay clean instead of turning blocky.

![Original footage vs 10-bit GPU Color Grade and Bloom](docs/media/compare-color-grade.webp)

### Real 3D titles, lights &amp; particles right on your timeline

You don't need to export your clip to a separate effects app just to add depth. Extrude bold 3D titles, drop in 3D models, aim spotlights that cast soft shadows, and scatter thousands of animated particles directly over your footage in the same timeline.

![Original clip vs 3D Extruded Text, Lights, and GPU Particles](docs/media/compare-3d-particles.webp)

### Animated titles &amp; motion graphics that feel alive

Bring headlines in letter by letter, wrap text along custom paths, and layer clean drop shadows, outer glows, and animated vector shapes — all controllable with smooth keyframe easing curves.

![Original clip vs Kinetic Text Animators and Layer Styles](docs/media/compare-motion-fx.webp)

### Clean, balanced audio without opening another app

Switch to the Audio workspace whenever your sound needs polish. Balance dialogue and music on a full track mixer, strip away background hum with built-in Voice Isolation, hit broadcast loudness automatically, and load your favorite third-party audio plugins.

![Audio workspace with Track Mixer, Voice Isolation, and loudness meters](docs/media/workspace-audio.jpg)

### Or just tell Claude Code what you want

In a rush or facing a pile of raw clips? Describe the edit in plain English — *"find the beats in this song, cut my clips to the rhythm, warm up the color, add a 3D title, and export 4K."* Claude Code edits your project safely with automatic backups and actually looks at real rendered frames to double-check its own framing before exporting.

![Preview zoom-out revealing Video Editor 2.1 live timeline edited by Claude Code over MCP](docs/media/meta-zoomout-mcp.webp)

<p align="center"><sub><strong>Edited by the agent, inside Video Editor</strong> — our launch preview was cut to the beat by Claude Code, then zoomed straight out of the live Preview to show the timeline underneath.</sub></p>

### Silky slow motion &amp; natural motion blur — included free

Two finishing effects that other editors hide behind $295 upgrades or expensive plugins come built in for free: slow any shot down smoothly to `0.15x` without choppy stuttering, and add natural 180° motion blur to fast camera moves and speed ramps.

![Original 1x vs Standard 0.15x vs Optical Flow 0.15x slow motion](docs/media/compare-slowmo.webp)

![Original vs 180-degree GPU Vector Motion Blur](docs/media/compare-rsmb.webp)

---

## How It Compares

Most free editors either hold back 10-bit color and smooth slow motion for a $295 upgrade, stamp watermarks on exports, or bog down inside a browser tab. Video Editor gives you those tools locally, for free, while using **5x to 9x less memory** than peer open-source editors.

| What matters when you edit | **Video Editor** | DaVinci Resolve Free | CapCut Free | Premiere + AE | Browser / Other OSS |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **True 4K 10-bit export** | **Free** | Limited on Win/Linux | Paid Pro | $35–$60/mo | Browser-bound or 8-bit |
| **Smooth slow motion (Optical Flow)** | **Free** | Paid ($295 Studio) | Paid Pro | Paid plugins | Usually missing |
| **Cinematic 180° motion blur** | **Free** | Paid ($295 Studio) | Paid Pro | Paid plugin ($100+) | Usually missing |
| **3D titles, lights &amp; particles** | **Same timeline** | Separate Fusion page | Basic templates | Separate app (AE) | Rarely combined |
| **Local transcription &amp; text cuts** | **Free &amp; offline** | Paid ($295 Studio) | Cloud limits | Cloud subscription | Rarely built in |
| **AI agent editing (Claude Code)** | **Built in** | Studio scripting only | None | None | Limited or none |
| **Memory used (4K export, Mac M4)** | **708 MB** | Heavy | Medium | Heavy | **3.5 – 6.6 GB** |
| **Account, cloud, watermarks** | **None** | None | Account + watermarks | Mandatory account | Varies |

> **An honest take on when to use something else:** Pick **DaVinci Resolve Studio** if you're grading a feature film in a shared studio; pick **Premiere / After Effects** if a client requires native `.prproj` or `.aep` files; pick a browser tool if you just need a quick 10-second trim without installing anything.

---

## Benchmarks

Every number below is the median of repeated runs on real hardware, and every exported file is checked with `ffprobe` to verify it actually wrote 10-bit color.

<!-- bench:headline -->

| Exporting a 9-second 4K timeline | Apple M4 | RTX 5070 Ti |
|---|---|---|
| 10-bit HEVC, time | **10.2 s**, 1.7x faster than FilmCraft (H.264 High 10) | **6.0 s**, 2.8x faster than FilmCraft (H.264 High 10) |
| ProRes 422 HQ, time | **9.9 s**, 1.3x faster than FilmCraft, 4.0x faster than EffectCraft | not measured: video-editor exports ProRes only on macOS |
| 8-bit H.264, time | **10.0 s**, 1.1x slower than FilmCraft, 3.5x faster than EffectCraft | **5.9 s**, 1.4x faster than FilmCraft, 7.4x faster than EffectCraft |
| 8-bit H.264, peak memory | **708 MB resident**, 5.0x less than FilmCraft, 8.9x less than EffectCraft | **5,015 MB committed**, 1.5x less than FilmCraft, 1.5x less than EffectCraft |

**Peak memory is not counted the same way on these machines.** Apple M4 counts the resident memory of the largest process and RTX 5070 Ti counts the memory committed by the whole process tree. Compare the memory of two editors on one machine, never the memory of one editor on two machines.

<!-- /bench:headline -->

<details>
<summary><strong>Full per-machine benchmark tables (Apple M4 &amp; RTX 5070 Ti)</strong></summary>

<br/>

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

**Export throughput vs `ffmpeg` alone &amp; GPU FX:**

<!-- bench:ceiling -->

- **4K 10-bit graded export, Apple M4:** 57.4 fps (10.5 s for a 10 s clip). Level with ffmpeg alone on the hardware encoder and 9.4x as fast as ffmpeg alone on the CPU encoder.
- **Optical-flow speed ramp with 180° motion blur, Apple M4:** 26.2 fps (11.5 s for a 5 s clip). One pass, no intermediate file.
- **4K 10-bit graded export, RTX 5070 Ti:** 108.5 fps (5.5 s for a 10 s clip). At 84% of the speed of ffmpeg alone on the hardware encoder and 9.9x as fast as ffmpeg alone on the CPU encoder.
- **Optical-flow speed ramp with 180° motion blur, RTX 5070 Ti:** 144.7 fps (2.1 s for a 5 s clip). One pass, no intermediate file.

<!-- /bench:ceiling -->

Reproduce on your own machine (generates its own 4K test clips): `node scripts/bench-competitors.mjs --runs=5`. Full methodology lives in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

</details>

---

## Full Technical Specs, Plugins &amp; CLI

Want the complete breakdown under the hood? Expand any section below.

<details>
<summary><strong>Full feature &amp; format specs (Editing, Color, 3D, Audio, Plugins, Export)</strong></summary>

- **Editorial:** Multi-track 60 fps Metal / DirectX 12 timeline, Source Monitor, 3/4-point Insert &amp; Overwrite, Ripple/Roll/Slip/Slide trim, J/K/L shuttle with audio scrub, Multicam sync &amp; live switching grid, Nested Precomps &amp; Track Mattes, local Whisper transcription &amp; text-based editing (`.srt`, `.vtt`, `.ass`).
- **Color &amp; HDR:** OpenColorIO 2.5 (ACES 2.0), optional float32 linear pipeline, Color Wheels, RGB/Luma &amp; Hue Curves, Power Windows, Shot Color Match, `.cube` 3D LUTs, HDR PQ/HLG live preview &amp; export, live GPU Waveform / RGB Parade / Vectorscope / Histogram.
- **3D, Tracking &amp; Motion:** 3D Cameras with Depth of Field, Directional/Point/Spot/Ambient Lights with soft shadows, Extruded 3D Text &amp; Shapes, `.glb`/`.gltf` PBR models, 50,000-particle GPU system, 2D Point / Planar / Mask &amp; 3D Camera Tracker, Puppet Pin / Mesh Warp / Liquify, Text Animators, Text-on-Path, Lottie, AE-compatible Expressions, Motion Graphics Templates.
- **67 Built-in GPU Effects &amp; 45 Transitions:** Optical-Flow Slow-Mo, 180° Vector Motion Blur, Chroma/Luma Keyers, Animated Bezier Masks, 6 Layer Styles (Drop/Inner Shadow, Outer/Inner Glow, Bevel, Stroke), Glow, Film Grain, RGB Split, Fluted/Ripple Glass, CRT, VHS, Pixel Sort, Glitch, Displacement Map, and more.
- **Audio &amp; Plugins:** Lock-free 48 kHz Track Mixer with Submix Buses, Sends, automation, 8-stage DSP strip, local Voice Isolation, EBU R128 / ITU-R BS.1770 LUFS meters, out-of-process **CLAP, VST3 &amp; AudioUnit** audio plugins, **OpenFX 1.5** video plugins, and sandboxed **WASM** effects.
- **Export &amp; Interchange:** HEVC Main 10 (SDR + HDR PQ/HLG), H.264, AV1 (NVENC / SVT-AV1), ProRes 422 / HQ / 4444 Alpha (macOS), WebM VP9 Alpha, Avid DNxHR, OpenEXR &amp; PNG 8/16 sequences · AAC, Opus, PCM 16/24-bit · Persistent Render Queue · OTIO, FCPXML 1.10, CMX 3600 EDL, AAF &amp; AE JSON · Available in 10 languages.

</details>

<details>
<summary><strong>MCP tools &amp; headless CLI (`editor`)</strong></summary>

- **7 Local MCP Tools** (paired with the [Agent Skill](skills/video-editor/SKILL.md)): `catalog`, `search`, `probe`, `beats`, `run` (89 typed Rust `Session` commands with rotating backups), `frame` (live GPU PNG inspection), and `export`.
- **18 Native CLI Subcommands:** `probe`, `loudness`, `waveform`, `audio-pcm`, `frame`, `thumbnail`, `filmstrip`, `proxy`, `catalog`, `apply`, `render`, `export`, `render-queue`, `template`, `transcribe`, `captions`, `subtitles`, `interchange`.

</details>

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

See [**User Guide**](docs/USER_GUIDE.md), [**Architecture**](docs/ARCHITECTURE.md), [**Extending Guide**](docs/EXTENDING.md), [ORIGINS.md](ORIGINS.md), and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

</details>

---

## Contributing &amp; License

Bug reports, feature ideas, translations (10 languages included), plugins, and pull requests are always welcome — start with an [issue](https://github.com/matteodante/video-editor/issues) or [docs/EXTENDING.md](docs/EXTENDING.md).

Dual-licensed under [**AGPL-3.0-or-later**](LICENSE) and an optional [**Commercial License**](LICENSE-COMMERCIAL.md). Keep [**NOTICE**](NOTICE) and [**THIRD_PARTY_NOTICES.md**](THIRD_PARTY_NOTICES.md) intact when redistributing or building upon this project.

<div align="center">
  <br/>
  <sub>If Video Editor saved you a subscription or sped up your workflow, consider leaving a ⭐ on GitHub.</sub>
</div>
