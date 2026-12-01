# Editor verification map

Maintained index for verifying user-facing behavior of the standalone MIT Editor. Read this index first, run `verify-editor.sh doctor`, then run the feature recipe you need.

## Baseline preconditions

- Work from `/Volumes/UGREEN-SSD/Projects/editor`.
- Set `RUN_ID=<unique>` so scratch data in `/tmp/editor-verify-$RUN_ID` does not collide.
- Built artifacts exist (`target/debug/editor` or `target/release/editor`, `vendor/ffmpeg/macos-arm64/lib`, and `desktop/apps/standalone/dist/editor_bridge.node`).
- Run `verify-editor.sh doctor` before any drive command and require exit code 0.

## Driving conventions

- Run every action through `.agents/skills/verify-editor/scripts/verify-editor.sh`.
- Capture logs and rendered outputs under `/tmp/editor-verify-evidence-$RUN_ID/`.
- Run `cleanup` at the end; confirm evidence files still exist after cleanup.

## Feature entry contract

Each feature file uses one intro paragraph followed by `Sub-features`, `How to get to it (user POV)`, `Driving it with verify-editor.sh`, and `Gotchas`.

## Features

- [Render and export](./render-and-export.md) covers GPU frame rendering, `speedCurve` + `motionBlur` retiming, and hardware H.264 export.
- [MCP stdio session](./mcp-stdio-session.md) covers JSON-RPC `initialize`, `search`, `run`, `frame`, and `export` over stdio.
- [Standalone desktop build](./standalone-desktop-build.md) covers addon compilation, Vite UI bundle, Electron main bundle, and CI checks.
