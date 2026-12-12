[![Video Editor](docs/media/masthead.svg)](https://matteodante.github.io/video-editor/)

**Video Editor** is a free, open-source desktop editor for macOS and Windows. Cut across tracks, grade in 10-bit, composite on the GPU and mix audio in one local project.

[Try the interactive timeline](https://matteodante.github.io/video-editor/) · [User guide](docs/USER_GUIDE.md) · [Releases](https://github.com/matteodante/video-editor/releases) · [Benchmarks](docs/BENCHMARKS.md)

## Download

| System | Installer | First launch |
| --- | --- | --- |
| macOS · Apple silicon | [Download DMG](https://github.com/matteodante/video-editor/releases/latest/download/Video-Editor-arm64.dmg) | Drag the app into Applications and open it once. In System Settings, use Privacy & Security › Open Anyway. |
| Windows 10 or 11 · x64 | [Download EXE](https://github.com/matteodante/video-editor/releases/latest/download/Video-Editor-x64.exe) | If SmartScreen appears, choose More info › Run anyway. |

Both builds are unsigned. Only continue if you trust the source.

![Edit workspace with the viewer, media bin and multitrack timeline](docs/media/editor-ui-hero.jpg)

<a id="what-you-can-make"></a>

## Features

- **Edit** with ripple and roll trims, multicam angles, local transcription and captions.
- **Grade** with curves, secondary keys, LUTs, shot matching and HDR monitoring.
- **Composite** with animated masks, camera tracking, titles, particles and optical flow.
- **Mix** with automation, buses and CLAP, VST3 or Audio Unit plug-ins.
- **Deliver** in H.264, HEVC or AV1. Exchange timelines using OTIO, FCPXML or EDL.

<details>
<summary>See color, audio and motion examples</summary>

![Color workspace](docs/media/workspace-color.jpg)
![Audio mixer](docs/media/workspace-audio.jpg)
![Optical flow compared with frame repetition](docs/media/compare-slowmo.webp)
![Vector motion blur at 180 degrees](docs/media/compare-rsmb.webp)
![3D typography with GPU particles](docs/media/compare-3d-particles.webp)

</details>

<a id="claude-code"></a>

## Edit with an agent

Choose **AI Agents › Connect Claude & Cursor** in the desktop app. The local MCP server lets a connected agent inspect clips, apply edits and export a project. See the [agent setup guide](skills/video-editor/SKILL.md) for the full workflow.

<details>
<summary>Install with Claude Code, Cursor or Codex</summary>

```text
Read https://github.com/matteodante/video-editor/blob/main/skills/video-editor/SKILL.md and install Video Editor from https://github.com/matteodante/video-editor/releases/latest for my OS. Connect the MCP server and skill (or guide me to click AI Agents -> Connect Claude & Cursor inside the app), then verify everything works by running a quick probe test.
```

</details>

<a id="how-it-compares"></a>

## Benchmarks

The same nine-second 4K timeline exported to 10-bit HEVC in **10.2 seconds on Apple M4** and **6.0 seconds on RTX 5070 Ti**. These are medians of five runs. [Read the test method and results](docs/BENCHMARKS.md).

<details>
<summary>Compare export time, memory and output formats</summary>

<!-- bench:headline -->

| Exporting a 9-second 4K timeline | Apple M4 | RTX 5070 Ti |
|---|---|---|
| 10-bit HEVC, time | **10.2 s**, 1.7x faster than FilmCraft (H.264 High 10) | **6.0 s**, 2.8x faster than FilmCraft (H.264 High 10) |
| ProRes 422 HQ, time | **9.9 s**, 1.3x faster than FilmCraft, 4.0x faster than EffectCraft | not measured: video-editor exports ProRes only on macOS |
| 8-bit H.264, time | **10.0 s**, 1.1x slower than FilmCraft, 3.5x faster than EffectCraft | **5.9 s**, 1.4x faster than FilmCraft, 7.4x faster than EffectCraft |
| 8-bit H.264, peak memory | **708 MB resident**, 5.0x less than FilmCraft, 8.9x less than EffectCraft | **5,015 MB committed**, 1.5x less than FilmCraft, 1.5x less than EffectCraft |

**Peak memory is not counted the same way on these machines.** Apple M4 counts the resident memory of the largest process and RTX 5070 Ti counts the memory committed by the whole process tree. Compare the memory of two editors on one machine, never the memory of one editor on two machines.

<!-- /bench:headline -->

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

<!-- bench:tradeoff -->

- **10-bit delivery file, Apple M4.** FilmCraft 0.21 (HEVC hardware) finishes in 9.6 s, video-editor in 10.2 s. The file FilmCraft writes there is 8-bit, not the 10-bit that was asked for.
- **8-bit delivery file, Apple M4.** FilmCraft 0.21 (H.264 hardware) finishes in 9.3 s, video-editor in 10.0 s. FilmCraft uses 5.0x the memory to do it.

<!-- /bench:tradeoff -->

<!-- bench:ceiling -->

- **4K 10-bit graded export, Apple M4:** 57.4 fps (10.5 s for a 10 s clip). Level with ffmpeg alone on the hardware encoder and 9.4x as fast as ffmpeg alone on the CPU encoder.
- **Optical-flow speed ramp with 180° motion blur, Apple M4:** 26.2 fps (11.5 s for a 5 s clip). One pass, no intermediate file.
- **4K 10-bit graded export, RTX 5070 Ti:** 108.5 fps (5.5 s for a 10 s clip). At 84% of the speed of ffmpeg alone on the hardware encoder and 9.9x as fast as ffmpeg alone on the CPU encoder.
- **Optical-flow speed ramp with 180° motion blur, RTX 5070 Ti:** 144.7 fps (2.1 s for a 5 s clip). One pass, no intermediate file.

<!-- /bench:ceiling -->

Reproduce the timeline suite with `node scripts/bench-competitors.mjs --runs=5`.

</details>

## Build and contribute

[Architecture](docs/ARCHITECTURE.md) · [Extending the editor](docs/EXTENDING.md) · [Issues](https://github.com/matteodante/video-editor/issues) · [Code origins](ORIGINS.md)

<details>
<summary>Build from source</summary>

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

</details>

## License

Available under [AGPL-3.0-or-later](LICENSE) or a [commercial license](LICENSE-COMMERCIAL.md). Keep [NOTICE](NOTICE) and [third-party notices](THIRD_PARTY_NOTICES.md) with redistributions.

Sponsored by [DroneClean Studio](https://droneclean.app), a desktop editor for drone footage built on this engine.
