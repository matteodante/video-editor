# Video Editor (`AGENTS.md`)

Dual-licensed (`AGPL-3.0-or-later` / Commercial) native desktop video editor (`CLAUDE.md` imports this via `@AGENTS.md`). Commands below run from this repository root.

## Layout

- `crates/`: Rust engine workspace (`editor-types`, `editor-core`, `editor-media`, `editor-text`, `editor-lottie`, `editor-vision`, `editor-gpu`, `editor-engine`, `editor-bridge`, `editor-cli`, `editor-addon`, `editor-ffmpeg-sys`)
- `desktop/packages/editor-ui/`: React + TypeScript UI (thin projection over Rust `Session`), Zustand view stores, 10-locale i18n, clean `infrastructure/` modules (`_legacy/` removed)
- `desktop/packages/electron-main/`: Electron shell (`SurfaceTable`, isolated `utilityProcess` engine host; `ai-host.ts` adapts the engine's transcription, the user-started model downloads and SRT/WebVTT/ASS file dialogs to `AiBridge`/`CaptionsBridge`)
- `desktop/packages/mcp-server/`: English-only 7-tool MCP stdio server (`catalog`, `search`, `probe`, `beats`, `run`, `frame`, `export`)
- `desktop/apps/standalone/`: Standalone desktop app shell and packagers
- `scripts/`: Vendored LGPL FFmpeg builders (`build-ffmpeg-shared.sh`, `build-ffmpeg-shared-win.sh`; codec library pins in `ffmpeg-codec-libs.sh`), `fetch-dxc.sh`, benchmarks
- `xtask/`: Workspace checks (`cargo xtask verify`, `cargo xtask check-boundaries`)
- `.agents/skills/verify-editor/SKILL.md`: End-to-end verification harness (`doctor`, `drive-render`, `drive-mcp`, `cleanup`)
- `skills/video-editor/SKILL.md`: External user-facing MCP skill for driving Video Editor over stdio

## Non-negotiable invariants

- **Shell & process isolation** (enforced by `check-boundaries`): UI reaches OS/engine only through `HostBridge`; only `<VideoViewport/>` touches shared frames; presentation sits behind `FramePresenter`. Rust executes in an isolated Electron `utilityProcess`; main process holds only `SurfaceTable` (zero `wgpu`/FFmpeg in main).
- **Color & GPU pipeline**: Ordinary BT.709 video is display-referred sRGB (not scene-linear OETF) in every working format. The project's engine-owned `workingFormat` (changed only by `setProjectMetadata`; document patches keep the engine's copy) sets the precision of `editor-gpu`'s intermediates. The default `float16` runs effects, optical flow, vector motion blur, transitions and compositing in 16-bit half-float (`Rgba16Float`) with their SDR [0, 1] colour clamps, and must stay bit-identical. `float32` (granted only where the adapter has `FLOAT32_FILTERABLE`, otherwise the project renders in `float16`) keeps them in `Rgba32Float` and compiles each shader's `// float32:` line variants (`editor-gpu/src/working.rs`), which lift the colour clamps above 1.0 (curves extend along their slope at 1.0) so super-whites survive blurs, glows, grading, layer styles, blend modes and transitions; it changes no transfer function. No pass needs `FLOAT32_BLENDABLE`: the compositor accumulates in `Rgba32Float`, blending normal layers over it in place where the device blends that format and compositing every layer in the shader where it does not, and the vector blur sums in the shader where the device lacks it. The viewport preview keeps its `Rgba16Float` canvas in both formats, `editor render` draws on `Rgba32Float`, and export draws on the working format and reports the one it used (`ExportSummary.working_format`, `workingFormat` in JS).
- **Rust ↔ TS parity**: Keep `crates/editor-core/src/project/io.rs` schemas aligned with `desktop/packages/editor-ui/src/types/timeline.ts`. Rust `editor-core/src/keyframes.rs` is the sole authoritative keyframe evaluator; `keyframes-store.ts` holds only UI projection and bezier handle rendering (no local interpolation math). Keep affine mask transforms aligned across Rust and TypeScript.
- **Neutrality & origins**: Never add host-app brand names, private paths, or personal identifiers inside source files, docs, or tests (brand strings and extra guides inject via `EditorExtensions` and `EDITOR_MCP_*`). Register every new source file or directory in `ORIGINS.md` (`v2`, `0.1.11`, or `freecut`). Never recreate `_legacy/` (`LEGACY_FILE_CAP = 0`).
- **10-locale i18n & hotkeys**: Add every new `t(...)` key across all 10 `desktop/packages/editor-ui/src/i18n/locales/partials/<lang>/` locales in the same commit, and register every new hotkey from `config/hotkeys.ts` in `hotkey-editor-sections.ts` + all 10 `partials/*/projects.json` files (enforced by unit tests).
- **MCP server**: Keep tool schemas, guides, capabilities, and tests strictly English-only. Audio/frame/export paths use native Rust (`decodeAudioMono16k` / `editor audio-pcm`, `probe`, `frame`, `export`); never shell out to external `ffmpeg`, `ffprobe`, or `librosa`.
- **Typed engine** (enforced by `check-boundaries`): `serde_json::Value` stays out of `editor-core`, `editor-engine`, and `editor-gpu` except in the JSON boundary modules `JSON_VALUE_BOUNDARIES` in `xtask/src/main.rs` names (`project/io.rs` and its tests, `commands/io.rs`) and `interchange` modules; decode JSON there and hand typed values inward.
- **Deterministic debugging**: Reproduce visual/timing bugs with `crates/editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4`, unit tests, `live.jsonl` forensic logs, and `addon.engineCounts()` (`threads`, `decoders`, `leases`) before testing on large 4K clips.
- **Keep agent docs in sync**: In the same commit that changes crates, cross-cutting paths, MCP tools, or verification commands, update `AGENTS.md`, `docs/ARCHITECTURE.md`, and affected skills so instructions never drift.

## Cross-cutting change map

- **Project / clip JSON schema**: `crates/editor-core/src/project/io.rs` + `crates/editor-core/src/commands/` + `desktop/packages/editor-ui/src/types/timeline.ts` + `desktop/packages/editor-ui/src/features/timeline/stores/{session-patch,session-projection,session-store}.ts`
- **New GPU effect**: `crates/editor-gpu/src/effect_chain/` + `crates/editor-core/src/effects.rs` + `desktop/packages/editor-ui/src/infrastructure/gpu-effects/` + `desktop/packages/editor-ui/src/features/keyframes/utils/effect-animatable-properties.ts` + `ORIGINS.md`
- **New MCP tool or `SessionCommand`**: `crates/editor-cli/src/main.rs` (`apply`, `catalog`) + `desktop/packages/mcp-server/src/tools.mjs` + `desktop/packages/mcp-server/src/mcp-server.test.mjs` + `skills/video-editor/SKILL.md` + `docs/ARCHITECTURE.md`
- **New UI string or hotkey**: `desktop/packages/editor-ui/src/config/hotkeys.ts` + `desktop/packages/editor-ui/src/features/settings/components/hotkey-editor-sections.ts` + all 10 `desktop/packages/editor-ui/src/i18n/locales/partials/<lang>/*.json` (enforced by `hotkey-editor-sections.test.ts`)
- **Audio mixer (buses, sends, automation, channel maps)**: `crates/editor-core/src/{audio/mixer.rs,commands/audio.rs,loudness.rs}` + `crates/editor-engine/src/{audio_mixer.rs,audio_out.rs}` + `desktop/packages/editor-ui/src/features/audio-mixer/`. Track `pan`/`outputBusId`/`sends`/`automation`, item `audioChannelMap`, and `timeline.audioBuses` are engine-owned: only the `mixer` commands change them, and document patches keep the engine's copy. Never allocate, lock, or do I/O in the `cpal` callback (`audio_out.rs`; `assert_no_alloc` tests guard it)
- **Expressions, Expression Controls & Motion Graphics Templates**: `crates/editor-core/src/{expression.rs,expression/,graph.rs,template.rs,commands/templates.rs}` + `desktop/packages/editor-ui/src/features/{keyframes,templates}/`. Expressions are compiled and evaluated only in Rust (the UI shows the diagnostics and values the session reports); renderers read projects through `Project::for_render`, which draws each template instance as its own composition
- **Editorial edits & media viewers**: `crates/editor-core/src/commands/nle_trim.rs` (insert/overwrite, ripple/roll/slip/slide) + `desktop/packages/host-bridge/src/session.ts` + `desktop/packages/editor-ui/src/features/timeline/stores/actions/{source-edit-command.ts,edit/trim-commands.ts,shared.ts}` (`reportSessionTransitionBreakages`) + `display-meta-seed.ts`; viewers and reverse audio in `crates/editor-engine/src/{viewer.rs,reverse_audio.rs,playback.rs}` + `crates/editor-bridge/src/lib.rs` (`openMediaViewer`, `playReverse`) + `desktop/packages/electron-main/src/{viewer-ipc.ts,engine-worker.ts,engine-host.ts,preload.ts}` + `desktop/packages/editor-ui/src/{VideoViewport.tsx,viewport/stream.ts,features/preview/}`. Sync-lock, track locks and A/V links are display data the UI passes in every edit command; only `<VideoViewport/>` draws viewer frames
- **Keyframe & timing projection**: Rust `crates/editor-core/src/keyframes.rs` (and `timeline/`) is authoritative; keep UI curve/handle projection aligned in `desktop/packages/editor-ui/src/features/timeline/stores/keyframes-store.ts`
- **Workspace verify & boundary guardrails**: Update `xtask/src/main.rs` together with the parent monorepo `xtask/src/main.rs` whenever changing `check-boundaries` or `verify` rules

## Checks

```sh
cargo test -p <crate> <test_name>                        # fast single-crate Rust iteration
npx --prefix desktop vitest run <path>                  # fast single-file UI iteration
cargo xtask verify                                      # fmt, clippy -D warnings, tests (auto-wires Windows FFmpeg/DXC and serializes editor-gpu), check-boundaries, editor-cli build, TS check, Vitest, UI boundaries, MCP tests
npm --prefix desktop run check                          # TypeScript + Vitest + UI boundary check
npm --prefix desktop run test:e2e-smoke                 # Electron CDP smoke test (requires `apps/standalone` build)
node desktop/scripts/live-layer-styles.mjs --out-dir <dir> # CDP live check: nested title with layer styles, cross-layer Displacement Map, time remap, 4K export (standalone + `editor` CLI builds)
node desktop/scripts/live-templates.mjs --out-dir <dir>  # CDP live check: lower-third template (sourceRectAtTime, wiggle, loopOut pingpong, Color Control) promoted and instanced twice, preview against export, expression editor / Expression Control / template browser screenshots (standalone + `editor` CLI builds)
node desktop/scripts/live-masks.mjs --out-dir <dir>      # CDP live check: luma track matte from a gradient + two intersecting masks with keyframed expansion, matte and mask mode set in the Properties panel, 59.94 fps playback, 60-frame export (standalone + `editor` CLI builds)
node desktop/scripts/editorial-live.mjs --out-dir <dir> [--clip-env BENCH_CLIP] # CDP live check: Source Monitor on the native viewer, insert/overwrite from marks, 2-up ripple/roll/slip/slide with backward and forward drags (frames on both halves every second; the 50 fps rate is a recorded perf gate that does not fail the run), the transition-removal toast, J/K/L with reverse audio, cut points and A/V sync read from disk (fixture, or a clip from the named env var)
node desktop/scripts/media-viewer-perf.mjs --out <file>  # CDP perf driver: cold and late-GOP media viewer opens, presented 2-up fps during roll drags (clip from BENCH_CLIP)
npm --prefix desktop/packages/mcp-server test           # MCP unit + stdio integration tests
npm --prefix desktop/apps/standalone run build:addon    # rebuild release dist/editor_bridge.node native addon (export EDITOR_FFMPEG_LIBDIR on macOS for release bench scripts)
sh scripts/fetch-onnxruntime.sh                         # pinned ONNX Runtime 1.31.1 (SHA-256 checked) into vendor/onnxruntime/<platform>/ for local transcription (editor-vision); packagers copy it to Resources/onnxruntime/ and fail without it, EDITOR_ONNXRUNTIME_PATH overrides
sh scripts/build-ffmpeg-shared.sh                       # build vendored LGPL FFmpeg shared libs with libvpx/dav1d/SVT-AV1/Opus (macOS, needs cmake meson ninja pkg-config; *-win.sh + fetch-dxc.sh on Windows)
```

Preserve existing line endings per `.gitattributes` (`* -text`; LF for new files and shell scripts).
