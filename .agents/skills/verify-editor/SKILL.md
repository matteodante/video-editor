---
name: verify-editor
description: "Drive the standalone Video Editor (AGPL-3.0-or-later / Commercial: Rust CLI, Metal/DX12 GPU render & export, stdio MCP server, and Electron bridge) end to end and capture inspectable evidence. Use when verifying rendering, speedCurve/motionBlur retiming, MCP tool calls, exports, or Electron standalone packaging in Video Editor."
---

# Verify Editor

Use this skill to verify the real standalone Video Editor (`editor` CLI, MCP stdio server, and Electron native addon) without touching unrelated user projects, and capture inspectable evidence that survives cleanup.

## Surfaces

- **Headless engine CLI (`target/{debug,release}/editor`):** frame rendering, timeline project `render`, multi-codec `export`, probing, thumbnails, filmstrips, and waveforms using Metal (macOS) or DX12 (Windows) + bundled LGPL FFmpeg.
- **Zero-Chromium MCP stdio server (`desktop/packages/mcp-server/src/index.mjs`):** `initialize` and every tool of `src/tools.mjs` over stdio JSON-RPC, and the same tools as commands (`src/cli.mjs`), backed by the native Rust engine.
- **Standalone Electron desktop app (`desktop/apps/standalone`):** React + WebGPU compositor UI talking to `dist/editor_bridge.node` via `@editor/electron-main` (100% offline, zero telemetry). Run `npm --prefix desktop run test:e2e` (`desktop/scripts/run-e2e.mjs`, sharing CDP helpers in `e2e-cdp-utils.mjs` and `e2e-parity-helpers.mjs`) for the full hidden CDP suite covering smoke/editing, compose/keyframes, editorial core (`e2e-editorial-core.mjs`: disable clip, atomic comp FPS rescale, reload-in-comp), timeline/media/export UX (`e2e-timeline-ux.mjs`), effects/mixer/controls parity (`e2e-effects-mixer-parity.mjs`), UI polish/thumbnails/cover (`e2e-ui-polish.mjs`), 3D/lights/glTF/particles/trackers (`e2e-3d-parity.mjs`), CLI/library/beats/export profiles (`e2e-cli-library-beats.mjs`), and agent-project handoff (`e2e-agent-project.mjs`).

## Launch

Run `verify-editor.sh` from the repository root with an explicit `RUN_ID` (default `verify-1`) so concurrent checks isolate their scratch files in `/tmp/editor-verify-$RUN_ID`:

```bash
RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh doctor
RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh drive-render
RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh drive-mcp
RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh cleanup
```

Build missing binaries first via `cargo build -p editor-cli` for the CLI and `npm --prefix desktop/apps/standalone run build` for the addon.

## Doctor

Read-only environment check that verifies:

1. `target/release/editor` or `target/debug/editor` exists and is executable.
2. Bundled FFmpeg libraries exist at `vendor/ffmpeg/macos-arm64/lib` (or `vendor/ffmpeg/windows-x86_64/bin` / `vendor/ffmpeg/linux-x64/lib`).
3. Native addon `desktop/apps/standalone/dist/editor_bridge.node` exists.
4. Prints git `HEAD`, binary paths, and `editor probe` output on `crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4`.

Exits non-zero if any required artifact is missing or `probe` fails.

## Drive

- **`drive-render`**: generates a disposable project JSON in `/tmp/editor-verify-$RUN_ID/` referencing the tiny repo fixture clip (`testsrc2-256x144-30fps.mp4`) with `speedCurve` + `motionBlur`, runs `editor render --frame 6` and `editor export --codec h264 --audio-codec none`, runs `ffprobe` on the output MP4, and writes logs and artifacts to `/tmp/editor-verify-evidence-$RUN_ID/render/`.
- **`drive-mcp`**: executes `npm --prefix desktop/packages/mcp-server test`, saving full stdout, stderr, and exit code into `/tmp/editor-verify-evidence-$RUN_ID/mcp/mcp-test.log`.
- **Cross-GPU golden visual regression (`14/14` Metal + DX12 suite)**: Run `cargo test -p editor-engine --test visual_regression -- --test-threads=1` to validate all 14 golden frames (`SSIM 1.0` against per-backend Metal or DX12 baselines; writes diff PNGs on mismatch).
- **Targeted desktop CDP live checks (`desktop/scripts/`)**: Run focused Electron CDP probes against the standalone app when touching those subsystems:
  - `node desktop/scripts/live-layer-styles.mjs`
  - `node desktop/scripts/live-templates.mjs`
  - `node desktop/scripts/live-hdr.mjs`
  - `node desktop/scripts/live-analysis.mjs`
  - `node desktop/scripts/live-masks.mjs`
  - `node desktop/scripts/editorial-live.mjs`
  - `node desktop/scripts/live-transcript.mjs`
  - `node desktop/scripts/media-viewer-perf.mjs`

## Evidence

All durable proof artifacts live in `/tmp/editor-verify-evidence-$RUN_ID/`:

- `/tmp/editor-verify-evidence-$RUN_ID/render/frame-006.png` — rendered frame PNG (inspect visually).
- `/tmp/editor-verify-evidence-$RUN_ID/render/out.mp4` + `ffprobe.txt` — exported H.264 stream metadata and frame count.
- `/tmp/editor-verify-evidence-$RUN_ID/render/render.log` — exact CLI commands, stdout/stderr, and exit codes.
- `/tmp/editor-verify-evidence-$RUN_ID/mcp/mcp-test.log` — full MCP stdio integration run output.

Cleanup removes only `/tmp/editor-verify-$RUN_ID` scratch state and never deletes `/tmp/editor-verify-evidence-$RUN_ID`.

## Cleanup

```bash
RUN_ID=verify-1 .agents/skills/verify-editor/scripts/verify-editor.sh cleanup
```

Removes temporary project files and scratch folders in `/tmp/editor-verify-$RUN_ID` while preserving `/tmp/editor-verify-evidence-$RUN_ID`. Never kills unrelated processes by name.

## Helpers

- [scripts/verify-editor.sh](./scripts/verify-editor.sh) — executable bash driver implementing `doctor`, `drive-render`, `drive-mcp`, and `cleanup`.
- [features/README.md](./features/README.md) — maintained user-facing verification feature map.
