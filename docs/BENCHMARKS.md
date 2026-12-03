# Benchmarks

This page holds every benchmark number of `video-editor`: what was measured, on which machine, how it was measured, and what was not measured.

`node scripts/generate-charts.mjs` writes each chart and each table on this page from the reports in [`docs/bench-data/`](bench-data/). Nobody types a number into this page. A machine appears next to the others when its report is in that folder.

## At a glance

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/chart-competitors-speed-dark.svg">
  <img alt="Bar chart of the seconds each editor takes to export the 4K timeline, for each of the three exports and each measured machine. The tables on this page have the same numbers." src="media/chart-competitors-speed-light.svg" width="640">
</picture>

<!-- bench:glance -->

| Export | Machine | video-editor | Peak memory | Against the other editors |
|---|---|---:|---:|---|
| 10-bit delivery file | Apple M4 | 11.6 s | 782 MB resident | 3.2x faster than FilmCraft (H.264 High 10). |
| 10-bit delivery file | RTX 5070 Ti | 11.5 s | 4,975 MB committed | 1.6x faster than FilmCraft (H.264 High 10). |
| 10-bit master | Apple M4 | 12.0 s | 872 MB resident | 2.5x faster than FilmCraft and 4.0x faster than EffectCraft. |
| 10-bit master | RTX 5070 Ti | not measured |  | Not measured: video-editor exports ProRes only on macOS. |
| 8-bit delivery file | Apple M4 | 11.5 s | 795 MB resident | 1.1x slower than FilmCraft and 3.6x faster than EffectCraft. |
| 8-bit delivery file | RTX 5070 Ti | 11.5 s | 4,710 MB committed | 1.4x slower than FilmCraft and 3.6x faster than EffectCraft. |

**Peak memory is not counted the same way on these machines.** Apple M4 counts the resident memory of the largest process and RTX 5070 Ti counts the memory committed by the whole process tree. Compare the memory of two editors on one machine, never the memory of one editor on two machines.

<!-- /bench:glance -->

A ratio compares `video-editor` with one other editor that wrote a file of the same bit depth. A difference of less than 5% reads "level with".

## The machines

<!-- bench:machines -->

| Machine | CPU | GPU | Memory | System | Suites run | Where the numbers come from |
|---|---|---|---:|---|---|---|
| **Apple M4** | Apple M4, 10 logical cores | Apple M4 integrated GPU | 16 GB | macOS (darwin 27.2.0, arm64) | timeline against other editors<br>one clip against ffmpeg alone | copied from the tables published earlier (the raw report was not kept) |
| **RTX 5070 Ti** | AMD Ryzen 7 9800X3D, 16 logical cores | NVIDIA GeForce RTX 5070 Ti | 31 GB | Windows 11 Pro (10.0.26300) | timeline against other editors<br>one clip against ffmpeg alone | the raw report of the run |

- **Apple M4, timeline suite:** 1 warmup and 5 timed runs of each export, against FilmCraft 0.21 and EffectCraft 0.26. Load average 10.05 7.87 6.15 before and 8.72 10.48 10.14 after.
- **RTX 5070 Ti, timeline suite:** 1 warmup and 5 timed runs of each export, against FilmCraft 0.21 and EffectCraft 0.26. The script generated its clips. 13% of the CPU was busy with other work before and 17% after.
- **Apple M4, one-clip suite:** real footage, 3840x2880 hevc `yuv420p10le` at 59.94 fps. Load average 2.26 2.20 2.32 at the start.
- **RTX 5070 Ti, one-clip suite:** real footage, 3840x2880 hevc `yuv420p10le` at 59.94 fps. 14% of the CPU was busy with other work before and 19% after.
- **One-clip suite, across machines:** each machine read a clip of the same format. The reports record the format and not the file, so it may not be the same clip.

<!-- /bench:machines -->

## Suite 1: a 4K timeline against other editors

[`scripts/bench-competitors.mjs`](../scripts/bench-competitors.mjs) builds the same timeline in each editor and exports it three ways.

The timeline is 540 frames of 3840x2160 at 59.94 fps, which is 9.01 seconds:

- Video track 1 holds three clips in three codecs: HEVC Main 10 (`yuv420p10le`), H.264 High (`yuv420p`), and ProRes 422 HQ (`yuv422p10le`). Two 30-frame cross-dissolves join the clips, so two 4K streams decode at the same time during each dissolve.
- Video track 2 holds a 640x160 transparent PNG logo.
- Video track 3 holds a white text title.
- A colour grade and a vignette cover the whole timeline.
- The audio mixes the sound of the clips with a 48 kHz stereo music track.

Each editor gets the same three jobs. The table shows how each job was requested.

| Export | `video-editor` | FilmCraft CLI | EffectCraft CLI |
|---|---|---|---|
| 10-bit delivery file | `hevc_main10`, 60 Mbps asked | `--format hevc` with 60 Mbps asked, and the `H.264 High 10 Master` preset with the preset's own bitrate | `--format hevc --profile main10`, on a short test clip only |
| 10-bit master | `prores_422_hq` | the `Apple ProRes 422 HQ` preset | `--format prores --prores hq` |
| 8-bit delivery file | `h264`, 60 Mbps asked | the `High Quality 2160p 4K` preset with the preset's own bitrate | `--format h264` with 60 Mbps asked |

The editors do not write the same bitrate, even where the script asked each for 60 Mbps. The tables below print the bitrate that `ffprobe` read from each file. A report copied from an older page has none, and its rows read "not recorded".

`video-editor` writes ProRes on macOS only. On another system its ProRes row reads "not measured", and the other editors' ProRes exports stand without a ratio.

<!-- bench:timeline -->

**Peak memory is not counted the same way on these machines.** Apple M4 counts the resident memory of the largest process and RTX 5070 Ti counts the memory committed by the whole process tree. Compare the memory of two editors on one machine, never the memory of one editor on two machines.

### 10-bit delivery file (HEVC or H.264, AAC audio)

| Machine | Export | File written (ffprobe) | Bitrate of the file | Time, median (lowest to highest) | fps | Peak memory | CPU time |
|---|---|---|---:|---:|---:|---:|---:|
| Apple M4 | **video-editor, HEVC Main 10** | hevc Main 10, `yuv420p10le` | not recorded | 11.61 s (11.51 s to 11.61 s) | 46.5 | 782 MB resident | 5.22 s |
| Apple M4 | FilmCraft 0.21, HEVC hardware | hevc Main, `yuv420p` **(8-bit)** | not recorded | 10.35 s (10.23 s to 10.40 s) | 52.2 | 3,859 MB resident | 20.93 s |
| Apple M4 | FilmCraft 0.21, H.264 High 10 | h264 High 10, `yuv420p10le` | not recorded | 37.23 s (37.13 s to 37.79 s) | 14.5 | 4,033 MB resident | 282.22 s |
| Apple M4 | EffectCraft 0.26, HEVC Main 10 software | hevc Main 10, `yuv420p10le` | not recorded | timeline not timed: 80.59 s for a 60-frame test clip | 0.74 | 6,876 MB resident | 103.49 s |
| RTX 5070 Ti | **video-editor, HEVC Main 10** | hevc Main 10, `yuv420p10le` | 22.4 Mbps | 11.50 s (11.35 s to 11.59 s) | 47.0 | 4,975 MB committed | 15.55 s |
| RTX 5070 Ti | FilmCraft 0.21, HEVC hardware | hevc Main, `yuv420p` **(8-bit)** | 27.6 Mbps | 6.93 s (6.81 s to 7.40 s) | 77.9 | 7,333 MB committed | 22.16 s |
| RTX 5070 Ti | FilmCraft 0.21, H.264 High 10 | h264 High 10, `yuv420p10le` | 33.2 Mbps | 18.23 s (17.70 s to 19.06 s) | 29.6 | 6,860 MB committed | 159.64 s |

**video-editor on Apple M4.** It finishes 3.2x faster than FilmCraft (H.264 High 10). It uses 5.2x less memory than FilmCraft (H.264 High 10). It uses 54x less CPU time than FilmCraft (H.264 High 10). FilmCraft 0.21 (HEVC hardware) finished sooner, but its file is 8-bit, so these ratios leave it out.

**video-editor on RTX 5070 Ti.** It finishes 1.6x faster than FilmCraft (H.264 High 10). It uses 1.4x less memory than FilmCraft (H.264 High 10). It uses 10x less CPU time than FilmCraft (H.264 High 10). FilmCraft 0.21 (HEVC hardware) finished sooner, but its file is 8-bit, so these ratios leave it out.

### 10-bit master (ProRes 422 HQ, PCM audio)

| Machine | Export | File written (ffprobe) | Bitrate of the file | Time, median (lowest to highest) | fps | Peak memory | CPU time |
|---|---|---|---:|---:|---:|---:|---:|
| Apple M4 | **video-editor, ProRes 422 HQ** | prores HQ, `yuv422p10le` | not recorded | 11.98 s (11.90 s to 12.26 s) | 45.1 | 872 MB resident | 6.66 s |
| Apple M4 | FilmCraft 0.21, ProRes 422 HQ | prores HQ, `yuv422p10le` | not recorded | 30.32 s (29.98 s to 30.39 s) | 17.8 | 3,569 MB resident | 250.65 s |
| Apple M4 | EffectCraft 0.26, ProRes 422 HQ | prores HQ, `yuv422p10le` | not recorded | 47.96 s (47.64 s to 48.99 s) | 11.3 | 6,838 MB resident | 382.08 s |
| RTX 5070 Ti | FilmCraft 0.21, ProRes 422 HQ | prores HQ, `yuv422p10le` | 608 Mbps | 16.73 s (15.78 s to 18.22 s) | 32.3 | 6,637 MB committed | 144.50 s |
| RTX 5070 Ti | EffectCraft 0.26, ProRes 422 HQ | prores HQ, `yuv422p10le` | 530 Mbps | 50.89 s (49.89 s to 52.52 s) | 10.6 | 9,137 MB committed | 335.92 s |
| RTX 5070 Ti | **video-editor, ProRes 422 HQ** |  |  | not measured: video-editor exports ProRes only on macOS ("Apple ProRes hardware export is only available on macOS") |  |  |  |

**video-editor on Apple M4.** It finishes 2.5x faster than FilmCraft and 4.0x faster than EffectCraft. It uses 4.1x less memory than FilmCraft and 7.8x less memory than EffectCraft. It uses 38x less CPU time than FilmCraft and 57x less CPU time than EffectCraft.

### 8-bit delivery file (H.264 High, AAC audio)

| Machine | Export | File written (ffprobe) | Bitrate of the file | Time, median (lowest to highest) | fps | Peak memory | CPU time |
|---|---|---|---:|---:|---:|---:|---:|
| Apple M4 | **video-editor, H.264 High** | h264 High, `yuv420p` | not recorded | 11.48 s (11.40 s to 11.50 s) | 47.0 | 795 MB resident | 5.26 s |
| Apple M4 | FilmCraft 0.21, H.264 hardware | h264 High, `yuv420p` | not recorded | 10.13 s (10.02 s to 10.27 s) | 53.3 | 3,804 MB resident | 20.92 s |
| Apple M4 | EffectCraft 0.26, H.264 software | h264 High, `yuv420p` | not recorded | 41.04 s (40.85 s to 41.20 s) | 13.2 | 6,454 MB resident | 274.03 s |
| RTX 5070 Ti | **video-editor, H.264 High** | h264 High, `yuv420p` | 26.8 Mbps | 11.51 s (10.88 s to 11.61 s) | 46.9 | 4,710 MB committed | 15.72 s |
| RTX 5070 Ti | FilmCraft 0.21, H.264 hardware | h264 High, `yuv420p` | 27.6 Mbps | 8.07 s (7.91 s to 8.22 s) | 67.0 | 7,462 MB committed | 21.00 s |
| RTX 5070 Ti | EffectCraft 0.26, H.264 software | h264 High, `yuv420p` | 29.4 Mbps | 41.31 s (40.81 s to 43.39 s) | 13.1 | 7,369 MB committed | 263.01 s |

**video-editor on Apple M4.** It finishes 1.1x slower than FilmCraft and 3.6x faster than EffectCraft. It uses 4.8x less memory than FilmCraft and 8.1x less memory than EffectCraft. It uses 4.0x less CPU time than FilmCraft and 52x less CPU time than EffectCraft.

**video-editor on RTX 5070 Ti.** It finishes 1.4x slower than FilmCraft and 3.6x faster than EffectCraft. It uses 1.6x less memory than EffectCraft and 1.6x less memory than FilmCraft. It uses 1.3x less CPU time than FilmCraft and 17x less CPU time than EffectCraft.

<!-- /bench:timeline -->

### Peak memory and CPU time

Each of the two charts shows one export, and its title names it. That export is ProRes 422 HQ while `video-editor` has run it on every machine on this page, because all three editors write it in the same codec. `video-editor` writes ProRes on macOS only. When a machine with another system is on this page, both charts show the 8-bit H.264 export, which every editor runs everywhere. The tables above have the memory and the CPU time of every export.

When two machines count peak memory in different ways, the memory chart gives each machine its own scale and says what each one counts. A bar of one machine then says nothing about a bar of the other.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/chart-competitors-ram-dark.svg">
  <img alt="Bar chart of the peak memory each editor uses while it exports the timeline, for each measured machine. The tables above have the same numbers." src="media/chart-competitors-ram-light.svg" width="640">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/chart-competitors-cpu-dark.svg">
  <img alt="Bar chart of the CPU time each editor spends while it exports the timeline, for each measured machine. The tables above have the same numbers." src="media/chart-competitors-cpu-light.svg" width="640">
</picture>

### ffmpeg alone, as a reference

The script also sends frames of the first clip through `ffmpeg` alone, with no grade and no overlays. The table names the encoder of each row. A row that names the CPU ran on the CPU, because that machine has no hardware encoder for the codec. These rows show how fast `ffmpeg` decodes and encodes one clip when it has nothing else to do. They are not editors, so no ratio uses them.

<!-- bench:reference -->

| Machine | Encoder | Decoded | Frames | fps | Time | Peak memory | CPU time |
|---|---|---|---:|---:|---:|---:|---:|
| Apple M4 | ffmpeg hevc_videotoolbox, 10-bit | on the CPU | 240 | 55.4 | 4.33 s | 999 MB resident | 14.22 s |
| Apple M4 | ffmpeg prores_videotoolbox, HQ | on the CPU | 240 | 105.7 | 2.27 s | 1,040 MB resident | 18.59 s |
| Apple M4 | ffmpeg h264_videotoolbox | on the CPU | 240 | 56.6 | 4.24 s | 939 MB resident | 14.22 s |
| RTX 5070 Ti | ffmpeg hevc_nvenc, 10-bit | on the CPU | 240 | 110.1 | 2.18 s | 2,693 MB committed | 11.75 s |
| RTX 5070 Ti | ffmpeg prores_ks on the CPU, HQ | on the CPU | 240 | 19.2 | 12.51 s | 1,568 MB committed | 157.25 s |
| RTX 5070 Ti | ffmpeg h264_nvenc | on the CPU | 240 | 116.4 | 2.06 s | 2,286 MB committed | 10.22 s |

<!-- /bench:reference -->

## Suite 2: one clip against ffmpeg alone

[`scripts/bench-showcase.mjs`](../scripts/bench-showcase.mjs) exports single clips with `video-editor`. With `--ffmpeg-baseline` it then runs `ffmpeg` alone on the same frames.

- **4K 10-bit graded export.** `video-editor` scales the clip to 3840x2160 at 59.94 fps, applies colour wheels and a vignette, and writes HEVC Main 10 at 0.25 bits per pixel with AAC audio.
- **Optical-flow speed ramp with 180° motion blur.** The clip is 1080x1920 at 59.94 fps. Its speed goes from 1.5x to 0.5x and back to 1.5x, with the in-between frames made by optical flow. A 180° vector motion blur and the colour grade run in the same pass.
- **ffmpeg alone, hardware encoder.** `ffmpeg` decodes the same frames on the CPU, scales them to 3840x2160 on the CPU, and encodes them with the hardware HEVC encoder of the machine, asked for the same bitrate. The table names that encoder: `hevc_videotoolbox` with its default settings on macOS, `hevc_nvenc -preset p4`, its default preset, on Windows. No colour work runs.
- **ffmpeg alone, CPU encoder.** `ffmpeg` does the same with `libx265 -preset medium`. This row runs 3 times at most, because one run takes minutes.

The two `ffmpeg` rows are a reference: the same clip through a tool that many people know. They are not the limit of the hardware, because `ffmpeg` does part of the work on the CPU. So `video-editor` can come out a little ahead of the hardware-encoder row, and a difference of less than 5% reads "level with".

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/chart-export-speed-dark.svg">
  <img alt="Bar chart of frames per second for the graded 4K 10-bit export next to ffmpeg alone on the hardware encoder and ffmpeg alone on the CPU encoder, for each measured machine. The table below has the same numbers." src="media/chart-export-speed-light.svg" width="640">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/chart-effects-dark.svg">
  <img alt="Frames per second for a full export with the optical-flow speed ramp and the 180 degree motion blur, for each measured machine. The table below has the same numbers." src="media/chart-effects-light.svg" width="640">
</picture>

<!-- bench:showcase -->

| Machine | Job | Frames | fps, median (lowest to highest) | Runs | Time | Speed against real time | File |
|---|---|---:|---:|---:|---:|---:|---:|
| Apple M4 | **4K 10-bit graded export**<br>colour wheels, vignette, AAC audio | 600 (10.01 s) | 55.44 (53.90 to 55.54) | 5 | 10.82 s | 0.92x | 149.92 MB |
| Apple M4 | **Optical-flow speed ramp with 180° motion blur**<br>1080x1920 at 59.94 fps, 10-bit HEVC, graded | 300 (5.01 s) | 24.91 (24.72 to 24.94) | 5 | 12.04 s | 0.42x | 19.10 MB |
| Apple M4 | ffmpeg alone, hardware encoder<br>hevc_videotoolbox, no grading, decoded on the CPU | 600 (10.01 s) | 55.97 (55.38 to 56.52) | 5 | 10.72 s |  | 150.26 MB |
| Apple M4 | ffmpeg alone, CPU encoder<br>libx265 medium, no grading, decoded on the CPU | 600 (10.01 s) | 5.92 (5.90 to 5.97) | 3 | 101.29 s |  | 170.05 MB |
| RTX 5070 Ti | **4K 10-bit graded export**<br>colour wheels, vignette, AAC audio | 600 (10.01 s) | 66.53 (66.07 to 66.98) | 5 | 9.02 s | 1.11x | 152.38 MB |
| RTX 5070 Ti | **Optical-flow speed ramp with 180° motion blur**<br>1080x1920 at 59.94 fps, 10-bit HEVC, graded | 300 (5.00 s) | 60.23 (59.59 to 61.83) | 5 | 4.98 s | 1.00x | 14.91 MB |
| RTX 5070 Ti | ffmpeg alone, hardware encoder<br>hevc_nvenc, no grading, decoded on the CPU | 600 (10.01 s) | 65.41 (64.48 to 65.73) | 5 | 9.17 s |  | 154.53 MB |
| RTX 5070 Ti | ffmpeg alone, CPU encoder<br>libx265 medium, no grading, decoded on the CPU | 600 (10.01 s) | 8.02 (7.43 to 8.97) | 3 | 74.77 s |  | 170.01 MB |

**video-editor on Apple M4.** The graded export is level with ffmpeg alone on the hardware encoder and 9.4x as fast as ffmpeg alone on the CPU encoder.

**video-editor on RTX 5070 Ti.** The graded export is level with ffmpeg alone on the hardware encoder and 8.3x as fast as ffmpeg alone on the CPU encoder.

<!-- /bench:showcase -->

## How the numbers are taken

Each cell is the median of the timed runs. The lowest and the highest run stand next to the median where the report has them. The frame rate is the frame count divided by the time.

### The timeline suite

1. **Each export runs in its own process.** No editor starts with the caches of another.
2. **One warmup, then turns.** The script throws away the first run of each editor. In each timed round the editors then run one after another, and the order rotates from round to round: `A, B, C`, then `B, C, A`. So every editor runs under the same background load and drift. The load does not cost each editor the same time: see "An idle machine" under [What was not measured](#what-was-not-measured).
3. **The time is the whole process.** It runs from the start of the process to its exit, so it includes project load, decode, render, encode, and file write.
4. **Memory and CPU time come from the system.** Each system counts them in its own way, and the table under this list says how each machine did. CPU time adds up all cores, so it can be longer than the time on the clock. When a report has no such figure for an editor, the table says "not measured" and the chart leaves the bar out.
5. **The script checks every file.** `ffprobe` must find a 3840x2160 video stream, a frame count within 2 of 540, and an audio stream. The `signalstats` filter of `ffmpeg` then reads the brightness at 1.5 s, 4.5 s, and 7.5 s, one point inside each clip, to prove that the picture is not black. A failed check stops the benchmark.
6. **The bit depth comes from the file, not from the setting.** The tables print the codec, the profile, and the pixel format that `ffprobe` found. When an editor was asked for 10-bit and its file is 8-bit, the table says so, the chart fades the bar, and no ratio counts that row.

<!-- bench:measure -->

| Machine | Timed with | CPU time counts | Peak memory counts |
|---|---|---|---|
| **Apple M4** | `/usr/bin/time -l` | user and system time of the editor process and the children it waited for | maximum resident set size (ru_maxrss) |
| **RTX 5070 Ti** | `scripts/bench-wintime.py (Windows job object)` | TotalUserTime+TotalKernelTime of every process in the job (the whole tree) | PeakJobMemoryUsed: peak private memory committed by the whole tree at one time (commit, not resident set; GPU VRAM is not counted). rootPeakWorkingSetMb is the top process peak working set |

**Peak memory is not counted the same way on these machines.** Apple M4 counts the resident memory of the largest process and RTX 5070 Ti counts the memory committed by the whole process tree. Compare the memory of two editors on one machine, never the memory of one editor on two machines.

<!-- /bench:measure -->

### The one-clip suite

1. **Each `video-editor` job keeps one warm process.** Its warmup and its timed runs share that process, and the time of a run goes from the export call to the finished file. Each `ffmpeg` row times the whole `ffmpeg` process.
2. **One warmup, then the timed runs back to back.** Each job finishes its warmup and its timed runs before the next job starts.
3. **The script checks every file that `video-editor` writes.** `ffprobe` must find HEVC, a 10-bit pixel format, the expected size, the exact frame count, and an AAC stream.
4. **This page shows no memory and no CPU time for this suite.**

## What limits each number

Nobody attached a profiler on either machine. These explanations come from the documentation of each tool, from the CPU time column, and on the RTX 5070 Ti from the GPU load that the report sampled once a second (the `gpu` field of each run in [`docs/bench-data/`](bench-data/)). Read each one as the likely cause, not as a finding.

### On the Apple M4

- **`video-editor` on the timeline.** It decodes with VideoToolbox into GPU textures, composites the grade, the title, the logo, and the dissolves on the GPU in 16-bit float, and hands the frames to the VideoToolbox encoders. The three exports take almost the same time, so the encoder is not the limit. The work that all three share is the limit: three composited layers, and two 4K decodes at once during each dissolve.
- **`video-editor` on one clip.** With one layer and no dissolve, the graded export is level with `ffmpeg` alone on `hevc_videotoolbox`. In suite 1, `ffmpeg` reaches about the same frame rate with that encoder on another clip, and a much higher one with the ProRes encoder. So the HEVC encoder is the likely limit there.
- **FilmCraft.** Its README says that its VideoToolbox HEVC export writes 8-bit only and that its colour grade runs on the CPU. To write 10-bit it uses software encoders. The CPU time column shows the cost.
- **EffectCraft.** Its compositor runs on the GPU, but each of its encoders runs on the CPU. The CPU time column shows the cost.

### On the RTX 5070 Ti

- **`video-editor` on the timeline.** It takes almost the same time as on the Apple M4, and the same time for HEVC as for H.264, although `ffmpeg` alone drives NVENC more than twice as fast on one clip. During these exports the sampled load of the GPU stayed far below full, for 3D work, for the encoder, and for the decoder. The CPU time is close to the time on the clock, so on average little more than one core was busy. So neither the GPU nor the encoder is the limit. That pattern fits a step that runs on one thread, but nobody has profiled it.
- **`video-editor` on one clip.** The graded export is level with `ffmpeg` alone on `hevc_nvenc`. That row is not the limit of NVENC: the samples show the encoder at about a quarter of its load during it, and its CPU time is several times the time on the clock. So `ffmpeg` is most likely held back by the work it does on the CPU: the decode, the crop, and the change of pixel format. The samples of the `video-editor` export show the same picture as on the timeline: a GPU far below full and about one busy core.
- **FilmCraft.** Its hardware exports finish sooner than `video-editor`: H.264 in 8-bit, and the HEVC export that came out 8-bit where 10-bit was asked. Its 10-bit H.264 and its ProRes come from software encoders: the sampled encoder load is zero during them, and the CPU time column shows the cost.
- **EffectCraft.** The sampled encoder load is zero during both of its exports, so both encoders run on the CPU, as on the Apple M4.

## What was not measured

<!-- bench:coverage -->

| Machine | Timeline against other editors | One clip against ffmpeg alone |
|---|---|---|
| Apple M4 | measured | measured |
| RTX 5070 Ti | measured | measured |

<!-- /bench:coverage -->

A machine that reads "not yet" has no number anywhere on this page. The list below names the other gaps.

- **DaVinci Resolve and other editors without a scripted export.** The free edition of DaVinci Resolve keeps external scripting for the paid Studio edition, so the script cannot drive it. A hand-timed export does not compare with a scripted median, so this page has no such row.
- **EffectCraft's 10-bit HEVC on the full timeline.** Its software HEVC Main 10 encoder was too slow to run the timeline five times. The 10-bit delivery table shows the one short test clip that it encoded on the Apple M4. The page that first published that figure printed no number of runs and no range, so this page has neither. The RTX 5070 Ti run did not repeat that test.
- **Picture quality.** The editors did not write the same bitrate: the tables print the bitrate of each file where the report kept it. Nobody computed a quality score such as PSNR, SSIM, or VMAF. So this page says nothing about which file looks better, and a faster export is not a better file.
- **One machine against the other.** The two machines stand side by side, but this page does not rank them. The reports do not show that both read the same files, peak memory is counted in two ways, and the Apple M4 numbers are a copy of an older page. Compare the editors on one machine.
- **GPU memory, power, and heat.** Peak memory counts system memory only, in the way the method section gives for each machine. This page has no figure for GPU memory, power draw, or temperature.
- **Playback and editing.** The scripts time exports only. They say nothing about how the timeline plays or how the interface responds.
- **Longer and heavier work.** The timeline lasts 9 seconds and the clips last 10 and 5 seconds. Nothing here covers a long edit, 8K, HDR, or many tracks.
- **An idle machine.** Neither machine was idle, and the machines section gives the load that each report recorded. The Apple M4 was busy during the timeline suite. On the RTX 5070 Ti, Blender, a TypeScript language server, and a coding agent were open, each at a few percent of the CPU. The editors took turns, so each one met the same load. But a busy CPU costs an export that runs on the CPU more than one that runs on the GPU, so the load may have widened the gap between `video-editor` and the software exports of the other editors. Read those ratios as approximate. Every time can be shorter on an idle machine.
- **Single runs on the Apple M4.** Its numbers were copied from the tables that this page published before the scripts kept their raw reports. The single runs are gone, and so are the ranges of frame rate, memory, and CPU time, and the bitrate of each file.
- **Other systems.** No Linux machine, no Intel Mac, and no AMD or Intel GPU has run the suites.

## Run it yourself

Both scripts load the built engine. Package the standalone app first, or pass `--addon=/path/to/editor_bridge.node`. Each script generates its own 4K test clips, checks every file it writes, and deletes its temporary files.

```sh
node scripts/bench-competitors.mjs --runs=5 --out-json=competitors.json
node scripts/bench-showcase.mjs --runs=5 --ffmpeg-baseline --out-json=showcase.json
```

- To time the other editors, pass `--filmcraft=/path/to/filmcraft-cli` and `--effectcraft=/path/to/effectcraft-cli` to the first script.
- To use your own footage, pass `--media-dir=<folder>` to the first script and `--media=<file>` to the second.

## Add a machine to this page

1. Run both scripts with `--out-json`, as shown above.
2. Import each report under an id for the machine. The ids `macos-m4` and `windows-rtx5070ti` already have a name and a GPU. For another id, add `--label="<name>"` and `--gpu="<GPU>"`.

   ```sh
   node scripts/generate-charts.mjs --import=competitors.json --machine=windows-rtx5070ti
   node scripts/generate-charts.mjs --import=showcase.json --machine=windows-rtx5070ti
   ```

   Each command copies the report to `docs/bench-data/<suite>-<machine>.json` and then writes the charts and the tables again. A report that already sits in that folder under that name needs no import: run `node scripts/generate-charts.mjs` alone.

   A committed report is public. The import takes the folders of your machine and the names of your media files out of it, and the generator stops in every mode while a report in that folder still holds one.
3. Check that nothing on disk differs from the data, then commit the reports, the charts, and the two documents together.

   ```sh
   node scripts/generate-charts.mjs --check
   ```

After any change to a report, run `node scripts/generate-charts.mjs` with no arguments. It rewrites `docs/media/chart-*.svg` and the marked regions of this page and of the [README](../README.md).
