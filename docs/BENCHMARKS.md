# Benchmarks

All measurements on this page use two repeatable harnesses in [`scripts/`](../scripts/) and follow a 1-warmup + 5-run protocol verified by `ffprobe` and `ffmpeg signalstats`:

1. [`scripts/bench-competitors.mjs`](../scripts/bench-competitors.mjs) compares `video-editor`, `FilmCraft CLI v0.21.0`, `EffectCraft CLI v0.26.0`, and ungraded `ffmpeg` VideoToolbox ceilings on a **9.01 s (`540`-frame, `3840x2160 @ 59.94 fps`) mixed-codec multi-clip timeline** over 5 interleaved rounds (`A,B,C -> B,C,A -> ...`), measuring each contender in an isolated child process with `/usr/bin/time -l`.
2. [`scripts/bench-showcase.mjs`](../scripts/bench-showcase.mjs) measures single-clip 4K 10-bit throughput vs Apple M4 chip limits and optical-flow + vector motion blur (`1080x1920 @ 59.94 fps`).

---

## 1. Mixed-codec multi-clip 4K timeline vs competitors (Apple M4, 16 GB)

- **Machine**: Apple M4 (10 CPU cores, 16 GB unified memory), `darwin 27.2.0 (arm64)`
- **System load**: before `10.05 7.87 6.15`, after `8.72 10.48 10.14`
- **Mixed-codec timeline (`540` frames = `9.01 s` @ `3840x2160 59.94 fps`)**:
  - **V1 (3 codecs in one sequence + 2× 30-frame cross-dissolves)**: `clip1` (`hevc/Main 10`, `yuv420p10le`), `clip2` (`h264/High`, `yuv420p`), `clip3` (`prores/HQ`, `yuv422p10le`)
  - **V2**: `640x160` transparent RGBA PNG badge overlay
  - **V3**: crisp white title text overlay
  - **Color grade + vignette**: full-span GPU grade (`video-editor` adjustment layer, FilmCraft Lumetri preset + vignette, EffectCraft Lumetri Color adjustment layer)
  - **Audio mix**: clip audio + 48 kHz stereo WAV background track
- **Verification**: every run passed `ffprobe` (`3840x2160`, `540 ± 2` frames, valid audio stream) AND 3-segment non-black luma (`signalstats` at `1.5 s`, `4.5 s`, `7.5 s`), `0` errors.

### A. 10-bit deliverable (60 Mbps target + AAC audio)

| Contender | Median wall | Range (min-max) | Median fps | Probed format & depth (`ffprobe`) | Peak RSS | Total CPU |
|---|---:|---:|---:|---|---:|---:|
| **`video-editor` (`hevc_main10`)** | **11.61 s** | 11.51–11.61 s | **46.5 fps** | `hevc / Main 10` (`yuv420p10le`, **true 10-bit**) | **782 MB** | **5.22 s** |
| `FilmCraft v0.21` (`--format hevc` auto) | 10.35 s | 10.23–10.40 s | 52.2 fps | `hevc / Main` (**`yuv420p` — 8-bit downgrade**) | 3,859 MB | 20.93 s |
| `FilmCraft v0.21` (`H.264 High 10 Master`) | 37.23 s | 37.13–37.79 s | 14.5 fps | `h264 / High 10` (`yuv420p10le`, true 10-bit) | 4,033 MB | 282.22 s |
| `EffectCraft v0.26` (`--format hevc --profile main10`)* | 80.59 s (1.0 s) | — | 0.74 fps | `hevc / Main 10` (`yuv420p10le`, true 10-bit) | 6,876 MB | 103.49 s |

*\*EffectCraft's pure-Rust CPU HEVC Main 10 encoder runs at `0.74 fps` (`60` frames in `80.59 s`), measured on a dedicated `1.001 s` graded 4K single-clip probe (`>50x` slower than `video-editor`).*

### B. 10-bit master (`Apple ProRes 422 HQ`, `yuv422p10le` + PCM)

| Contender | Median wall | Range (min-max) | Median fps | Probed format & depth (`ffprobe`) | Peak RSS | Total CPU |
|---|---:|---:|---:|---|---:|---:|
| **`video-editor` (`prores_422_hq`)** | **11.98 s** | 11.90–12.26 s | **45.1 fps** | `prores / HQ` (`yuv422p10le`) | **872 MB** | **6.66 s** |
| `FilmCraft v0.21` (`Apple ProRes 422 HQ`) | 30.32 s | 29.98–30.39 s | 17.8 fps | `prores / HQ` (`yuv422p10le`) | 3,569 MB | 250.65 s |
| `EffectCraft v0.26` (`--format prores --prores hq`) | 47.96 s | 47.64–48.99 s | 11.3 fps | `prores / HQ` (`yuv422p10le`) | 6,838 MB | 382.08 s |

### C. 8-bit delivery (`H.264 High`, 60 Mbps target + AAC)

| Contender | Median wall | Range (min-max) | Median fps | Probed format & depth (`ffprobe`) | Peak RSS | Total CPU |
|---|---:|---:|---:|---|---:|---:|
| **`video-editor` (`h264`)** | **11.48 s** | 11.40–11.50 s | **47.0 fps** | `h264 / High` (`yuv420p`) | **795 MB** | **5.26 s** |
| `FilmCraft v0.21` (`High Quality 2160p 4K` HW) | **10.13 s** | 10.02–10.27 s | **53.3 fps** | `h264 / High` (`yuv420p`) | 3,804 MB | 20.92 s |
| `EffectCraft v0.26` (`--format h264` SW) | 41.04 s | 40.85–41.20 s | 13.2 fps | `h264 / High` (`yuv420p`) | 6,454 MB | 274.03 s |

### D. Ungraded Apple M4 hardware ceilings (`ffmpeg` VideoToolbox, 240 frames)

| Reference baseline | Median fps | Median wall | Peak RSS | Total CPU |
|---|---:|---:|---:|---:|
| `ffmpeg` `hevc_videotoolbox` (`p010le`, no grade/overlays) | 55.4 fps | 4.33 s | 999 MB | 14.22 s |
| `ffmpeg` `prores_videotoolbox` (`hq`, no grade/overlays) | 105.7 fps | 2.27 s | 1,040 MB | 18.59 s |
| `ffmpeg` `h264_videotoolbox` (`nv12`, no grade/overlays) | 56.6 fps | 4.24 s | 939 MB | 14.22 s |

---

## 2. Single-clip throughput & paid-tier FX (`bench-showcase.mjs`)

- **Machine**: Apple M4 (10 CPU cores, 16 GB unified memory), `darwin 27.2.0 (arm64)`
- **System load at start**: `2.26 2.20 2.32`
- **Source clip**: Real 4K 4:3 10-bit HEVC (`3840x2880`, `yuv420p10le`, `59.94 fps`) footage paired with a 48 kHz stereo WAV audio bed
- **Output settings**: `hevc_main10` (`P010` hardware VideoToolbox), `aac` 192 kbps audio, `bitsPerPixel: 0.25`

| Workload | Output | Frames | Median fps | Range (min to max) | Median wall time | File size | Errors |
|---|---|---|---|---|---|---|---|
| `core-4k10` (GPU color wheels + vignette + AAC) | `3840x2160` 10-bit @ `59.94 fps` | 600 (10.01 s) | **55.44 fps** | 53.90 to 55.54 fps (`n=5`) | 10.82 s (0.92x real-time) | 149.92 MB | 0 |
| `flow-rsmb-1080p` (optical-flow speed ramp + 180 deg vector motion blur + grade) | `1080x1920` 10-bit @ `59.94 fps` | 300 (5.01 s) | **24.91 fps** | 24.72 to 24.94 fps (`n=5`) | 12.04 s (0.42x real-time) | 19.10 MB | 0 |

### Reference baselines on the same 600-frame 4K 10-bit slice

| Baseline | Output | Median fps | Range (min to max) | Median wall time | File size | Ratio vs `core-4k10` |
|---|---|---|---|---|---|---|
| `ffmpeg` raw `hevc_videotoolbox` (`p010le`, scale only, no grading) | `3840x2160` 10-bit | **55.97 fps** | 55.38 to 56.52 fps (`n=5`) | 10.72 s | 150.26 MB | 1.01x (hardware ceiling) |
| `ffmpeg` CPU `libx265 -preset medium` (`yuv420p10le`, scale only, no grading) | `3840x2160` 10-bit | **5.92 fps** | 5.90 to 5.97 fps (`n=3`) | 101.29 s | 170.05 MB | **9.36x faster** with `video-editor` |

---

## What limits each number

1. **Why `video-editor` dominates true 10-bit delivery and ProRes with <0.9 GB RAM.** `video-editor` decodes via VideoToolbox directly into Metal `wgpu` textures, applies 16-bit half-float color, text, PNG compositing, and transitions on GPU, and feeds native VideoToolbox `P010`, `ProRes 422 HQ`, and `H.264` hardware encoders. On the mixed 540-frame sequence it hits ~45–47 fps across all codecs (bounded by multi-track compositing + PNG/text layers + dual-stream transition decoding) while holding peak memory under `880 MB` and CPU work to `5.2–6.7 s`.
2. **Why FilmCraft falls behind on true 10-bit (`3.2x`) and ProRes (`2.5x`) and uses `4x–5x` RAM.** On macOS, FilmCraft's README notes that VideoToolbox HEVC outputs **8-bit SDR only** (`yuv420p`) and that color grading runs on CPU. Real 10-bit outputs (`H.264 High 10 Master` and `Apple ProRes 422 HQ`) fall back to FilmCraft's pure-Rust CPU encoders (`250–282 s` CPU time) and cache ~`3.6–4.0 GB` RSS. When both editors hit VideoToolbox 8-bit `H.264`, FilmCraft leads by `1.35 s` (`10.13 s` vs `11.48 s`) while using `4.8x` more RAM and `4.0x` more CPU.
3. **Why EffectCraft trails on export speed (`4.0x–>50x`) and RAM (`6.5–6.9 GB`).** EffectCraft's compositor is GPU-accelerated (`--gpu`), but every video encoder (`H.264`, `HEVC Main 10`, `ProRes 422 HQ`) is pure-Rust CPU software (`274–382 s` CPU work), and its `1536 MB` GPU upload cache evicts textures on 4K frames.
4. **Why no automated DaVinci Resolve Free fps row appears here.** DaVinci Resolve Free 21.2.0 was checked locally on the same Mac. Its developer scripting documentation (`Developer/Scripting/README.md`) restricts external Python/Lua render automation to the paid `$295` Studio edition, so we never publish unverified or hand-timed numbers alongside automated 5-run medians. Instead, comparison tables list verified feature boundaries (10-bit hardware H.264/H.265 export limits on Windows/Linux, Studio-locked Optical Flow Speed Warp, Studio-locked Motion Blur FX, and Studio-locked external scripting).

---

## Reproduce locally

### Quick check with synthetic mixed-codec 4K media (zero external files required)

```sh
node scripts/bench-competitors.mjs --runs=5
node scripts/bench-showcase.mjs --runs=5 --ffmpeg-baseline
```

Without `--media-dir` or `--media`, both scripts generate temporary deterministic `3840x2160 @ 59.94 fps` test clips in your OS temp folder, verify every exported output with `ffprobe` and `ffmpeg signalstats`, and delete temporary files when finished. Pass `--filmcraft=/path/to/filmcraft-cli` and `--effectcraft=/path/to/effectcraft-cli` to include competitor binaries.
