# Video Editor (`AGENTS.md`)

`AGPL-3.0-or-later` / Commercial. Run commands here.

## Layout

- `crates/`: [Rust workspace](docs/ARCHITECTURE.md)
- `desktop/packages/editor-ui/`: React + TypeScript UI (thin projection over Rust `Session`), Zustand view stores, 10-locale i18n
- `desktop/packages/electron-main/`: Electron shell (`SurfaceTable`, isolated `utilityProcess` engine host, optional `operation-policy.ts`, `ai-host.ts`)
- `desktop/packages/mcp-server/`: `src/tools.mjs` serves MCP stdio and the `video-editor` CLI (English only)
- `desktop/apps/standalone/`: Standalone desktop app shell and packagers
- `scripts/`: Vendored LGPL FFmpeg (`build-ffmpeg-shared*.sh`), static OpenColorIO (`build-ocio-static*.sh`), ONNX Runtime (`fetch-onnxruntime.sh`), beat model (`fetch-beat-model.sh`), `fetch-dxc.sh`, verification scripts, benchmarks
- `xtask/`: Workspace checks (`cargo xtask verify`, `cargo xtask check-boundaries`)
- `.agents/skills/verify-editor/SKILL.md`: End-to-end verification
- `skills/video-editor/SKILL.md`: External user-facing MCP skill

## Non-negotiable invariants

- **Shell & process isolation** (`check-boundaries`): UI reaches OS/engine only through `HostBridge`. Only `<VideoViewport/>` and `src/viewport/` touch shared frames; presentation sits behind `FramePresenter`. Rust runs in an isolated Electron `utilityProcess`; main holds only `SurfaceTable` (zero `wgpu`/FFmpeg in main).
- **Color & working format**:
  - Default `float16` (`Rgba16Float`) keeps display-referred sRGB with SDR `[0, 1]` clamps and must stay bit-identical.
  - `float32` (`Rgba32Float`, gated on `FLOAT32_FILTERABLE`) compiles `// float32:` shader variants (`editor-gpu/src/working.rs`) lifting SDR clamps above `1.0` without changing transfer functions. No pass requires `FLOAT32_BLENDABLE`.
  - PQ/HLG streams without colour management tone-map to SDR through BT.2390 (`editor-gpu/src/hdr.rs`, 203 cd/m²) in a separate shader variant.
  - Engine-owned `workingFormat` and `colorManagement` (changed only via `setProjectMetadata`; document patches keep the engine's copy) switch compositing to scene-linear via baked 3D LUTs (`editor-engine/src/color_kit.rs`). Absent, nothing is baked and frames stay byte-identical.
  - Picked parameters handed to the GPU enter the working space on CPU through `ColorKit::picked`.
  - With colour management and an HDR view, `hdr: true` opens an `Rgba16Float` ring presenting PQ codes as extended-range sRGB (`Presentation::Pq`, macOS EDR / Windows scRGB); media viewers use BT.2390.
- **Rust <-> TS parity**: Keep `crates/editor-core/src/project/io` aligned with `desktop/packages/editor-ui/src/types/timeline.ts`. Rust `editor-core/src/keyframes.rs` is the sole authoritative keyframe evaluator; UI holds only projection and bezier handles. Keep affine mask transforms aligned across Rust and TS.
- **Neutrality & origins**: Never add host-app brand names, private paths, or personal identifiers inside `video-editor/`. Register every new source file or directory in `ORIGINS.md` (including files split out of `v2` modules under `desktop/packages/editor-ui/src/`, which otherwise inherit `freecut` by longest prefix). Never recreate `_legacy/` (`LEGACY_FILE_CAP = 0`).
- **10-locale i18n & hotkeys**: Add every new `t(...)` key across all 10 `desktop/packages/editor-ui/src/i18n/locales/partials/<lang>/` locales in the same commit, and register every new hotkey in `config/hotkeys.ts`, `hotkey-editor-sections.ts`, and all 10 `partials/*/projects.json` files.
- **One engine, two hands**: whatever an agent does with a `Command`, a person does comfortably in the interface through the same `Command`. Edit rules (what gets a key, how a camera orbits) live once, in Rust, and live previews send the command that will be stored (`document.previewCommand`). A new `Command` or field ships with its control: `desktop/scripts/agent-parity.mjs` enforces `NO_CONTROL_CAP = 0`.
- **MCP server**: Keep native help and CLI allowlist metadata in `crates/editor-cli/src/catalog.rs`. Keep schemas, guides, capabilities and tests in English. Project listing must never initialize a library. Never shell out to external `ffmpeg`, `ffprobe`, or `librosa`.
- **Typed engine & platform isolation** (`check-boundaries`): `serde_json::Value` stays inside `JSON_VALUE_BOUNDARIES` and `interchange` modules. Workspace clippy denies non-test `unwrap_used`, `expect_used`, and `panic`. OS-specific decode, encode, proxy, and interop code lives in strict per-OS modules (`*_macos.rs`/`*_windows.rs`/`*_other.rs`), and system font discovery stays behind `FontProvider` (`DesktopFontProvider` only).
- **Deterministic debugging**: Reproduce bugs with `crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4`, unit tests, `live.jsonl`, and `addon.engineCounts()` before testing on 4K clips.
- **Doc discipline**: Update `AGENTS.md` and `docs/ARCHITECTURE.md` in the commit that changes crates, boundaries, MCP tools, or commands; `xtask` caps their size.

## Engineering directions

- **Rust single source of truth & codegen**: Route timeline, editorial, and persisted UI-metadata (`SessionUiMeta`) edits through typed Rust `Session` commands; new mutators end with `validate_timeline` + rollback. Never hand-edit `session-commands.generated.ts`.
- **Thin UI projection & clear state ownership**: Keep UI derived from Rust snapshots/deltas. Persisted non-undoable extension metadata uses `setItemExtensionOverlay`; runtime-only data stays in `runtime-media-overlay.ts`. Keep direct store mutators (`_updateItem` etc.) frozen inside `DIRECT_MUTATOR_UI_ALLOWLIST` and media caches on `WorkspaceFs` (never OPFS/IndexedDB).
- **Round-trip tests & lean code**: Test command -> save -> `Project::parse` reloads and `baseRevision` rejections (`test-helpers.ts`), stay under file-line ratchets (900 Rust / 800 TS), and delete dead code (`check:knip` + unused crates via `cargo-machete`) instead of adding ignores or `#[allow(dead_code)]`.
- **Untrusted data & path safety**: Treat project files, interchange imports (SRT/EDL/FCPXML/OTIO), glTF assets, local model packs, media metadata, and OFX/WASM plugins as untrusted input; validate inputs and preserve path/symlink checks.
- **Mandatory E2E per feature**: Every feature and behavior change requires real end-to-end verification (real packaged app, real media, IPC/UI, CLI, and MCP, on both macOS and Windows when applicable) before marking it complete or release-ready. Unit tests and mocks alone are never sufficient; explicitly list any real path not yet verified end-to-end as open.
- **Audit triage, independent review & root-cause debugging**: Triage audit findings for false positives before fixing, require an independent reviewer subagent on every macro-change, and never blindly retry a failing perf/cache test without diagnosing root cause (e.g. render-graph `executor.rs` hit/miss counters).
- **Cross-hardware & realistic-media gate**: Verify Windows non-NVIDIA export fallback (`EncodeBackend::WindowsAuto`), narrow-viewport (`1280×720` / 150% DPI) Motion timeline usability, and realistic multi-second 4K render/cache bounds alongside small synthetic fixtures.

## Boundaries & workflow

- **Headless desktop tests**: Run automated Electron/CDP checks on macOS and Windows headlessly. Keep Electron hidden from creation (`show: false`), retain GPU rendering, isolate profile, cache, and workspace, and never steal desktop focus. Use a visible window only when explicitly requested.
- **Product rules**: No placeholders or dead UI controls ("finish or hide"); keep standalone `video-editor` 100% offline with zero telemetry (optional local model downloads start only on explicit user action, respecting `HostBridge.networkPolicy`); back speed, color, and memory claims with measured numbers.
- **Live user projects & shared processes**: Never delete or overwrite real user projects or libraries. Never kill processes by broad image name (`pkill -f`, `node.exe`, `python.exe`); stop only PIDs you spawned.
- **Git, secrets & explicit OK**: Use explicit `git add <paths>` only (never `-A`, `.`, or `-a`) and inspect `git diff --cached --name-status` before committing. Never print or commit secrets. Ask before force-pushing, rewriting history, deleting unmerged branches, or publishing releases/packages (GitHub releases, npm, Homebrew, winget, MCP registries).

## Cross-cutting change map

- **Project / clip JSON schema**: `crates/editor-core/src/{project/io,ui_meta.rs,commands/}` + `host-bridge/src/session-commands.generated.ts` + `desktop/packages/editor-ui/src/types/timeline.ts` + `features/timeline/stores/{session-patch,session-projection,runtime-media-overlay,session-store}.ts`
- **Source patches** — `project/io/shadow.rs`, `scene/shadow.rs`, `compositing/patch_composite.rs`, `types/extensions-data.ts`
- **New GPU effect**: `crates/editor-gpu/src/effect_chain/` + `crates/editor-core/src/effects.rs` + `infrastructure/gpu-effects/` + `features/keyframes/utils/effect-animatable-properties.ts` + `ORIGINS.md`
- **New MCP tool or `SessionCommand`**: `crates/editor-core/src/commands/` + its control in `editor-ui` + `cargo xtask gen-types` (`host-bridge/src/session-commands.generated.ts`) + `crates/editor-cli/src/{main,catalog}.rs` + `desktop/packages/mcp-server/{src/tools.mjs,test/cli.test.mjs}` + `skills/video-editor/SKILL.md` + `docs/ARCHITECTURE.md`
- **New UI string or hotkey**: `config/hotkeys.ts` + `features/settings/components/hotkey-editor-sections.ts` + all 10 `i18n/locales/partials/<lang>/*.json`
- **Audio mixer**: `crates/editor-core/src/{audio/mixer.rs,commands/audio.rs,loudness.rs}` + `crates/editor-engine/src/{audio_mixer.rs,audio_out.rs}` + `features/audio-mixer/`. Track routing/automation, `audioChannelMap`, and `audioBuses` are engine-owned (`keep_engine_owned`). Never allocate, lock, or do I/O in the `cpal` callback (`assert_no_alloc`).
- **Expressions & templates**: `crates/editor-core/src/{expression.rs,expression/,graph.rs,template.rs,commands/templates.rs}` + `features/{keyframes,templates}/`. Expressions run only in Rust; Expression Controls are engine-owned; renderers expand instances via `Project::for_render`.
- **Editorial edits & media viewers**: `crates/editor-core/src/commands/nle_trim/` + `host-bridge/src/session.ts` + `timeline/stores/actions/{source-edit-command.ts,edit/trim-commands.ts,edit/motion-speed-sync.ts,shared.ts}` + `editor-engine/src/{viewer.rs,reverse_audio.rs,playback/}` + `electron-main/src/{viewer-ipc.ts,engine-worker.ts,engine-host.ts}`.
- **Transcription & captions**: `crates/editor-vision/` + `crates/editor-core/src/{commands/transcript.rs,subtitle.rs,subtitle/interchange.rs}` + `crates/editor-engine/src/ram_cache.rs` + `electron-main/src/ai-host.ts` + `features/{media-library/transcription,timeline/components/transcript-editor,captions}/`. Downloads start only on explicit user action. Respect `HostBridge.networkPolicy` in model loaders and workers. Offline files pass through `electron-main/src/local-model-packs.ts`.
- **Colour management & HDR**: `crates/editor-color/` + `crates/editor-engine/src/color_kit.rs` + `crates/editor-gpu/src/{hdr.rs,working.rs,viewport/mod.rs}` + `features/settings/components/color-management-panel.tsx` + `features/preview/components/hdr-view-toggle.tsx`. Update `THIRD_PARTY_NOTICES.md` with any pin change in `scripts/ocio-libs.sh`.
- **Secondary color & keyers**: `crates/editor-gpu/src/effects/` (`gpu-hue-curves`, `gpu-color-match`, Chroma/Luma keyers) + `crates/editor-engine/src/{color_match.rs,roto.rs,inpaint.rs}` + `features/effects/{components/,utils/native-shot-color-match.ts}` + `clip-panel/roto-keyer-section.tsx`.
- **3D, particles, warp & tracking**: `crates/editor-gpu/src/{scene3d/,effects/particles.rs}` + `crates/editor-core/src/commands/{scene3d.rs,scene3d_lights.rs,camera_track.rs,track.rs}` + `crates/editor-engine/src/{tracker.rs,camera_solver/,gltf_loader.rs}` + `features/editor/components/properties-sidebar/clip-panel/{scene3d,particles,vfx-tracking-warp,shape-modifiers}-section.tsx` + `clip-panel/item-patch.ts` + `features/preview/components/{gizmos3d/,vfx-overlays-container.tsx}`.
- **Multicam**: `crates/editor-core/src/commands/multicam.rs` + `crates/editor-engine/src/multicam_sync.rs` + `crates/editor-bridge/src/multicam.rs` + `features/multicam/`.
- **Interchange & Project Collect**: `crates/editor-core/src/interchange/` + `crates/editor-cli/src/interchange.rs` + `crates/editor-engine/src/project_collect.rs` + `crates/editor-bridge/src/{interchange.rs,project_ops.rs}` + `features/project-bundle/`.
- **Runtime plugins (OFX / WASM / Audio)**: `crates/editor-audio-host/` + `crates/editor-plugins/` + `crates/editor-bridge/src/{audio_plugins.rs,plugins.rs}` + `features/plugins/` + `features/effects/components/ofx-effects-host.tsx`.
- **Desktop-first 1B shell & Icon-Tabs 2A UI**: `features/workspaces/` + `features/editor/components/{toolbar-feature-dialogs.tsx,properties-sidebar/}` + `features/export/` (sticky Export footer, native preflight/pickers, zero browser-legacy storage).
- **Workspace verify & boundaries**: Shared rules live in `xtask/`; keep parent monorepo `xtask` aligned.

## Checks

```sh
cargo test -p <crate> <test_name>                        # fast Rust iteration
npx --prefix desktop vitest run <path>                  # fast UI iteration
cargo xtask gen-types                                   # regenerate TS EditorCommand types from Rust Command AST
cargo xtask verify                                      # fmt, clippy -D warnings, tests, check-boundaries, cargo-machete (if installed), editor-cli, TS, Vitest, MCP (--reuse: skip engine tests passed on the same code)
npm --prefix desktop run check                          # TypeScript + Vitest + AST boundary check
npm --prefix desktop run test:e2e                       # Every Electron CDP E2E suite in `run-e2e.mjs`
npm --prefix desktop run test:e2e -- --only ux         # Import, project format, effects, compact layouts and preview continuity
node desktop/scripts/e2e-ux-handoff.mjs                # Delayed preview remounts (playwright-core on NODE_PATH, Chromium and WebKit installed)
npm --prefix desktop/packages/mcp-server test           # MCP unit + stdio integration tests
npm --prefix desktop/apps/standalone run build:addon    # rebuild release dist/editor_bridge.node
```

More live CDP scripts: `desktop/scripts/{live-transcript,media-viewer-perf}.mjs`, `scripts/check-transcript-cuts.mjs`.

Vendored build prerequisites (`vendor/` here or in the parent workspace; `EDITOR_FFMPEG_DIR` / `EDITOR_OCIO_DIR` / `EDITOR_ONNXRUNTIME_PATH` override; on Windows enable Developer Mode and `core.symlinks=true`):
- `sh scripts/build-ffmpeg-shared.sh` (`*-win.sh` + `fetch-dxc.sh` on Windows)
- `sh scripts/build-ocio-static.sh` (`*-win.sh` inside MSVC x64 developer shell on Windows)
- `sh scripts/fetch-onnxruntime.sh` and `sh scripts/fetch-beat-model.sh`

Preserve existing line endings per `.gitattributes` (`* -text`; LF for new files and shell scripts).
