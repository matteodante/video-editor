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
5. `run` — Execute typed Rust `Session` commands (`command` object or `commands` array) atomically against a `schemaVersion: "2.1"` `project.json` via `editor apply`, with rotating backups under `backups/` and optional `baseRevision` optimistic concurrency (`REVISION_CONFLICT` on stale writes). Supports all `COMMAND_CATALOG` ops (`addTrack`, `addLayer`, `moveItem`, `trimItem`, `splitClip`, `rippleDelete`, `setTransform`, `setCrop`, `setGuide`, `setBlendMode`, `addTransition`, `setKeyframe`, `addEffect`, `updateEffectParam`, `setProjectMetadata` (canvas, fps, background, master bus and the `workingFormat`, `float16` or `float32`), `applyJsonPatch`, the track mixer's `addAudioBus`, `updateMixerStrip`, `setAudioSend`, `setAutomation`, `recordAutomation` and `mapClipChannels`, the editorial `insertEdit`, `overwriteEdit`, `rippleTrim`, `rollTrim`, `slipTrim`, `slideTrim`, After Effects expressions with `setPropertyExpression`, Expression Controls with `setExpressionControl` / `removeExpressionControl`, and Motion Graphics Templates with `setCompositionControls`, `setCompositionControlOverride` and `importTemplatePackage`, etc.) plus `inspect: true` and `dryRun: true`.
6. `frame` — Render any 0-based `frame` index natively via the Rust GPU engine and inspect the returned PNG before exporting. Set `full: true` to save a full-resolution PNG beside the project.
7. `export` — Hardware-encode the full timeline or a `[from, to)` range (`hevc` Main 10 P010, `h264`, `prores422`, `prores422hq`; audio `aac`, `pcm_s16le`, `pcm_s24le`, `none`).

## Native CLI (`editor apply` & `editor catalog`)

- `editor catalog --json` — Dump the authoritative `COMMAND_CATALOG` (`schemaVersion: "2.1"`, `commands: [...]`).
- `editor apply <project.json> --command <json | @file | -> [--base-revision <n>] [--out <path>] [--in-place]` — Execute a single `Command` JSON object or a batch JSON array through `editor_core::session::Session`, rejecting stale `--base-revision` values with a structured `revisionConflict` error and writing atomically.

## Editorial edits

Six commands make the classic editing moves, each as one undo step. A rejected command leaves the project unchanged. Top-level fields are snake_case (camelCase aliases work); fields inside `source` and `linked_edits` are camelCase.

- **Units**: `record_in`, `record_out` and the `delta` of ripple, roll and slide are timeline frames at the composition fps. `source.sourceIn` and `source.sourceOut` are source frames at `source.sourceFps` (the composition fps when absent). Every `out` is exclusive. `slipTrim.delta` counts source frames of `item_id`. `media_durations` maps a media id to its length in source frames.
- **`insertEdit` / `overwriteEdit`**: `{ op, source: { mediaId, kind: "video" | "audio" | "image" | "lottie", sourceIn?, sourceOut?, sourceFps?, sourceDuration?, sourceSize?: [w, h], hasAudio? }, record_in?, record_out?, fit?: "trim" | "fitToFill", video_track_id?, video_item_id?, audio_track_id?, audio_item_id?, sync_locked_track_ids? (insert only), locked_track_ids?, split_ids?: { cutItemId: rightHalfId }, linked_group_id?, split_group_ids?: { cutGroupId: newGroupId } }`.
  - Set at least three of `sourceIn`, `sourceOut`, `record_in` and `record_out`. The fourth is derived: from `sourceIn`, `sourceOut` and `record_out` the edit is backtimed; from `sourceOut`, `record_in` and `record_out` the source in point is backtimed.
  - A source range at another rate lasts `round(sourceFrames x compositionFps / sourceFps)` timeline frames, at least one.
  - With all four points and ranges of different length, pass `fit`: `trim` keeps `sourceIn` and the record range; `fitToFill` changes the clip speed (0.1 to 16) so the source range fills the record range. Equal lengths and images use the record range.
  - Insert splits whatever crosses `record_in` on each target track and on each unlocked sync-locked track, then pushes later items right. Overwrite removes, trims or splits what lies under the record range on the target tracks only.
  - A video source with an audio target makes a video item with muted embedded audio plus an audio item. Give each new item an id (`video_item_id`, `audio_item_id`). Right halves of cut items take the ids in `split_ids`; otherwise they get `<id>-r`, `<id>-r2`, and so on.
  - `linked_group_id` puts the new audio item in that link group. It needs both targets and a group no item uses yet.
  - A `lottie` source makes a Lottie item that lasts as long as the marked range and plays the whole animation from its first frame, looping, at the `fitToFill` speed when one applies. It needs `sourceDuration` (the animation's frames at `sourceFps`, which is also the animation's frame rate; the composition fps when absent).
- **`rippleTrim`**: `{ op, item_id, edge: "start" | "end", delta, linked_item_ids?, sync_locked_track_ids?, locked_track_ids?, split_ids?, split_group_ids?, media_durations? }`. Moves one edge and shifts later items on the item's track and on its linked partners' tracks. A start trim keeps the clip's position and advances its source. Unlocked sync-locked tracks gain or lose the same range at the moved edge (the clip's start for a start trim), so they stay in sync.
- **`rollTrim`**: `{ op, left_item_id, right_item_id, delta, linked_edits?: [{ leftItemId, rightItemId }], locked_track_ids?, media_durations? }`. Moves the cut between two adjacent clips on one track, or between two clips a transition overlaps; nothing else moves.
- **`slipTrim`**: `{ op, item_id, delta, linked_item_ids?, locked_track_ids?, media_durations? }`. Moves the source window of a video, audio or composition clip (through its composition); position and length stay.
- **`slideTrim`**: `{ op, item_id, delta, linked_item_ids?, locked_track_ids?, media_durations?, origin_ids?: { itemId: originId } }`. Moves the clip; its adjacent neighbours (or the gap beside it) absorb the move.
  - When the slid clip and both neighbours are pieces of one take, the slid clip and its linked items also slip by the move (in source frames, within their media), so the picture runs on across both cuts. Pieces of one take have the same `origin_ids` entry (or none), track, media and speed, meet on the timeline, and show source windows that meet within half a frame. `origin_ids` gives the `originId` of the slid clips and their neighbours, which the project does not store.
  - The slide stops where a transition of the slid clips or their neighbours would no longer fit its clips (it needs the media past the cut and must stay a frame shorter than both clips) and where a neighbour's keyframe would leave its clip or enter a transition. A transition that does not fit before the slide rejects it.
- **What follows an edit**: keyframes count from an item's start, so when an edit trims or reveals the head of an item they move with its content; a right half gets a copy of the cut item's keyframes. A composition clip's `sourceStart` advances through its composition, and subtitle cues are cut, moved or dropped at the trimmed edges. A clip with a `speedCurve` keeps showing the same source frame at every frame it keeps: a trim or cut cuts the curve, an extension continues it at the speed of the moved edge, and a curve left at one speed becomes a plain `speed`. A reversed audio item plays its window from the top down, so a start trim changes the top and an end trim moves `sourceStart`. Reversed video clips are not supported.
- **Transitions after an edit**: a transition at the end of a cut item moves to the right half. When an edit removes a clip, its transition moves to the clip that now meets the other clip (a video, image or composition). A transition between clips that meet is shortened to the media they have past the cut: `sourceStart` before the right clip, and `sourceDuration` minus `sourceEnd` after the left one, at the clip's `speed`, split by its `alignment`. A video missing `sourceEnd` or `sourceDuration` counts as having no media after it, so set both on a clip that carries a transition. A transition longer than the overlap under it is shortened, and one that is not at least a frame shorter than both clips is shortened to fit. A transition its clips can no longer hold is removed, and the command's delta (its entry in `deltas` for a `commands` array) lists it in `transitionBreakages`, for example `[{ "transitionId": "t", "reason": "clip_deleted", "message": "Transition removed: clip deleted", "affectedClipIds": ["b"] }]`. The possible `reason` values are `clip_deleted`, `not_adjacent`, `invalid_type`, `insufficient_handle` and `invalid_duration`. The field is absent when nothing was removed and on undo.
- **Link groups**: the engine keeps `linkedGroupId` on audio items and composition clips only. On other items it is editor display data, which `run` keeps for items the file already has but cannot set on new ones. When an edit cuts a linked item, the left half keeps its group and the right half leaves it. `split_group_ids` maps a cut group to the group its right halves share; a group the map leaves out ends up with unlinked right halves. Without `split_group_ids`, two or more right halves of one group share `<group>-r` (`-r2`, and so on, when taken), and a lone right half is unlinked. A new group must not be in use already.
- **Locks and partners are arguments**: the project stores track locks and sync locks as display data only, and no command follows link groups by itself, so pass locks and partners (`linked_item_ids`, `linked_edits`) with each command. An edit on a locked track is rejected; locked sync tracks are skipped. Linked items must sit on different tracks, except for slip. Deltas clamp to the media, to a one-frame minimum and to neighbouring clips; a delta that clamps to zero is rejected. Audio items do not store their media length, so pass `media_durations` to clamp them.

```json
{ "op": "insertEdit", "source": { "mediaId": "m1", "kind": "video", "sourceIn": 120, "sourceOut": 240, "sourceFps": 24, "hasAudio": true }, "record_in": 300, "video_track_id": "v1", "video_item_id": "clip-v", "audio_track_id": "a1", "audio_item_id": "clip-a", "sync_locked_track_ids": ["v2"] }
```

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
