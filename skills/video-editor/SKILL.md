---
name: video-editor
description: Control the local Video Editor natively via its MCP tools, or the same tools as `video-editor` commands in a terminal, on schema 2.1 projects to create projects and import media in the app's library, inspect media, detect music beats, execute typed Rust Session commands (`editor apply` — editorial, 3D, tracking, multicam, audio DSP/plugins, expressions, templates), render PNG frames, export HEVC Main 10 (SDR/HDR), H.264, ProRes 422/4444, WebM VP9 Alpha, DNxHR, AV1, or EXR/PNG sequences, and run allow-listed `editor` CLI utilities (`interchange`, `loudness`, `transcribe`, `captions`, `subtitles`, `template`, `render-queue`, `proxy`, `thumbnail`, `filmstrip`, `scenes`, `waveform`, `frame`).
license: AGPL-3.0-or-later
---

# Video Editor Workflow

Use this skill when installing Video Editor, connecting its local MCP server, inspecting media, detecting music beats, editing schema `2.1` projects, grading footage, checking frames, or exporting video with the `video-editor` MCP server or command. Always check native capabilities before spawning external `ffmpeg`, `ffprobe`, or Python/`librosa` commands.

## Installation & MCP Setup

1. **Download & install** from `https://github.com/matteodante/video-editor/releases/latest`:
   - **macOS (Apple silicon):** download the `.dmg`, mount it, and copy `Video Editor.app` into `/Applications`. The bundle is unsigned; on first launch allow it in System Settings › Privacy & Security › Open Anyway (or let the user click it).
   - **Windows (x64):** download and run `Video-Editor-x64.exe` (installs per-user to `%LOCALAPPDATA%\Programs\Video Editor`; optionally check *Configure MCP & Agent Skill* during install).
2. **Connect MCP + Skill** (works for Claude Code, Claude Desktop, Cursor, and Codex; no separate Node.js install required because the app ships its own Electron Node runtime):
   - **Inside the app (one click):** open **AI Agents › Connect Claude & Cursor (MCP + Skill)**.
   - **macOS command:**
     `ELECTRON_RUN_AS_NODE=1 "/Applications/Video Editor.app/Contents/MacOS/Video Editor" "/Applications/Video Editor.app/Contents/Resources/app/mcp/setup-agent.mjs"`
   - **Windows PowerShell command:**
     `$env:ELECTRON_RUN_AS_NODE="1"; & "$env:LOCALAPPDATA\Programs\Video Editor\Video Editor.exe" "$env:LOCALAPPDATA\Programs\Video Editor\resources\app\mcp\setup-agent.mjs"`
   - **From a source checkout:** `node scripts/setup-agent.mjs` (flags: `--clients=claude-code,claude-desktop,cursor,codex`, `--dry-run`, `--uninstall`).
3. **Or use the command line**, which needs no setup: the `video-editor` command inside the app has the same tools (see [From a terminal](#from-a-terminal)).
   - **macOS:** `/Applications/Video Editor.app/Contents/Resources/app/bin/video-editor`
   - **Windows:** `%LOCALAPPDATA%\Programs\Video Editor\resources\app\bin\video-editor.cmd`
   - The raw `editor` binary is in the same folder. It renders without the app's addon, so prefer the command for `frame` and `export`.
4. **Verify:** restart the AI client so it loads the `video-editor` MCP server, call `catalog` (expect the tools below and non-empty `commands`, `cliSubcommands` and `effects`), and optionally call `probe` on a local media file.

## Available Tools

1. `catalog` — List built-in native capabilities, live Rust `Session` commands with exact `params` schemas (`editor catalog --json` / `COMMAND_CATALOG`), all allow-listed `cli` subcommands (`cliSubcommands`), all built-in GPU & warp effects with param keys/types, layer styles (`dropShadow`, `innerShadow`, `outerGlow`, `innerGlow`, `bevel`, `stroke`), transition presentations, and desktop UI `studio.*` SDK reference methods. Supports `category`, `namespace`, `filter`, `includeSdkMethods`, `includeCommands`, and `includeEffects`. Call this first instead of shelling out to external CLIs.
2. `search` — Search built-in guides, capabilities, Rust `Session` commands (with `params`), `cli` subcommands, GPU & warp effects, transitions, layer styles, and the SDK reference. Pass an empty query `""` to view top guides.
3. `probe` — Inspect video, audio, or image files natively via Rust (`editor probe`): resolution, exact FPS, codecs, duration, sample rate, channels, decode path (and warnings such as SVG `<text>` elements, which are not rendered offline — convert SVG text to paths/outlines before importing). Replaces `ffprobe` / `mediainfo`.
4. `beats` — Find a song's tempo, beats and bars natively (zero Python/`librosa`), as timeline frames, and optionally write sorted/deduplicated `project.timeline.markers` atomically (supporting `baseRevision` and rotating backups).
   - To cut on the music, cut at `barFrames`, where the bars start. `beatFrames` are all the beats.
   - `steady: false` means the song has no fixed tempo. The frames are then the beats and bars heard one by one, unless you pass `bpm`, `firstDownbeat` or `beatsPerBar` to lay down a grid anyway.
   - Which beat starts the bar is a guess when `downbeatConfidence` is under 0.7. Listen, and pass `firstDownbeat` (seconds) if it is another one. Pass `bpm` when the song was heard at half or double speed.
   - `writeMarkers: true` marks every beat, with the bars in another colour; `markAt: "bars"` marks only the bars.
5. `projects`, `create_project`, `import_media` — List the projects of the app's library, create one (`name`, optional `files`, `width`, `height`, `fps`, and `from` to copy a project.json), and link media files to one. What they write shows up in the app: the project on its home page, the files in its media panel. Media files stay where they are. Each answer gives the `projectPath` and the `mediaId`s for `run`.
6. `run` — Execute typed Rust `Session` commands (`command` object or `commands` array) atomically against a `schemaVersion: "2.1"` `project.json` via `editor apply`, with rotating backups under `backups/` and optional `baseRevision` optimistic concurrency (`REVISION_CONFLICT` on stale writes). Supports all `COMMAND_CATALOG` ops:
   - **Timeline, transforms & effects:** `addTrack` (`kind: "audio"` for an audio track, video by default, and `name`), `addLayer`, `insertItems` (strictly insert-only for new items; refuses existing or duplicate IDs), `patchItems` (`{ patchesJson: JSON.stringify([{ id, ...fields, metadataPatch? }]) }` — merges partial field and metadata updates onto existing items without overwriting untouched timing or geometry: `speed`, `fit`, `motionBlur`, `inputColor`, `stabilization`, `shadowRemoval`, `volume`, `audioFadeIn`/`audioFadeOut`, `audioPitchSemitones`/`audioPitchCents`, `audioDucking`, `trackMatte`, `metadataPatch`), `moveItem`, `trimItem`, `splitClip`, `rippleDelete`, `setTransform`, `setCrop`, `setFit` (`"contain"` default letterbox, `"cover"` center-crop to fill box, `"stretch"` fill box — video/image layers in 2D and 3D), `setGuide`, `setBlendMode`, `setMotionBlur`, `setSpeedCurve` (variable speed ramps; auto-mutes embedded audio and recalculates duration), `addTransition`, `setMarkers`, `setTimelineInOut`, `setUiMeta`, `setKeyframe`, `addEffect`, `setItemEffects`, `updateEffectParam` (accepts `number | boolean | string` values for GPU, OpenFX, WASM, and Warp effects), `setEffectEnabled`, `reorderEffects`, `setMaskExpansion`, `setMaskBooleanMode`, `addLayerStyle`, `removeLayerStyle`, `setTimeRemap`, and `setProjectMetadata` (canvas, fps, background, master bus, `workingFormat`: `float16`/`float32`, and `colorManagement`: OpenColorIO `{config, workingSpace, display, view, hdrView}` or `null`).
   - **3D Compositor & Particles:** `setLayer3d`, `setTransform3d`, `addCamera`, `updateCamera`, `addNull3d`, `addLight3d`, `updateLight3d`, `removeLight3d`, `setExtrusion`, `addGltfModel`, `setScene3dSettings` (composition-wide `scene3d` options such as `linearShading: true`), `setMaterial3d` (per-layer `material3d` on flat 3D layers: `acceptsLights`, `castsShadows`, `receivesShadows`, `shadowStrength`, `metallic`, `roughness`, `reflection` with Schlick Fresnel) (plus 3D GPU particles via `patchItems` with `metadataPatch: { particleSystem: ... }`).
   - **Tracking (2D, Planar, Mask, 3D Camera):** `applyPointTrack`, `applyPlanarTrack`, `applyMaskTrack`, `applyCameraSolve`.
   - **Multicam:** `createMulticamSequence`, `switchMulticamAngle`, `flattenMulticam`.
   - **Text Animators, Expressions & Templates:** `addTextAnimator`, `removeTextAnimator`, `setTextAnimators`, `setTextPath`, `setPropertyExpression`, `setExpressionControl` / `removeExpressionControl`, `setCompositionControls`, `setCompositionControlOverride`, `importTemplatePackage`. Text and subtitle items default to `textPadding: 16` (16 px inner padding on every side; pass `textPadding: 0` via `insertItems` or `patchItems` for flush box edges).
   - **Audio Mixer, DSP & Plugins:** `addAudioBus`, `updateMixerStrip`, `setAudioSend`, `setAutomation`, `recordAutomation`, `mapClipChannels`, `setStripDsp`, `updateStripDsp`, `bypassStripDsp`, `reorderStripDsp`, `normalizeStripLoudness`, `addAudioPlugin`, `removeAudioPlugin`, `bypassAudioPlugin`, `setAudioPluginParam`, `reorderAudioPlugins`.
   - **Editorial & Text-Based Cuts:** `insertEdit`, `overwriteEdit`, `rippleTrim`, `rollTrim`, `slipTrim`, `slideTrim`, `deleteSourceRanges` (cut source-time ranges such as transcript sentences or pauses from a clip and its synced sound, rippling `rippleTrackIds`).
   - Also supports `inspect: true`, `dryRun: true`, and `summary: true` (`--summary` on the CLI), which returns a compact summary (`commandsApplied`, capped `changedItemIds`, `changedItemCount`, `changedItemIdsTruncated`, `revision`, `warnings`) instead of full `delta`/`deltas` payloads on large batches.
7. `frame` — Render any 0-based `frame` index natively via the Rust GPU engine and inspect the returned PNG before exporting. Set `full: true` to save a full-resolution PNG beside the project, or `outPath` to choose the file. It fails when a `shadowRemoval` piece it needs is missing.
8. `export` — Hardware/native-encode the full timeline or a `[from, to)` range: video codecs `hevc` / `hevc_main10` (10-bit P010 + optional HDR PQ/HLG), `h264`, `prores422` / `prores_422`, `prores422hq` / `prores_422_hq`, `prores_4444` (10-bit 4:4:4:4 alpha, macOS), `webm_vp9_alpha`, `dnxhr_hq` / `dnxhr_hqx` / `dnxhr_444`, `av1` (NVENC/SVT-AV1), and RGBA image sequences `exr_16f` / `exr_32f` / `png_8` / `png_16`; alpha modes `none` / `straight` / `premultiplied`; audio `aac`, `pcm_s16le`, `pcm_s24le`, `opus`, `none`.
9. `cli` — Invoke any allow-listed native `editor` CLI subcommand declared in `editor catalog --json` (`cliSubcommands`: `interchange`, `loudness`, `transcribe`, `captions`, `subtitles`, `template`, `render-queue`, `proxy`, `thumbnail`, `filmstrip`, `scenes`, `waveform`, `frame`) directly over MCP (`{ subcommand, args: [...] }`, zero shell interpolation). Dedicated tools (`run`, `frame`, `export`, `probe`, `beats`, `catalog`) remain preferred for their respective workflows.

## From a terminal

`video-editor <command> [arguments]` runs the tool of that name and prints the same answer as the MCP call. `--help` lists the commands and `<command> --help` its arguments. The exit code is 0 when done, 1 when the tool refused or failed, 2 for wrong arguments.

- Arguments are the tool's input names in kebab case (`--project-path`, `--no-include-sdk-methods`). Common ones also work by position.
- Objects and lists are JSON, `@file.json`, or `-` for stdin.
- `frame` prints the path of the PNG. `export` reports progress on stderr.
- Native subcommands work without `cli` in front (`video-editor loudness song.wav`).

```sh
video-editor create-project "Beach" shot1.mp4 shot2.mp4 song.wav
video-editor run <projectPath> --commands @edits.json --summary
video-editor frame <projectPath> 120 --out-path still.png
video-editor export <projectPath> beach.mp4 --codec hevc_main10
```

## Native CLI (`editor apply`, `editor catalog`, `editor interchange`)

- `editor catalog --json` — Dump the authoritative `COMMAND_CATALOG` (`schemaVersion: "2.1"`, `commands: [...]` with `params`, `effects`, `layerStyles`, `transitions`).
- `editor apply <project.json> --command <json | @file | -> [--base-revision <n>] [--out <path>] [--in-place] [--summary]` — Execute a single `Command` JSON object or a batch JSON array through `editor_core::session::Session`, rejecting stale `--base-revision` values with a structured `revisionConflict` error and writing atomically. Pass `--summary` to emit a short summary (`commandsApplied`, capped `changedItemIds`, `revision`, `warnings`) instead of full `deltas`.
- `editor interchange export <project.json> --out <file.otio|.fcpxml|.edl|.aaf>` and `editor interchange import <file.otio|.fcpxml|.edl|.aaf|.json> --out <project.json>` — Pure-Rust OTIO, FCPXML 1.10, CMX 3600 EDL, audio-stem AAF, and AE ExtendScript JSON exchange.
- `editor loudness <file>` — Measure integrated LUFS and true peak (ITU-R BS.1770) on any audio or video file.
- `editor render-queue ...` — Inspect or run persistent native render queue jobs.
- `editor template <project.json> --composition <id> [--name <name>] --out <file.json>` — Export a Motion Graphics Template package for `importTemplatePackage`.
- Transcription and captions: `editor transcribe <media> --models <dir> --runtime <onnxruntime library> --out <transcript.json>` transcribes locally with Whisper base files that are already installed (it downloads nothing); `editor captions <project.json> --media-id <id> --transcript <transcript.json> --out <file.srt|.vtt|.ass>` writes that transcript as the cut timeline plays it; `editor subtitles <in> --out <out>` converts between SRT, WebVTT and ASS. Cut transcript sentences or pauses with `run` and `deleteSourceRanges`.

## Editorial edits

Six commands make the classic editing moves, each as one undo step. A rejected command leaves the project unchanged. Top-level fields are snake_case (camelCase aliases work); fields inside `source` and `linked_edits` are camelCase.

- **Units**: `record_in`, `record_out` and the `delta` of ripple, roll and slide are timeline frames at the composition fps. `source.sourceIn` and `source.sourceOut` are source frames at `source.sourceFps` (the composition fps when absent). Every `out` is exclusive. `slipTrim.delta` counts source frames of `item_id`. `media_durations` maps a media id to its length in source frames.
- **`insertEdit` / `overwriteEdit`**: `{ op, source: { mediaId, kind: "video" | "audio" | "image" | "lottie", sourceIn?, sourceOut?, sourceFps?, sourceDuration?, sourceSize?: [w, h], hasAudio? }, record_in?, record_out?, fit?: "trim" | "fitToFill", video_track_id?, video_item_id?, audio_track_id?, audio_item_id?, new_tracks?: [{ id, order, kind?, name? }], sync_locked_track_ids? (insert only), locked_track_ids?, split_ids?: { cutItemId: rightHalfId }, linked_group_id?, split_group_ids?: { cutGroupId: newGroupId } }`.
  - Set at least three of `sourceIn`, `sourceOut`, `record_in` and `record_out`. The fourth is derived: from `sourceIn`, `sourceOut` and `record_out` the edit is backtimed; from `sourceOut`, `record_in` and `record_out` the source in point is backtimed.
  - A source range at another rate lasts `round(sourceFrames x compositionFps / sourceFps)` timeline frames, at least one.
  - With all four points and ranges of different length, pass `fit`: `trim` keeps `sourceIn` and the record range; `fitToFill` changes the clip speed (0.1 to 16) so the source range fills the record range. Equal lengths and images use the record range.
  - Insert splits whatever crosses `record_in` on each target track and on each unlocked sync-locked track, then pushes later items right. Overwrite removes, trims or splits what lies under the record range on the target tracks only.
  - A video source with an audio target makes a video item with muted embedded audio plus an audio item. Give each new item an id (`video_item_id`, `audio_item_id`). Right halves of cut items take the ids in `split_ids`; otherwise they get `<id>-r`, `<id>-r2`, and so on.
  - `linked_group_id` links the new video and audio items. It needs both targets and a group no item uses yet.
  - A `lottie` source makes a Lottie item that lasts as long as the marked range and plays the whole animation from its first frame, looping, at the `fitToFill` speed when one applies. It needs `sourceDuration` (the animation's frames at `sourceFps`, which is also the animation's frame rate; the composition fps when absent).
- **`rippleTrim`**: `{ op, item_id, edge: "start" | "end", delta, linked_item_ids?, sync_locked_track_ids?, locked_track_ids?, split_ids?, split_group_ids?, media_durations? }`. Moves one edge and shifts later items on the item's track and on its linked partners' tracks. A start trim keeps the clip's position and advances its source. Unlocked sync-locked tracks gain or lose the same range at the moved edge (the clip's start for a start trim), so they stay in sync.
- **`rollTrim`**: `{ op, left_item_id, right_item_id, delta, linked_edits?: [{ leftItemId, rightItemId }], locked_track_ids?, media_durations? }`. Moves the cut between two adjacent clips on one track, or between two clips a transition overlaps; nothing else moves.
- **`slipTrim`**: `{ op, item_id, delta, linked_item_ids?, locked_track_ids?, media_durations? }`. Moves the source window of a video, audio or composition clip (through its composition); position and length stay.
- **`slideTrim`**: `{ op, item_id, delta, linked_item_ids?, locked_track_ids?, media_durations?, origin_ids?: { itemId: originId } }`. Moves the clip; its adjacent neighbours (or the gap beside it) absorb the move.
  - When the slid clip and both neighbours are pieces of one take, the slid clip and its linked items also slip by the move (in source frames, within their media), so the picture runs on across both cuts. Pieces of one take have the same `originId` (or none), track, media and speed, meet on the timeline, and show source windows that meet within half a frame. `origin_ids` overrides the stored origins.
  - The slide stops where a transition of the slid clips or their neighbours would no longer fit its clips (it needs the media past the cut and must stay a frame shorter than both clips) and where a neighbour's keyframe would leave its clip or enter a transition. A transition that does not fit before the slide rejects it.
- **What follows an edit**: keyframes count from an item's start, so when an edit trims or reveals the head of an item they move with its content; a right half gets a copy of the cut item's keyframes. A composition clip's `sourceStart` advances through its composition, and subtitle cues are cut, moved or dropped at the trimmed edges. A clip with a `speedCurve` keeps showing the same source frame at every frame it keeps: a trim or cut cuts the curve, an extension continues it at the speed of the moved edge, and a curve left at one speed becomes a plain `speed`. A reversed audio item plays its window from the top down, so a start trim changes the top and an end trim moves `sourceStart`. Reversed video clips are not supported.
- **Transitions after an edit**: a transition at the end of a cut item moves to the right half. When an edit removes a clip, its transition moves to the clip that now meets the other clip (a video, image or composition). A transition between clips that meet is shortened to the media they have past the cut: `sourceStart` before the right clip, and `sourceDuration` minus `sourceEnd` after the left one, at the clip's `speed`, split by its `alignment`. A video missing `sourceEnd` or `sourceDuration` counts as having no media after it, so set both on a clip that carries a transition. A transition longer than the overlap under it is shortened, and one that is not at least a frame shorter than both clips is shortened to fit. A transition its clips can no longer hold is removed, and the command's delta (its entry in `deltas` for a `commands` array) lists it in `transitionBreakages`, for example `[{ "transitionId": "t", "reason": "clip_deleted", "message": "Transition removed: clip deleted", "affectedClipIds": ["b"] }]`. The possible `reason` values are `clip_deleted`, `not_adjacent`, `invalid_type`, `insufficient_handle` and `invalid_duration`. The field is absent when nothing was removed and on undo.
- **Link groups**. The project keeps `linkedGroupId` on layers and audio items. For insert, overwrite and ripple, `split_group_ids` maps a cut group to the group its right halves share. A group left out of the map gets unlinked right halves. Without the map, two or more right halves of one group share `<group>-r` (`-r2`, and so on, when taken), and a lone right half is unlinked. A new group must not be in use already.
- **Trim partners**. For ripple, roll, slip and slide, set `linked_selection: false` for a solo edit. By default an empty or omitted `linked_item_ids` (`linked_edits` for roll) follows stored links. A nonempty list selects specific partners. Ripple still propagates to sync-locked tracks. Linked items must sit on different tracks for ripple, roll and slide.
- **Locks and limits**. The session enforces stored track locks and any additional `locked_track_ids`. An edit on a locked track is rejected. Locked sync tracks are skipped. Deltas clamp to the media, to a one-frame minimum and to neighbouring clips. A delta that clamps to zero is rejected. Audio items do not store their media length, so pass `media_durations` to clamp them.

```json
{ "op": "insertEdit", "source": { "mediaId": "m1", "kind": "video", "sourceIn": 120, "sourceOut": 240, "sourceFps": 24, "hasAudio": true }, "record_in": 300, "video_track_id": "v1", "video_item_id": "clip-v", "audio_track_id": "a1", "audio_item_id": "clip-a", "sync_locked_track_ids": ["v2"] }
```

## Standard Editing Loop

1. **Discover first**: Call `catalog` or `search` before invoking any external media/audio CLI.
2. **Inspect media & project state**: For a new edit call `create_project` with the media files. Call `probe` (and `beats` for music tracks) on source files. On a long take call `cli` with `scenes` first: it says where the dead time, the hard cuts and the best-moving stretches are. Then call `run` with `{ inspect: true }` to inspect `revision`, tracks, clip IDs, frame rates, and durations.
3. **Apply clean batch edits**: Group typed Rust `Command`s (`addLayer`, `setTransform`, `addEffect`, `setKeyframe`, `setSpeedCurve`, `setMotionBlur`, `patchItems` for partial item fields such as `inputColor`, `stabilization`, `audioPitchSemitones`/`audioPitchCents`, `audioDucking`, `trackMatte`, or `metadataPatch`) into a `run` call with `commands: [...]`, `baseRevision`, `summary: true` on large batches, and a clear `label`.
4. **Verify visually**: Call `frame` on modified timestamps to confirm framing, color, text legibility, motion blur, and transitions.
5. **Render master**: Call `export` (`hevc` for 10-bit hardware output or `prores422hq` for finishing). Never invoke external `ffmpeg` transcodes when `export` handles the timeline directly.

## Rules

- Schema `2.1` only: `schemaVersion` must be `"2.1"` (legacy v15 files are rejected without migration).
- Zero `node:vm` or JS script evaluation: all mutations run through native Rust `Session` commands (`editor apply`).
- Keep edits reversible: never overwrite source media files on disk.
- Expressions use After Effects syntax (`wiggle(2, 10)`, `loopOut("pingpong")`, `thisComp.layer("Title").sourceRectAtTime()`, `effect("Accent")("Color")`); positions are in pixels from the composition's top-left and opacity in percent, as in After Effects. A template is a composition whose `setCompositionControls` promotes text strings, colours and Expression Controls; each composition layer of it sets its own values with `setCompositionControlOverride`.
- Confirm frame rates and resolutions (`project.metadata`) before adding overlays or positioning text. Text items default to `textPadding: 16` (16 px on each side; set `textPadding: 0` for flush edges). `fontWeight` accepts `normal`, `medium`, `semibold`, `bold` or CSS numeric weights `100`–`900` (`400`→`normal`, `500`→`medium`, `600`→`semibold`, `700`→`bold`; `100`–`300` map to `normal` (400) and `800`–`900` to `bold` (700) with a project warning, saved as the canonical name).
- If `projectPath` is not set via `EDITOR_PROJECT`, pass `projectPath` explicitly to `beats`, `import_media`, `run`, `frame`, and `export`.
