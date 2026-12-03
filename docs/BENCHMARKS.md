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
| 10-bit delivery file | Apple M4 | 11.6 s | 782 MB | 3.2x faster than FilmCraft (H.264 High 10). |
| 10-bit master | Apple M4 | 12.0 s | 872 MB | 2.5x faster than FilmCraft and 4.0x faster than EffectCraft. |
| 8-bit delivery file | Apple M4 | 11.5 s | 795 MB | 1.1x slower than FilmCraft and 3.6x faster than EffectCraft. |

<!-- /bench:glance -->

A ratio compares `video-editor` with one other editor that wrote a file of the same bit depth. A difference of less than 5% reads "level with".

## The machines

<!-- bench:machines -->

| Machine | CPU | GPU | Memory | System | Suites run | Where the numbers come from |
|---|---|---|---:|---|---|---|
| **Apple M4** | Apple M4, 10 logical cores | Apple M4 integrated GPU | 16 GB | macOS (darwin 27.2.0, arm64) | timeline against other editors<br>one clip against the encoder | copied from the tables published earlier (the raw report was not kept) |

- **Apple M4, timeline suite:** 1 warmup and 5 timed runs of each export, against FilmCraft 0.21 and EffectCraft 0.26. Load average 10.05 7.87 6.15 before and 8.72 10.48 10.14 after.
- **Apple M4, one-clip suite:** real footage, 3840x2880 hevc `yuv420p10le` at 59.94 fps. Load average 2.26 2.20 2.32 at the start.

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
| 10-bit delivery file | `hevc_main10` | `--format hevc`, and the `H.264 High 10 Master` preset | `--format hevc --profile main10`, on a short test clip only |
| 10-bit master | `prores_422_hq` | the `Apple ProRes 422 HQ` preset | `--format prores --prores hq` |
| 8-bit delivery file | `h264` | the `High Quality 2160p 4K` preset | `--format h264` |

<!-- bench:timeline -->

### 10-bit delivery file (HEVC or H.264, 60 Mbps, AAC audio)

| Machine | Export | File written (ffprobe) | Time, median (lowest to highest) | fps | Peak memory | CPU time |
|---|---|---|---:|---:|---:|---:|
| Apple M4 | **video-editor, HEVC Main 10** | hevc Main 10, `yuv420p10le` | 11.61 s (11.51 s to 11.61 s) | 46.5 | 782 MB | 5.22 s |
| Apple M4 | FilmCraft 0.21, HEVC hardware | hevc Main, `yuv420p` **(8-bit)** | 10.35 s (10.23 s to 10.40 s) | 52.2 | 3,859 MB | 20.93 s |
| Apple M4 | FilmCraft 0.21, H.264 High 10 | h264 High 10, `yuv420p10le` | 37.23 s (37.13 s to 37.79 s) | 14.5 | 4,033 MB | 282.22 s |
| Apple M4 | EffectCraft 0.26, HEVC Main 10 software | hevc Main 10, `yuv420p10le` | timeline not timed: 80.59 s for a 60-frame test clip | 0.74 | 6,876 MB | 103.49 s |

**video-editor on Apple M4.** It finishes 3.2x faster than FilmCraft (H.264 High 10). It uses 5.2x less memory than FilmCraft (H.264 High 10). It uses 54x less CPU time than FilmCraft (H.264 High 10). FilmCraft 0.21 (HEVC hardware) finished sooner, but its file is 8-bit, so these ratios leave it out.

### 10-bit master (ProRes 422 HQ, PCM audio)

| Machine | Export | File written (ffprobe) | Time, median (lowest to highest) | fps | Peak memory | CPU time |
|---|---|---|---:|---:|---:|---:|
| Apple M4 | **video-editor, ProRes 422 HQ** | prores HQ, `yuv422p10le` | 11.98 s (11.90 s to 12.26 s) | 45.1 | 872 MB | 6.66 s |
| Apple M4 | FilmCraft 0.21, ProRes 422 HQ | prores HQ, `yuv422p10le` | 30.32 s (29.98 s to 30.39 s) | 17.8 | 3,569 MB | 250.65 s |
| Apple M4 | EffectCraft 0.26, ProRes 422 HQ | prores HQ, `yuv422p10le` | 47.96 s (47.64 s to 48.99 s) | 11.3 | 6,838 MB | 382.08 s |

**video-editor on Apple M4.** It finishes 2.5x faster than FilmCraft and 4.0x faster than EffectCraft. It uses 4.1x less memory than FilmCraft and 7.8x less memory than EffectCraft. It uses 38x less CPU time than FilmCraft and 57x less CPU time than EffectCraft.

### 8-bit delivery file (H.264 High, 60 Mbps, AAC audio)

| Machine | Export | File written (ffprobe) | Time, median (lowest to highest) | fps | Peak memory | CPU time |
|---|---|---|---:|---:|---:|---:|
| Apple M4 | **video-editor, H.264 High** | h264 High, `yuv420p` | 11.48 s (11.40 s to 11.50 s) | 47.0 | 795 MB | 5.26 s |
| Apple M4 | FilmCraft 0.21, H.264 hardware | h264 High, `yuv420p` | 10.13 s (10.02 s to 10.27 s) | 53.3 | 3,804 MB | 20.92 s |
| Apple M4 | EffectCraft 0.26, H.264 software | h264 High, `yuv420p` | 41.04 s (40.85 s to 41.20 s) | 13.2 | 6,454 MB | 274.03 s |

**video-editor on Apple M4.** It finishes 1.1x slower than FilmCraft and 3.6x faster than EffectCraft. It uses 4.8x less memory than FilmCraft and 8.1x less memory than EffectCraft. It uses 4.0x less CPU time than FilmCraft and 52x less CPU time than EffectCraft.

<!-- /bench:timeline -->

### Peak memory and CPU time

Each of the two charts shows one export, and its title names it. That export is ProRes 422 HQ while `video-editor` has run it on every machine on this page, because all three editors write it in the same codec. `video-editor` writes ProRes on macOS only. When a machine with another system is on this page, both charts show the 8-bit H.264 export, which every editor runs everywhere. The tables above have the memory and the CPU time of every export.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/chart-competitors-ram-dark.svg">
  <img alt="Bar chart of the peak memory each editor uses while it exports the timeline, for each measured machine. The tables above have the same numbers." src="media/chart-competitors-ram-light.svg" width="640">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/chart-competitors-cpu-dark.svg">
  <img alt="Bar chart of the CPU time each editor spends while it exports the timeline, for each measured machine. The tables above have the same numbers." src="media/chart-competitors-cpu-light.svg" width="640">
</picture>

### The encoder alone, as a reference

The script also sends frames of the first clip through `ffmpeg` alone, with no grade and no overlays. The table names the encoder of each row. These rows show how fast an encoder runs when it has nothing else to do. They are not editors, so no ratio uses them.

<!-- bench:reference -->

| Machine | Encoder | Frames | fps | Time | Peak memory | CPU time |
|---|---|---:|---:|---:|---:|---:|
| Apple M4 | ffmpeg hevc_videotoolbox, 10-bit | 240 | 55.4 | 4.33 s | 999 MB | 14.22 s |
| Apple M4 | ffmpeg prores_videotoolbox, HQ | 240 | 105.7 | 2.27 s | 1,040 MB | 18.59 s |
| Apple M4 | ffmpeg h264_videotoolbox | 240 | 56.6 | 4.24 s | 939 MB | 14.22 s |

<!-- /bench:reference -->

## Suite 2: one clip against the encoder alone

[`scripts/bench-showcase.mjs`](../scripts/bench-showcase.mjs) exports single clips with `video-editor`. With `--ffmpeg-baseline` it then runs `ffmpeg` alone on the same frames.

- **4K 10-bit graded export.** `video-editor` scales the clip to 3840x2160 at 59.94 fps, applies colour wheels and a vignette, and writes HEVC Main 10 at 0.25 bits per pixel with AAC audio.
- **Optical-flow speed ramp with 180° motion blur.** The clip is 1080x1920 at 59.94 fps. Its speed goes from 1.5x to 0.5x and back to 1.5x, with the in-between frames made by optical flow. A 180° vector motion blur and the colour grade run in the same pass.
- **Hardware encoder alone.** `ffmpeg` scales the same frames to 3840x2160 and encodes them with the hardware HEVC encoder of the machine at the same bitrate. The table names that encoder. No colour work runs.
- **CPU encoder alone.** `ffmpeg` does the same with `libx265 -preset medium`. This row runs 3 times at most, because one run takes minutes.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/chart-export-speed-dark.svg">
  <img alt="Bar chart of frames per second for the graded 4K 10-bit export next to the hardware encoder alone and the CPU encoder alone, for each measured machine. The table below has the same numbers." src="media/chart-export-speed-light.svg" width="640">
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
| Apple M4 | Hardware encoder alone<br>ffmpeg hevc_videotoolbox, no grading | 600 (10.01 s) | 55.97 (55.38 to 56.52) | 5 | 10.72 s |  | 150.26 MB |
| Apple M4 | CPU encoder alone<br>ffmpeg libx265 medium, no grading | 600 (10.01 s) | 5.92 (5.90 to 5.97) | 3 | 101.29 s |  | 170.05 MB |

**video-editor on Apple M4.** The graded export runs at 99% of the hardware encoder's own speed and 9.4x the CPU encoder.

<!-- /bench:showcase -->

## How the numbers are taken

Each cell is the median of the timed runs. The lowest and the highest run stand next to the median where the report has them. The frame rate is the frame count divided by the time.

### The timeline suite

1. **Each export runs in its own process.** No editor starts with the caches of another.
2. **One warmup, then turns.** The script throws away the first run of each editor. In each timed round the editors then run one after another, and the order rotates from round to round: `A, B, C`, then `B, C, A`. Background load and drift reach every editor equally.
3. **The time is the whole process.** It runs from the start of the process to its exit, so it includes project load, decode, render, encode, and file write.
4. **Memory and CPU time come from the system.** Each system counts them in its own way, and the table under this list says how each machine did. CPU time adds up all cores, so it can be longer than the time on the clock. When a report has no such figure for an editor, the table says "not measured" and the chart leaves the bar out.
5. **The script checks every file.** `ffprobe` must find a 3840x2160 video stream, a frame count within 2 of 540, and an audio stream. The `signalstats` filter of `ffmpeg` then reads the brightness at 1.5 s, 4.5 s, and 7.5 s, one point inside each clip, to prove that the picture is not black. A failed check stops the benchmark.
6. **The bit depth comes from the file, not from the setting.** The tables print the codec, the profile, and the pixel format that `ffprobe` found. When an editor was asked for 10-bit and its file is 8-bit, the table says so, the chart fades the bar, and no ratio counts that row.

<!-- bench:measure -->

| Machine | Timed with | CPU time counts | Peak memory counts |
|---|---|---|---|
| **Apple M4** | `/usr/bin/time -l` | user and system time of the editor process and the children it waited for | maximum resident set size (ru_maxrss) |

<!-- /bench:measure -->

### The one-clip suite

1. **Each `video-editor` job keeps one warm process.** Its warmup and its timed runs share that process, and the time of a run goes from the export call to the finished file. Each `ffmpeg` row times the whole `ffmpeg` process.
2. **One warmup, then the timed runs back to back.** Each job finishes its warmup and its timed runs before the next job starts.
3. **The script checks every file that `video-editor` writes.** `ffprobe` must find HEVC, a 10-bit pixel format, the expected size, the exact frame count, and an AAC stream.
4. **This page shows no memory and no CPU time for this suite.**

## What limits each number on the Apple M4

These explanations come from the documentation of each tool and from the CPU time column. Nobody attached a profiler, so read each one as the likely cause.

- **`video-editor` on the timeline.** It decodes with VideoToolbox into GPU textures, composites the grade, the title, the logo, and the dissolves on the GPU in 16-bit float, and hands the frames to the VideoToolbox encoders. The three exports take almost the same time, so the encoder is not the limit. The work that all three share is the limit: three composited layers, and two 4K decodes at once during each dissolve.
- **`video-editor` on one clip.** With one layer and no dissolve, the graded export runs at almost the speed of the hardware encoder alone. The hardware encoder is the limit there.
- **FilmCraft.** Its README says that its VideoToolbox HEVC export writes 8-bit only and that its colour grade runs on the CPU. To write 10-bit it uses software encoders. The CPU time column shows the cost.
- **EffectCraft.** Its compositor runs on the GPU, but each of its encoders runs on the CPU. The CPU time column shows the cost.

## What was not measured

<!-- bench:coverage -->

| Machine | Timeline against other editors | One clip against the encoder |
|---|---|---|
| Apple M4 | measured | measured |
| RTX 5070 Ti | not yet | not yet |

<!-- /bench:coverage -->

A machine that reads "not yet" has no number anywhere on this page. The list below names the other gaps.

- **DaVinci Resolve and other editors without a scripted export.** The free edition of DaVinci Resolve keeps external scripting for the paid Studio edition, so the script cannot drive it. A hand-timed export does not compare with a scripted median, so this page has no such row.
- **EffectCraft's 10-bit HEVC on the full timeline.** Its software HEVC Main 10 encoder was too slow to run the timeline five times. The 10-bit delivery table shows the one short test clip that it encoded. That clip ran once, so it has no range.
- **Picture quality.** The delivery exports ask every editor for the same bitrate, but nobody computed a quality score such as PSNR, SSIM, or VMAF. Two encoders can produce different pictures at the same bitrate.
- **GPU memory, power, and heat.** Peak memory counts system memory only, in the way the method section gives for each machine. This page has no figure for GPU memory, power draw, or temperature.
- **Playback and editing.** The scripts time exports only. They say nothing about how the timeline plays or how the interface responds.
- **Longer and heavier work.** The timeline lasts 9 seconds and the clips last 10 and 5 seconds. Nothing here covers a long edit, 8K, HDR, or many tracks.
- **An idle machine.** The machines section gives the load average of each suite where the report has one. The Apple M4 was busy during the timeline suite. The editors took turns under that load, so the ratios stand, but the times can be shorter on an idle machine.
- **Single runs on the Apple M4.** Its numbers were copied from the tables that this page published before the scripts kept their raw reports. The single runs are gone, and so are the ranges of frame rate, memory, and CPU time.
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
3. Check that nothing on disk differs from the data, then commit the reports, the charts, and the two documents together.

   ```sh
   node scripts/generate-charts.mjs --check
   ```

After any change to a report, run `node scripts/generate-charts.mjs` with no arguments. It rewrites `docs/media/chart-*.svg` and the marked regions of this page and of the [README](../README.md).
