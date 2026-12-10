---
name: video-editor
description: Control the local Video Editor natively via 7 English-only MCP tools (catalog, search, probe, beats, run, frame, export) on schema 2.1 projects to inspect media, detect music beats, execute typed Rust Session commands (`editor apply`), render PNG frames, and export 10-bit HEVC, ProRes 422 HQ, or H.264 masters.
license: AGPL-3.0-or-later
---

# Video Editor MCP Workflow

Use this skill when inspecting media, detecting music beats, editing schema `2.1` projects, grading footage, checking frames, or exporting video with the `video-editor` MCP server or `editor` CLI. Always check native capabilities before spawning external `ffmpeg`, `ffprobe`, or Python/`librosa` commands.

## Available MCP Tools

1. `catalog` — List built-in native capabilities, live Rust `Session` commands (`editor catalog --json` / `COMMAND_CATALOG`), and `studio.*` SDK reference methods with optional `category`, `namespace`, and `filter` parameters. Call this first instead of shelling out to external CLIs.
2. `search` — Search built-in guides, synonyms (`twixtor`, `rsmb`, `beat`, `gyroflow`, etc.), and the SDK reference. Pass an empty query `""` to view top guides.
3. `probe` — Inspect video, audio, or image files natively via Rust (`editor probe`): resolution, exact FPS, codecs, duration, sample rate, channels, decode path. Replaces `ffprobe` / `mediainfo`.
4. `beats` — Detect music beats natively (low-band onset detector via native Rust audio decode, zero Python/`librosa`), estimate BPM, map beat timestamps to timeline frames, and optionally write sorted/deduplicated `project.timeline.markers` atomically through `editor apply` (supporting `baseRevision` and rotating backups).
5. `run` — Execute typed Rust `Session` commands (`command` object or `commands` array) atomically against a `schemaVersion: "2.1"` `project.json` via `editor apply`, with rotating backups under `backups/` and optional `baseRevision` optimistic concurrency (`REVISION_CONFLICT` on stale writes). Supports all `COMMAND_CATALOG` ops (`addTrack`, `addLayer`, `moveItem`, `trimItem`, `splitClip`, `rippleDelete`, `setTransform`, `setCrop`, `setGuide`, `setBlendMode`, `addTransition`, `setKeyframe`, `addEffect`, `updateEffectParam`, `setProjectMetadata` (canvas, fps, background, master bus and the `workingFormat`, `float16` or `float32`), `applyJsonPatch`, the track mixer's `addAudioBus`, `updateMixerStrip`, `setAudioSend`, `setAutomation`, `recordAutomation` and `mapClipChannels`, After Effects expressions with `setPropertyExpression`, Expression Controls with `setExpressionControl` / `removeExpressionControl`, and Motion Graphics Templates with `setCompositionControls`, `setCompositionControlOverride` and `importTemplatePackage`, the text-based edit `deleteSourceRanges` (cut source-time ranges such as transcript sentences or pauses from a clip and its synced sound, rippling each of their tracks and the tracks named in `rippleTrackIds`), etc.) plus `inspect: true` and `dryRun: true`.
6. `frame` — Render any 0-based `frame` index natively via the Rust GPU engine and inspect the returned PNG before exporting. Set `full: true` to save a full-resolution PNG beside the project.
7. `export` — Hardware-encode the full timeline or a `[from, to)` range (`hevc` Main 10 P010, `h264`, `prores422`, `prores422hq`; audio `aac`, `pcm_s16le`, `pcm_s24le`, `none`).

## Native CLI (`editor apply` & `editor catalog`)

- `editor catalog --json` — Dump the authoritative `COMMAND_CATALOG` (`schemaVersion: "2.1"`, `commands: [...]`).
- `editor apply <project.json> --command <json | @file | -> [--base-revision <n>] [--out <path>] [--in-place]` — Execute a single `Command` JSON object or a batch JSON array through `editor_core::session::Session`, rejecting stale `--base-revision` values with a structured `revisionConflict` error and writing atomically.

## Standard Editing Loop

1. **Discover first**: Call `catalog` or `search` before invoking any external media/audio CLI.
2. **Inspect media & project state**: Call `probe` (and `beats` for music tracks) on source files, and call `run` with `{ inspect: true }` to inspect `revision`, tracks, clip IDs, frame rates, and durations.
3. **Apply clean batch edits**: Group typed Rust `Command`s (`addLayer`, `setTransform`, `addEffect`, `setKeyframe`, `applyJsonPatch` for `speedCurve` / `motionBlur` / `stabilization` / `inputColor`) into a `run` call with `commands: [...]`, `baseRevision`, and a clear `label`.
4. **Verify visually**: Call `frame` on modified timestamps to confirm framing, color, text legibility, motion blur, and transitions.
5. **Render master**: Call `export` (`hevc` for 10-bit hardware output or `prores422hq` for finishing). Never invoke external `ffmpeg` transcodes when `export` handles the timeline directly.

## Rules

- Schema `2.1` only: `schemaVersion` must be `"2.1"` (legacy v15 files are rejected without migration).
- Zero `node:vm` or JS script evaluation: all mutations run through native Rust `Session` commands (`editor apply`).
- Keep edits reversible: never overwrite source media files on disk.
- Expressions use After Effects syntax (`wiggle(2, 10)`, `loopOut("pingpong")`, `thisComp.layer("Title").sourceRectAtTime()`, `effect("Accent")("Color")`); positions are in pixels from the composition's top-left and opacity in percent, as in After Effects. A template is a composition whose `setCompositionControls` promotes text strings, colours and Expression Controls; each composition layer of it sets its own values with `setCompositionControlOverride`.
- Confirm frame rates and resolutions (`project.metadata`) before adding overlays or positioning text.
- If `projectPath` is not set via `EDITOR_PROJECT`, pass `projectPath` explicitly to `beats`, `run`, `frame`, and `export`.
