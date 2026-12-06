---
name: video-editor
description: Control the local Video Editor natively via 7 English-only MCP tools (catalog, search, probe, beats, run, frame, export) to inspect media, detect music beats, edit multi-track timelines, apply Optical Flow, RSMB vector motion blur, GPU effects and keyframes, render PNG frames, and export 10-bit HEVC, ProRes 422 HQ, or H.264 masters.
license: AGPL-3.0-or-later
---

# Video Editor MCP Workflow

Use this skill when inspecting media, detecting music beats, editing projects, grading footage, checking frames, or exporting video with the `video-editor` MCP server. Always check native capabilities before spawning external `ffmpeg`, `ffprobe`, or Python/`librosa` commands.

## Available MCP Tools

1. `catalog` — List built-in native capabilities and `studio.*` SDK methods with optional `category`, `namespace`, and `filter` parameters. Call this first instead of shelling out to external CLIs.
2. `search` — Search built-in guides, synonyms (`twixtor`, `rsmb`, `beat`, `gyroflow`, etc.), and the SDK reference. Pass an empty query `""` to view top guides.
3. `probe` — Inspect video, audio, or image files natively via Rust (`editor probe`): resolution, exact FPS, codecs, duration, sample rate, channels, decode path. Replaces `ffprobe` / `mediainfo`.
4. `beats` — Detect music beats natively (low-band onset detector via native Rust audio decode, zero Python/`librosa`), estimate BPM, map beat timestamps to timeline frames, and optionally write sorted/deduplicated `project.timeline.markers`.
5. `run` — Execute an atomic `(project, studio) => ...` script against `project.json` with rotating backups. Exposes `studio.project`, `studio.tracks`, `studio.clips` (including `setMotionBlur`, `setSpeed`, `setSpeedCurve`, `setStabilization`, `setInputColor`), `studio.effects`, `studio.markers`, and `studio.keyframes`. Use `label` to name each edit step.
6. `frame` — Render any 0-based `frame` index natively via the Rust GPU engine and inspect the returned PNG before exporting. Set `full: true` to save a full-resolution PNG beside the project.
7. `export` — Hardware-encode the full timeline or a `[from, to)` range (`hevc` Main 10 P010, `h264`, `prores422`, `prores422hq`; audio `aac`, `pcm_s16le`, `pcm_s24le`, `none`).

## Standard Editing Loop

1. **Discover first**: Call `catalog` or `search` before invoking any external media/audio CLI.
2. **Inspect media & project state**: Call `probe` (and `beats` for music tracks) on source files, and call `run` with a read-only script to inspect tracks, clip IDs, frame rates, and durations.
3. **Apply clean batch edits**: Group cuts, retiming (`setSpeedCurve` + `setMotionBlur`), GPU effects (`studio.effects.add`), markers (`studio.markers.add`), and keyframes (`studio.keyframes.add`) into a `run` call with a clear `label`.
4. **Verify visually**: Call `frame` on modified timestamps to confirm framing, color, text legibility, motion blur, and transitions.
5. **Render master**: Call `export` (`hevc` for 10-bit hardware output or `prores422hq` for finishing). Never invoke external `ffmpeg` transcodes when `export` handles the timeline directly.

## Rules

- Keep edits reversible: never overwrite source media files on disk.
- Confirm frame rates and resolutions (`project.metadata`) before adding overlays or positioning text.
- If `projectPath` is not set via `EDITOR_PROJECT`, pass `projectPath` explicitly to `beats`, `run`, `frame`, and `export`.
