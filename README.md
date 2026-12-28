[![Video Editor](docs/media/masthead.svg)](https://matteodante.github.io/video-editor/)

<div align="center">
  <p><strong>Free, open-source desktop video editor for Mac &amp; Windows.<br/>Edit by hand or with Claude Code.</strong></p>

  <p>
    <a href="https://github.com/matteodante/video-editor/releases/latest"><img src="https://img.shields.io/github/v/release/matteodante/video-editor?style=flat-square&color=191916&labelColor=2b2b26&label=Release" alt="Latest Release" /></a>
    <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-191916?style=flat-square&labelColor=2b2b26" alt="macOS Apple Silicon" />
    <img src="https://img.shields.io/badge/Windows-x64-191916?style=flat-square&labelColor=2b2b26" alt="Windows x64" />
    <img src="https://img.shields.io/badge/AI%20Agents-Claude%20Code%20%2B%20MCP-191916?style=flat-square&labelColor=2b2b26" alt="Claude Code Ready" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-AGPL--3.0%20%2F%20Commercial-191916?style=flat-square&labelColor=2b2b26" alt="AGPL-3.0 / Commercial License" /></a>
  </p>

  <p>
    <a href="https://matteodante.github.io/video-editor/">Interactive site</a> &nbsp;·&nbsp;
    <a href="#download">Download</a> &nbsp;·&nbsp;
    <a href="#claude-code">Claude Code</a> &nbsp;·&nbsp;
    <a href="#what-you-can-make">Showcase</a> &nbsp;·&nbsp;
    <a href="#how-it-compares">Compare</a> &nbsp;·&nbsp;
    <a href="#benchmarks">Benchmarks</a> &nbsp;·&nbsp;
    <a href="#features">Features</a> &nbsp;·&nbsp;
    <a href="docs/USER_GUIDE.md">User guide</a>
  </p>
</div>

<br/>

![Video Editor desktop UI with viewer, media bin and multitrack timeline](docs/media/hero-cover.jpg)

Cut across tracks at 60 fps, grade in true 10-bit, composite 3D titles and particles on the GPU, and mix audio in one fast local app. Free, open source, and offline.

## Sponsored by

<table>
  <tr>
    <td align="center" width="84">
      <a href="https://droneclean.app">
        <img src="docs/media/sponsor-mark.svg" width="52" height="52" alt="DroneClean Studio logo" />
      </a>
    </td>
    <td>
      <a href="https://droneclean.app"><strong>DroneClean Studio</strong></a> — A proprietary offline video editor for drone pilots.<br/>
      Includes built-in lens stabilization, DJI color profiles, and local AI shadow removal. Free public beta (€0) until 28 March 2027 (Google sign-in required on the website to download beta installers); €59 one-time lifetime license for two personal devices and all future versions after beta, VAT included &rarr; <a href="https://droneclean.app"><strong>droneclean.app</strong></a>
    </td>
  </tr>
</table>

---

<a id="download"></a>

## Download

Open **Look, no hands** in Projects to edit the [homepage film](https://matteodante.github.io/video-editor/). Generated skating and dance clips, music and sound effects are included for offline editing. Delete the project when finished. It stays deleted on restart.

| Platform | Installer | First-launch note |
| :--- | :--- | :--- |
| **macOS** (Apple silicon) | [**Download DMG**](https://github.com/matteodante/video-editor/releases/latest/download/Video-Editor-arm64.dmg) | Unsigned build: drag to **Applications**, open once, then **System Settings › Privacy &amp; Security › Open Anyway**. |
| **Windows 10 / 11** (x64) | [**Download EXE**](https://github.com/matteodante/video-editor/releases/latest/download/Video-Editor-x64.exe) | Unsigned build: if SmartScreen appears, choose **More info › Run anyway**. |

Both builds are unsigned. Only continue if you trust the source.

<a id="claude-code"></a>

### Let Claude Code install it for you

Paste this into **Claude Code** (or **Cursor** / **Codex**) to install and connect everything automatically:

```text
Read https://github.com/matteodante/video-editor/blob/main/skills/video-editor/SKILL.md and install Video Editor from https://github.com/matteodante/video-editor/releases/latest for my OS. Connect the MCP server and skill (or guide me to click AI Agents -> Connect Claude & Cursor inside the app), then verify everything works by running a quick probe test.
```

> **Already installed the app?** Open the top menu and click **AI Agents › Connect Claude &amp; Cursor** for one-click local MCP setup.

---

<a id="what-you-can-make"></a>

## What you can make

### 60 fps editing &amp; 10-bit color workspace

Cut 4K clips, sync multi-cam shoots, grade with Lift/Gamma/Gain wheels, curves, `.cube` LUTs, and live GPU scopes in one native timeline.

![Video Editor Color workspace with RGB Parade scopes, wheels and curves](docs/media/banner-color-3d.jpg)

![Original footage vs 10-bit GPU color grade and bloom](docs/media/compare-color-grade.webp)

### Real 3D titles, lights &amp; GPU particles

Extrude 3D typography, light scenes with soft shadows, and render 50k GPU particles directly on the timeline.

![Original clip vs 3D extruded text, lights and GPU particles](docs/media/compare-3d-particles.webp)

### Motion graphics &amp; kinetic typography

Animate headlines letter by letter with paths, shadows, glows, and reusable motion templates.

![Original clip vs kinetic text animators and layer styles](docs/media/compare-motion-fx.webp)

### Built-in audio studio

Mix tracks at 48 kHz, isolate voices offline, and load CLAP, VST3, or AudioUnit plug-ins.

![Audio workspace with Track Mixer, Voice Isolation and loudness meters](docs/media/workspace-audio.jpg)

### Edit with Claude Code

Describe the cut: Claude Code edits to the beat, inspects real rendered frames over MCP, and exports your project.

![Preview zoom-out revealing Video Editor live timeline edited by Claude Code over MCP](docs/media/meta-zoomout-mcp.webp)

<p align="center"><sub><strong>Edited by Claude Code inside Video Editor</strong> — cut to the beat, then zoomed out of the live Preview.</sub></p>

### Optical-flow slow motion &amp; 180° motion blur

Smooth `0.15x` optical-flow retiming and natural 180° GPU vector motion blur built in free, in one pass.

![Original 1x vs standard 0.15x vs optical flow 0.15x slow motion](docs/media/compare-slowmo.webp)

![Original vs 180-degree GPU vector motion blur](docs/media/compare-rsmb.webp)

---

<a id="how-it-compares"></a>

## How it compares

Pro finishing tools locally, for free, at **5x–9x less memory** than peer open-source editors.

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

> **When to use something else:** Resolve Studio for studio DI, Premiere/AE for `.prproj`/`.aep` handoffs, or a browser tool for quick trims.

---

<a id="benchmarks"></a>

## Benchmarks

Median of repeated runs on real hardware, verified with `ffprobe` for true 10-bit output.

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

<a id="features"></a>

## Features, plugins &amp; automation

Every major capability, what it does under the hood, and when to reach for it.

### Editing &amp; timeline

| Feature | What it does | When to use it |
| :--- | :--- | :--- |
| **60 fps GPU timeline** | Multi-track Metal (macOS) and DirectX 12 (Windows) compositing with hardware decode and RAM preview | Cutting 4K timelines smoothly without pre-rendering |
| **Source Monitor &amp; 3/4-point edit** | Dedicated source viewer with In/Out marks, Insert/Overwrite, and J/K/L audio scrub | Reviewing long shoots and assembling selects fast |
| **Dynamic 2-up trim &amp; clip controls** | Ripple, Roll, Slip, and Slide trimming with dual-frame live preview, `Q`/`W` trim to playhead, `D` disable/enable clip, `Replace media`, and inline `Go to time` | Tightening pacing, swapping takes in place, and testing cuts non-destructively |
| **Multicam editing** | Audio FFT or timecode sync with a live 2×2 / 3×3 switching grid and undoable flatten | Interviews, concerts, and multi-angle shoots |
| **Nested precomps &amp; track mattes** | Compound sequences with collapse transforms, atomic composition FPS rescaling, active compound-clip export, and alpha/luma mattes | Grouping complex layers, retiming full comps, and building reusable graphics |
| **Local Whisper transcription** | Offline speech-to-text with word-level text cuts and `.srt`/`.vtt`/`.ass` export | Cutting talking-head videos by deleting sentences and generating captions |
| **Optical-flow speed ramps** | GPU optical-flow frame interpolation down to `0.15x` with curve control | Smooth slow motion and speed-ramped transitions |
| **180° vector motion blur** | GPU motion-vector shutter blur in a single render pass | Making crisp drone, action, or retimed footage look cinematic |
| **Customizable UI palette** | Built-in dark workspace presets plus custom surface and accent pickers with automatic contrast in Settings | Matching your grading environment or personal taste |

### Color, HDR &amp; keying

| Feature | What it does | When to use it |
| :--- | :--- | :--- |
| **OpenColorIO 2.5 (ACES 2.0) &amp; float32** | Scene-linear color management with optional 32-bit float compositing and HDR PQ/HLG preview/export | Grading wide-gamut log cameras or delivering HDR masters |
| **Wheels, curves &amp; `.cube` LUTs** | Primary Lift/Gamma/Gain wheels, RGB/Luma/Hue-vs-Hue/Sat/Lum curves, and 3D LUTs | Balancing exposure, skin tones, and creative looks |
| **Power Windows &amp; Shot Color Match** | Tracked selective grading regions and automatic reference-frame color matching | Matching A-cam/B-cam angles or relighting a subject |
| **Live GPU scopes** | Real-time Waveform, RGB Parade, Vectorscope, and Histogram | Verifying exposure, white balance, and broadcast-safe levels |
| **Chroma/Luma keyers &amp; Bezier masks** | Matte preview, spill suppression, and animated feathered masks | Green-screen composites, sky replacements, and selective FX |

### 3D, motion graphics &amp; VFX

| Feature | What it does | When to use it |
| :--- | :--- | :--- |
| **2.5D/3D cameras &amp; lights** | 1-node and 2-node cameras with Depth of Field bokeh plus directional/point/spot/ambient lights with 2×2 PCF shadows | Parallax title cards, product callouts, and layered 3D scenes |
| **Extruded 3D text &amp; glTF 2.0 PBR** | Watertight extruded 3D typography/shapes and imported `.glb`/`.gltf` models on the same timeline | 3D openers and object overlays without leaving the editor |
| **50k GPU particle system** | Native WGSL particle emitters with physics, forces, and camera depth | Snow, sparks, dust motes, and atmospheric backdrops |
| **2D, planar, mask &amp; 3D camera tracking** | Point/4-corner planar trackers and pure-Rust bundle-adjusted SfM 3D camera solver | Pinning callouts, screen replacements, and 3D titles onto moving footage |
| **Warp &amp; distortion tools** | ARAP Puppet Pin, Mesh Warp, Bezier Warp, Liquify, and Displacement Map | Organic deformation, character motion, and stylized transitions |
| **Text Animators, Lottie &amp; Expressions** | Per-character range selectors, Text-on-Path, HarfBuzz BiDi/CJK shaping, Lottie playback, and AE-compatible JS expressions with Expression Controls | Reusable lower thirds, kinetic typography, and data-driven motion templates |
| **67 GPU effects, 44 transitions &amp; 6 layer styles** | Built-in Glow, Film Grain, RGB Split, Fluted/Ripple Glass, CRT, VHS, Glitch, Drop/Inner Shadow, Bevel, and Stroke | Finishing looks and motion polish with zero paid plugins |

### Audio &amp; extensibility

| Feature | What it does | When to use it |
| :--- | :--- | :--- |
| **48 kHz lock-free Track Mixer** | Submix buses, pre/post-fader sends, lane automation, and ITU-R BS.1770-5 LUFS metering | Mixing dialogue, music, and SFX to YouTube or broadcast loudness targets |
| **7-stage DSP strip** | Built-in local neural Voice Isolation, Noise Gate, De-Esser, Parametric EQ, Compressor, Loudness Normalizer, and True-Peak Limiter | Cleaning noisy room tone, wind, or camera mic audio locally |
| **CLAP, VST3 &amp; AudioUnit plugins** | Out-of-process audio plugin hosting with automatic latency compensation (PDC) | Running your existing studio EQs, compressors, and reverbs safely |
| **OpenFX 1.5 &amp; WASM video plugins** | Crash-isolated out-of-process OpenFX host and sandboxed Wasmtime GPU/CPU effects | Extending the effect library with third-party or custom code |

### Export, interchange &amp; agent automation

| Feature | What it does | When to use it |
| :--- | :--- | :--- |
| **Mastering &amp; delivery export** | Shared delivery presets (Instagram Reel, YouTube 4K, TikTok, YouTube Shorts, Same as source, Master HEVC 10-bit, Master ProRes), hardware HEVC 10-bit (SDR/PQ/HLG), H.264, AV1 (NVENC/SVT-AV1), ProRes 422/HQ/4444 Alpha (macOS), WebM VP9 Alpha, DNxHR, OpenEXR 16f/32f, PNG 8/16, AAC/Opus/PCM | Delivering anything from social presets to 10-bit masters and alpha VFX plates |
| **Persistent Render Queue &amp; Collect** | Background multi-job export queue and self-contained project archival | Batch rendering overnight or handing off a project folder |
| **OTIO, FCPXML 1.10, EDL &amp; AAF** | Pure-Rust editorial and audio-stem interchange | Moving timelines between Resolve, Premiere, Final Cut, or a DAW |
| **After Effects ExtendScript bridge** | Run [`scripts/ae-export-bridge.jsx`](scripts/ae-export-bridge.jsx) in AE (CS6–CC 2026) to import comps, 2D/3D layers, keyframes, masks, Text Animators, and expressions | Migrating After Effects compositions into a local open-source timeline (not direct `.aep` binary open) |
| **MCP server and `video-editor` command** | The same tools both ways: `projects`, `create_project`, `import_media`, `trash_project`, `restore_project`, `probe`, `beats`, `run` (119 typed Rust session commands), `frame` (PNG inspection), `export`, `catalog`, `search` and `cli`, paired with the [Agent Skill](skills/video-editor/SKILL.md) | Letting Claude Code, Codex, Cursor or a shell script assemble, verify, and render edits |
| **21 native CLI subcommands** | Headless `editor` binary (`probe`, `loudness`, `waveform`, `beats`, `frame`, `thumbnail`, `filmstrip`, `scenes`, `proxy`, `catalog`, `search`, `apply`, `run`, `render`, `export`, `render-queue`, `template`, `transcribe`, `captions`, `subtitles`, `interchange`) | CI render pipelines, batch scripting, and automated video generation |
| **10 interface languages** | Full localization in English, Italian, Spanish, French, German, Portuguese (BR), Turkish, Japanese, Korean, and Simplified Chinese | Working in your native language with proper CJK typography |

<details>
<summary><strong>Build from source (for contributors &amp; developers)</strong></summary>

```sh
# 1. Build vendored native libraries into vendor/
sh scripts/build-ffmpeg-shared.sh        # macOS arm64 (or build-ffmpeg-shared-win.sh in WSL)
sh scripts/build-ocio-static.sh          # macOS arm64 (or build-ocio-static-win.sh in MSVC x64 shell)
sh scripts/fetch-onnxruntime.sh          # pinned ONNX Runtime for transcription and beat tracking
sh scripts/fetch-beat-model.sh           # pinned model that finds the beats and bars of a song
sh scripts/fetch-dxc.sh                  # Windows x64 only (dxcompiler.dll)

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

## Contributing &amp; license

Bug reports, feature ideas, translations (10 languages included), plugins, and pull requests are welcome. Start with an [issue](https://github.com/matteodante/video-editor/issues) or [docs/EXTENDING.md](docs/EXTENDING.md).

Dual-licensed under [**AGPL-3.0-or-later**](LICENSE) and an optional [**Commercial License**](LICENSE-COMMERCIAL.md). Keep [**NOTICE**](NOTICE) and [**THIRD_PARTY_NOTICES.md**](THIRD_PARTY_NOTICES.md) intact when redistributing or building upon this project.
