# Benchmarks

All measurements on this page follow a repeatable export harness ([`scripts/bench-showcase.mjs`](../scripts/bench-showcase.mjs)) with one discarded warmup pass followed by five measured iterations (`three` for the slow CPU `libx265` baseline). Every output file is checked with `ffprobe` for exact codec (`hevc`), 10-bit pixel format (`yuv420p10le`), dimensions, frame count, and muxed `aac` audio before a run counts.

## Test environment

- **Machine**: Apple M4 (10 CPU cores, 16 GB unified memory), `darwin 27.2.0 (arm64)`
- **System load at start**: `2.26 2.20 2.32`
- **Source clip**: Real 4K 4:3 10-bit HEVC (`3840x2880`, `yuv420p10le`, `59.94 fps`) DJI Avata 2 footage (`--media`), starting 60 frames into the clip so speed ramps have full temporal headroom, paired with a synthetic 48 kHz stereo WAV audio bed
- **Output settings**: `hevc_main10` (`P010` hardware VideoToolbox), `aac` 192 kbps audio, `bitsPerPixel: 0.25`

## Results (Apple M4, 16 GB)

| Workload | Output | Frames | Median fps | Range (min to max) | Median wall time | File size | Errors |
|---|---|---|---|---|---|---|---|
| `core-4k10` (GPU color wheels + vignette + AAC) | `3840x2160` 10-bit @ `59.94 fps` | 600 (10.01 s) | **55.44 fps** | 53.90 to 55.54 fps (`n=5`) | 10.82 s (0.92x real-time) | 149.92 MB | 0 |
| `flow-rsmb-1080p` (optical-flow speed ramp + 180 deg vector motion blur + grade) | `1080x1920` 10-bit @ `59.94 fps` | 300 (5.01 s) | **24.91 fps** | 24.72 to 24.94 fps (`n=5`) | 12.04 s (0.42x real-time) | 19.10 MB | 0 |
| `stabilized-flow-1080p` (downstream `ClipStageProvider` Gyroflow + `InputColorSpace` D-Log M + optical-flow speed ramp + 180 deg vector blur + grade, 1 pass, 0 GB intermediates) | `1080x1920` 10-bit @ `59.94 fps` | 300 (5.01 s) | **43.08 fps** | 42.91 to 43.17 fps (`n=5`) | 6.96 s (0.72x real-time) | 19.17 MB | 0 |

### Reference baselines on the same 600-frame 4K 10-bit slice

| Baseline | Output | Median fps | Range (min to max) | Median wall time | File size | Ratio vs `core-4k10` |
|---|---|---|---|---|---|---|
| `ffmpeg` raw `hevc_videotoolbox` (`p010le`, scale only, no grading) | `3840x2160` 10-bit | **55.97 fps** | 55.38 to 56.52 fps (`n=5`) | 10.72 s | 150.26 MB | 1.01x (hardware ceiling) |
| `ffmpeg` CPU `libx265 -preset medium` (`yuv420p10le`, scale only, no grading) | `3840x2160` 10-bit | **5.92 fps** | 5.90 to 5.97 fps (`n=3`) | 101.29 s | 170.05 MB | **9.36x faster** with `video-editor` |

## What limits the numbers

1. **`core-4k10` is encoder-bound by VideoToolbox.** Raw `ffmpeg hevc_videotoolbox` scaling with zero color grading finishes 600 frames in 10.72 s (`55.97 fps`). Running the full 16-bit half-float `wgpu` color-wheels and vignette pipeline with zero-copy `IOSurface` textures adds 0.10 s across 600 frames (`10.82 s`, `55.44 fps`), within 1% of the hardware encoder ceiling.
2. **Why `stabilized-flow-1080p` is faster than unstabilized `flow-rsmb-1080p`.** When a downstream `ClipStageProvider` is active, the stabilization warp reframes the `3840x2880` 4:3 frame directly into the `1080x1920` (2.07M pixels) target canvas *before* the optical-flow and vector motion-blur shaders execute. Without that stage, optical flow and vector blur process the full `3840x2880` input texture (11.06M pixels, 5.3x larger) before the final scale to `1080x1920`.
3. **Why no automated DaVinci Resolve Free fps row appears here.** DaVinci Resolve Free 21.2.0 was verified locally on the same Mac. Its developer scripting documentation (`Developer/Scripting/README.md`) restricts external Python/Lua render automation to the paid Studio edition, so we do not publish unverified or hand-timed numbers alongside automated 5-run medians. Instead, comparison tables list verified feature boundaries (10-bit hardware H.264/H.265 export limits on Windows/Linux, Studio-locked Optical Flow Speed Warp, Studio-locked Motion Blur FX, and Studio-locked external scripting).

## Reproduce locally

### Quick check with synthetic 4K 10-bit media (no external files required)

```sh
node scripts/bench-showcase.mjs --runs=5 --ffmpeg-baseline
```

On the first run without `--media`, the script generates a temporary 10.5 s `3840x2160` 10-bit 59.94 fps test source in your OS temp directory, runs all MIT core workloads, verifies every output with `ffprobe`, and deletes temporary files when done.

### With your own 4K clip or downstream stabilization addon

```sh
node scripts/bench-showcase.mjs \
  --runs=5 \
  --ffmpeg-baseline \
  --media=/path/to/clip.mp4 \
  --addon=/path/to/addon.node \
  --with-stabilization \
  --input-color=dlog-m
```
