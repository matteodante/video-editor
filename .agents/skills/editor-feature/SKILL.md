---
name: editor-feature
description: End-to-end workflow for adding or changing Video Editor features, Rust/WGSL shaders, React UI controls, i18n, hotkeys, or MCP tools while enforcing architectural, origin, and parity invariants.
---

# Editor Feature Workflow

Use this skill for changes across Rust crates, WGSL shaders, React UI (`editor-ui`), Electron shell, or `mcp-server`.

## Steps

1. **Scope and callers first**: Restate the goal and smallest change (`Subtract Before You Add`). Read `AGENTS.md` (and `video-editor/AGENTS.md` in the monorepo) plus all callers before designing.
2. **Choose execution shape**: Edit directly for tight changes. Use isolated git worktrees or `/swarm` only when file ownership across slices is strictly disjoint.
3. **Hold repository invariants while editing**:
   - **Zero host branding or private strings**: Never put host-app names, private paths, usernames, or clip names anywhere inside `video-editor/`. Host branding and extra guides plug in through `EditorExtensions` and `EDITOR_MCP_*`.
   - **Origins & shell isolation**: Record new source paths/dirs in `ORIGINS.md` (`v2`, `0.1.11`, or `freecut`). Keep OS/engine calls behind `HostBridge`, `<VideoViewport/>`, and `FramePresenter`; never add new `_legacy/` imports.
   - **Rust <-> TS parity**: Keep `editor-core/src/project/items.rs` schemas, `keyframes-store.ts` easing math, and affine mask transforms aligned with Rust.
   - **10-locale UI i18n**: Add every new `t(...)` key to all 10 `partials/<lang>/*.json` files (`en`, `it`, `es`, `fr`, `de`, `pt-BR`, `tr`, `ja`, `ko`, `zh`) in the same commit.
   - **Hotkeys**: Register every new key from `config/hotkeys.ts` in `hotkey-editor-sections.ts` and all 10 `partials/<lang>/projects.json` files.
   - **MCP server**: Keep schemas, guides, capabilities, and tests strictly English-only. Decode audio/video/frames natively via Rust (`decodeAudioMono16k` / `editor audio-pcm`, `probe`, `frame`, `export`); never spawn external `ffmpeg`, `ffprobe`, or `librosa`.
4. **Verify before reporting**:
   - Run `cargo xtask verify` (wrap in `./scripts/heavy.sh -- ...` on 16 GB macOS).
   - Run `node --test video-editor/desktop/packages/mcp-server/src/mcp-server.test.mjs video-editor/desktop/packages/mcp-server/test/mcp-server.test.mjs` (or from `video-editor/`) when touching MCP.
   - Run real UI/GPU verification on packaged builds when changing render shaders or editor interactions.
   - Stage explicit file paths only (`git diff --cached --name-status`) and preserve original line endings.
