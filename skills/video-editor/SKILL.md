---
name: video-editor
description: Control the local Video Editor natively via MCP tools (search, run, frame, export) to inspect projects, edit multi-track timelines, apply GPU color grades, render preview frames, and export 10-bit HEVC, ProRes 422 HQ, or H.264 masters.
license: AGPL-3.0-or-later
---

# Video Editor MCP Workflow

Use this skill when editing projects, grading footage, checking frames, or exporting video with the `video-editor` MCP server.

## Available MCP Tools

1. `search` — Look up built-in CLI/export guides and the editor's scripting reference (`studio.clips.*`, `studio.effects.*`). Note that `search` indexes both the MCP guides and the full in-app UI SDK reference, whereas headless `run` exposes `studio.project`, `studio.tracks`, and `studio.clips`.
2. `run` — Execute an atomic script against `project.json` (signature `(project, studio) => ...` with `studio.project`, `studio.tracks`, and `studio.clips`) with automatic rotating backup. Use `label` to name each edit step.
3. `frame` — Render any 0-based `frame` index natively via the Rust GPU engine and inspect the returned PNG before exporting. Set `full: true` to save a full-resolution PNG beside the project.
4. `export` — Hardware-encode the full timeline or a `[from, to)` range (`hevc` 10-bit, `h264`, `prores422`, `prores422hq`; audio `aac`, `pcm_s16le`, `pcm_s24le`, `none`).

## Standard Editing Loop

1. **Discover first**: Call `search` if you need exact `studio.*` method signatures or effect parameter keys.
2. **Inspect project state**: Call `run` with a read-only script to list tracks, clip IDs, frame rates, and durations before changing anything.
3. **Apply clean batch edits**: Group related cuts, speed changes, transitions, titles, and GPU color adjustments into one `run` call with a clear `label`.
4. **Verify visually**: Call `frame` on modified timestamps to confirm framing, color, text legibility, and transitions.
5. **Render master**: Call `export` (`hevc` for fast 10-bit hardware output or `prores422hq` for finishing). Do not spawn external `ffmpeg` transcodes when `export` handles the timeline directly.

## Rules

- Keep edits reversible: never overwrite source media files on disk.
- Confirm frame rates and resolutions (`project.metadata`) before adding overlays or positioning text.
- If `projectPath` is not set via `EDITOR_PROJECT`, pass `projectPath` explicitly to `run`, `frame`, and `export`.
