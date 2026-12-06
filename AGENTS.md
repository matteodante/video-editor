# Video Editor Core (`video-editor/`)

Core native desktop video editor (`AGPL-3.0-or-later` / Commercial, mirrored at `https://github.com/matteodante/video-editor` via `git subtree`). Strictly brand-agnostic and local-first (`CLAUDE.md` imports this via `@AGENTS.md`).

## Layout

| Folder | What |
|---|---|
| `crates/` | Rust engine & workspace (`editor-types`, `editor-core`, `editor-media`, `editor-text`, `editor-lottie`, `editor-gpu`, `editor-engine`, `editor-bridge`, `editor-cli`, `editor-addon`, `editor-ffmpeg-sys`) |
| `desktop/packages/editor-ui/` | React + TypeScript editor UI, Zustand stores, undo/redo, 10-locale i18n, and quarantined `_legacy/` |
| `desktop/packages/electron-main/` | Electron shell (`SurfaceTable`, isolated `utilityProcess` engine host) |
| `desktop/packages/mcp-server/` | English-only 7-tool MCP stdio server (`catalog`, `search`, `probe`, `beats`, `run`, `frame`, `export`) |
| `desktop/apps/standalone/` | Standalone Video Editor desktop app & Mac/Windows packagers |
| `scripts/` | Vendored LGPL FFmpeg builders (`build-ffmpeg-shared.sh`, `build-ffmpeg-shared-win.sh`), `fetch-dxc.sh`, benchmarks |
| `xtask/` | Standalone workspace checks & privacy/boundary scanner |
| `skills/video-editor/` | Agent workflow skill for controlling Video Editor over MCP |

## Architectural boundaries (enforced by CI & `cargo xtask check-boundaries`)

- **Shell isolation**: UI communicates with the OS and engine only through `HostBridge`. Only `<VideoViewport/>` touches shared frames; presentation sits behind `FramePresenter`.
- **Process isolation**: Rust engine executes in an isolated Electron `utilityProcess`. Electron's main process holds only `SurfaceTable` (no wgpu or FFmpeg in main).
- **Zero host branding & zero private paths**: never add host-app brand names, private URLs, usernames, disk paths, or test clip names anywhere inside `video-editor/` (outside explicit IPC/legal allowlists). Host branding, extensions, and custom MCP guides plug in via `EditorExtensions` and `EDITOR_MCP_*` environment variables.
- **Origins manifest**: record every new source directory or file in `ORIGINS.md` (`v2`, `0.1.11`, or `freecut`).
- **Legacy ratchet**: retire files from `desktop/packages/editor-ui/src/_legacy/` over time; never increase active `_legacy/` imports (`desktop/scripts/check-boundaries.mjs`).

## UI, Keyframes & MCP conventions

- **16-bit half-float GPU pipeline**: `editor-gpu` (`Rgba16Float` effects, transitions, optical flow, vector motion blur, text/shapes/masks, compositor). Keep TS math (`keyframes-store.ts`, easing, affine masks) in exact parity with Rust `editor-core`.
- **10-language UI i18n**: every user-visible `t(...)` key lives in all 10 locale partials under `desktop/packages/editor-ui/src/i18n/locales/partials/<lang>/` (`en`, `it`, `es`, `fr`, `de`, `pt-BR`, `tr`, `ja`, `ko`, `zh`).
- **Hotkeys registry**: every action added to `config/hotkeys.ts` must also be registered in `hotkey-editor-sections.ts` and all 10 `partials/<lang>/projects.json` files (conflict lookup crashes on missing entries).
- **MCP server**: keep schemas, guides, capabilities, and tests **strictly English-only**. Native audio/video decode (`decodeAudioMono16k` / `editor audio-pcm`), `probe`, `frame`, and `export` must use the Rust engine cleanly — never spawn external `ffmpeg`, `ffprobe`, or `librosa`.

## Repo skills

- `.agents/skills/editor-feature/SKILL.md` — feature, Rust/GPU shader, UI, i18n, hotkey, and MCP workflow
- `.agents/skills/editor-debug/SKILL.md` — GPU/shader, playback, memory, audio, and crash diagnosis loop
- `.agents/skills/verify-editor/SKILL.md` — standalone CLI, MCP stdio server, and Electron bridge end-to-end verification
- `skills/video-editor/SKILL.md` — agent workflow for driving Video Editor over the 7-tool MCP stdio server

## Verification commands

Run from the monorepo root (or standalone repo root):

```sh
cargo xtask verify                                      # fmt, clippy -D warnings, cargo test, check-boundaries, TS check, Vitest, UI boundaries
npm --prefix video-editor/desktop run check             # TypeScript check + Vitest + UI boundaries
node --test video-editor/desktop/packages/mcp-server/src/mcp-server.test.mjs video-editor/desktop/packages/mcp-server/test/mcp-server.test.mjs
```

- Rebuild vendored LGPL FFmpeg libs via `sh video-editor/scripts/build-ffmpeg-shared.sh` (macOS) or `build-ffmpeg-shared-win.sh` + `fetch-dxc.sh` (Windows). Keep every file's original line endings (`.gitattributes` uses `* -text`).
