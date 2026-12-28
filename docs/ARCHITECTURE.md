# Architecture

Boundary checks — `cargo xtask check-boundaries` and `desktop/scripts/check-boundaries.mjs`.

## Rust workspace (`crates/`)

### `editor-types`
- Shared value types and errors without dependencies.

### `editor-ffmpeg-sys`
- `bindgen` targets only vendored LGPL FFmpeg 9.0.2 shared libraries.
- `libavcodec` statically links pinned `libvpx`, `dav1d`, `SVT-AV1`, and `Opus` (`scripts/ffmpeg-codec-libs.sh`), verified by round-trip and LGPL flag tests.

### `editor-color`
- Links static OpenColorIO 2.5.2 built into `vendor/ocio/<platform>/` with pinned `expat`, `yaml-cpp`, `pystring`, `Imath`, `zlib`, and `minizip-ng` (`scripts/ocio-libs.sh`).
- C++17 shim (`src/shim.cpp`, catching all exceptions) behind `src/ffi.rs` (the crate's only `unsafe`).
- Loads versioned `ocio://` built-in ACES 2.0 configs (refuses unpinned aliases) or local `.ocio` files, lists spaces/displays/views, and bakes processors into shaped 3D LUTs (`log2(x + 2^-14)` over 22 stops for scene-linear; identity for display) with tetrahedral lookup matching the GPU pass.

### `editor-media`
- FFmpeg demuxer, O(log N) VFR seek index, lossless trim remux (`encode_trim.rs`), audio resampler, and hardware/software video decode/encode (`decode_{macos,windows,other}.rs`, `encode_{macos,windows,other}.rs`: `VideoToolbox`, `D3D11VA`/`NVENC`, ProRes 4444, WebM VP9 Alpha, DNxHR, AV1, HEVC HDR10).

### `editor-gpu`
- `wgpu` Metal/DX12 device, texture pool (`with_deferred_recycle` for post-submit text reuse), scopes, and zero-copy interop (`interop/{macos,windows,other}.rs`).
- Scene compositor over `WorkingFormat` (`Rgba16Float`/`Rgba32Float` with `// float32:` shader variants in `working.rs`; in-place normal blend when supported); `Picture::upload` builds hardware mips upfront.
- `scene/shadow.rs` applies `ShadowPiece.patch` via `compositing/patch_composite.wgsl` before stabilization, grading and optical flow. Legacy pieces replace whole frames.
- 60+ GPU effects (`effect_chain/`): Hue curves, color match, Chroma/Luma keyers, Mesh/Bezier Warp, Liquify, Puppet ARAP, cross-layer Displacement/Set Matte/Compound Blur/Calculations, 6 layer styles (`styles/`), SDF boolean masks (`compositing/masks.rs`), track mattes (`compositing/matte.rs`), WGSL transitions, optical-flow retiming, and vector blur.
- Native 2.5D/3D compositor (`scene3d/`): cameras, DoF, bins, 4K PCSS shadows, extrusion, glTF PBR+IBL, `material3d`, `scene3d` (linear shading, sky, fog, batched single-scratch motion blur/DoF without nested multiplication), projection-aware mips (`mipmap.rs`), bounded caches (`scene3d_{cache,assets}.rs`), and 3D particles. `scene3d_{layout,handles}.rs` project to screen (never the UI); `scene3d_steer.rs` runs `steerCamera`.
- Color pipeline: `.cube` 3D LUTs, `Lut3dPass` for OpenColorIO baked LUTs, BT.2390 PQ/HLG tone-mapping (`hdr.rs`), HDR viewport blit (`Presentation::Pq` on `Rgba16Float`), optional `R16Uint`/`Rg16Uint` fallback when `TEXTURE_FORMAT_16BIT_NORM` is absent.
- CPU `naga` validation of every WGSL shader and uniform layout (`tests/wgsl_validate.rs`).

### `editor-text` and `editor-lottie`
- `editor-text`: WOFF/SFNT reader, `harfrust` shaping, `skrifa` glyph outlining, Unicode BiDi/CJK/Arabic/emoji fallback, and pluggable `FontProvider` trait (`DesktopFontProvider` isolated in `desktop_font_provider.rs`, `MemoryFontProvider`/`NoopFontProvider` for headless/non-desktop hosts).
- `editor-lottie`: `dotlottie-rs` + ThorVG vector animation rasterizer.

### `editor-vision`
- Single ONNX Runtime environment per process loaded from pinned `vendor/onnxruntime/<platform>/` (`ort` without download features, telemetry off; zero HTTP crates).
- SHA-256 verified `ModelStore` supporting Whisper base speech-to-text (`TranscriptProvider`) and opt-in Apache-2.0 SAM 2.1 Hiera Tiny segmentation (`RotoProvider`) with `MemoryBudget` reservation checks.
- `beat_this.rs` uses Beat This! small (MIT, 11 MB, bundled under `models/`) on 22.05 kHz mono. `editor-engine::beats::song_beats` fits beats, downbeats and bars for Mark Beats, smooth edit, CLI and MCP. Missing weights fail explicitly.

### `editor-audio-host` and `editor-plugins`
- `editor-audio-host`: Out-of-process crash-isolated CLAP 1.2, VST3 (>= 3.8.0 MIT), and AudioUnit host (`editor-audio-worker`) over shared memory with automatic per-bus PDC and native editor windows.
- `editor-plugins`: Out-of-process crash-isolated OpenFX 1.5 image effect host (`editor-ofx-worker`) over shared memory plus sandboxed `wasmtime` effect plugins (zero WASI/FS/network, fuel + memory capped), backed by process-wide shared `OfxPluginPool` and `WasmPluginPool` singletons.

### `editor-core`
- Pure deterministic domain crate (zero `std::fs`, `std::net`, `std::process`, `std::thread`, or `tokio`).
- Unified `PropertyRegistry`, authoritative `Session` (typed commands, zero `ApplyJsonPatch`, insert-only `InsertItems`, uniform `validate_timeline` + rollback in `commands/dispatch.rs`, `Arc`-shared undo/redo), persisted `SessionUiMeta` (`ui_meta.rs`), non-undoable `ExtensionOverlayMap`, modular `commands/`, `compose/`, `journal`, schema `2.1` JSON (`project/io`) with round-trip tests, content-addressed `render_plan/` (`builder`, `hash`, `sha256`, `kani_proofs`), and pure-Rust `interchange/` (OTIO, FCPXML 1.10, CMX 3600 EDL, MS-CFB AAF, AE ExtendScript JSON).
- Editorial, motion, and 3D models: NLE trim (`commands/nle_trim/`), multicam, text animators & text-on-path, stackable procedural shape ops + Auto-Orient, AE expressions & templates, 3D cameras/lights/extrusion/glTF, GPU particles, Puppet pins, 2D/planar/mask/3D tracks, multichannel audio mixer + DSP strip (`audio_dsp.rs`, `audio_dsp/`, `loudness.rs`), and SRT/WebVTT/ASS captions.
- Ripple, roll, slip and slide infer partners from stored links for empty or omitted lists to replay existing journals. The UI sends `linked_selection: false` for solo trims. Sync locks apply independently. Nested compositions retain fractional source positions in `sourceFrameOffset` across trims, splits, playback and serialization.

### `editor-engine`
- Transport-agnostic `EngineApi`, atomic auto-save journal, `StabilizationInspector`, persistent `RenderQueue`, `project_collect`, and adaptive `MemoryBudget`.
- Demand-driven `render_graph/` executor with two-tier VRAM + persistent LRU SSD `disk_cache`, strict OS-split `proxy_{macos,windows,other}.rs`, 2D/planar/mask tracker, `scenes` footage analysis (dead time, hard cuts, best windows), bundle-adjusted SfM 3D camera solver, `RotoProvider`/`InpaintProvider`, and cross-GPU golden visual regression suite (`tests/visual_regression.rs` for Metal & DX12).
- Modular `playback/` scheduler (`control`, `kits`, `maker`, `producer`, `delivery`), keyed media viewers with GOP cache (`viewer.rs`, `gop_cache.rs`), reverse J/K/L audio, `cpal` 48 kHz lock-free audio mixer + DSP + local voice isolation, OpenColorIO `color_kit.rs`, and hardware SDR/HDR/alpha/EXR/PNG export pipeline.
- For scrubbing, `video_prefetch.rs` decodes uncached layers in parallel within budget, `LookaheadWorker` prewarms upcoming 4K cuts, and `decode_seek.rs` stops obsolete seeks. Once scene evaluation starts, the producer submits GPU work to keep caches valid and skips stale presentation.

### `editor-cli`, `editor-bridge`, and `editor-addon`
- `editor-cli`: `catalog.rs` handles search, `audio.rs` meters slices, `resources.rs` finds Whisper and ONNX Runtime. `run` aliases `apply` (dry run by default).
- `editor-bridge`: modular N-API wrapper (`session`, `playback`, `bridge_ops`, `project_ops` incl. `collect_project_files`, `interchange`, `multicam`, `plugins`, `audio_plugins`, `tracker`, `camera_track`, `roto`, `captions`, `transcribe`, `export_jobs`, `render_queue`) exposing `EngineApi`, live `setCameraView`/`setMulticamView`/`previewCommand` hooks, and keyed viewport streams (`program`, `source`, `trim-in`, `trim-out`, `multicam`, `second-monitor`, `scopes`) to Electron workers.
- `editor-addon`: `.node` cdylib wrapper over `editor-bridge`.
- `electron-main/src/example-projects.ts` installs bundled `docs/examples/library/` once per user.
- Desktop shell: dockable workspaces, inspector, native pickers, host header actions/overlays and optional `OperationPolicy` for edits, saves and exports.
- `HostBridge.networkPolicy` carries opt-in `offlineOnly` and `disabledOptionalFeatures`. Offline workers use SHA-256 verified packs from `electron-main/src/local-model-packs.ts`. Vite exclusions live in `desktop/scripts/optional-ai.mjs`.

## Boundary invariants

1. **Zero platform leaks outside `editor-gpu`**: `objc2*`, `windows*`, `wgpu-hal`, `metal`, `core-video`, and `io-surface` stay inside `editor-gpu/src/{interop,viewport}/`.
2. **Scoped `unsafe` & strict platform split**: `unsafe` stays inside `editor-ffmpeg-sys`, FFI wrappers in `editor-media`/`editor-audio-host`/`editor-plugins`, GPU/platform interop in `editor-gpu`, and `editor-color/src/ffi.rs`. Interleaved macOS/Windows `#[cfg]` blocks inside shared decode, encode, proxy, or interop functions and system font scanning outside `DesktopFontProvider` are rejected by `xtask`.
3. **HostBridge UI separation**: `editor-ui` and `host-bridge` never import `electron` or Node built-ins. `desktop/scripts/check-boundaries.mjs` enforces `LEGACY_FILE_CAP = 0`, zero cycles, zero feature bypasses, zero `@ts-ignore`, zero new `as any`, zero unallowlisted `fetch`/`WebSocket`, `WorkspaceFs`-only media storage, zero placeholders, frozen `DIRECT_MUTATOR_UI_ALLOWLIST` (`EXTENSION_ALLOWLIST_CAP = 0`), 800-line TS ratchets, `check:knip`, and bans legacy TS mutators/`commitDocDiff`; `agent-parity.mjs` enforces `NO_CONTROL_CAP = 0`.
4. **Single viewport surface**: only `VideoViewport.tsx` and `src/viewport/` touch raw GPU frame textures. `editor-bridge::EnginePlayback` assigns strictly monotonic document generations across session syncs and preview patches, `Playback::update` rejects canvas size changes synchronously without poisoning the producer (surfacing `playbackNeedsReopen` on session deltas), `EngineHost` drains in-flight shared texture slots before close/reopen, and worker crash recovery advances `lastRequest` on program seek so `presenter.ts` drops stale frames without stalling.
5. **Authoritative session & generated commands**: timeline, editorial, effect, marker, persisted UI-metadata (`setTimelineInOut`, `setUiMeta`), and SDK edits dispatch typed Rust `SessionCommand`s (`insertItems`, `patchItems`, `setItemEffects`, `setMarkers`) with `baseRevision` resyncs and scoped `SessionTransactionHandle`s; `projectSessionJsonToStores` syncs active stores and stashed `mainHolder`/`stashStack`. `session-commands.generated.ts` is generated via `cargo xtask gen-types` and drift-checked; persisted extension metadata uses `setItemExtensionOverlay`, runtime-only data lives in `runtime-media-overlay.ts`.
   - Full track replacements keep their projected revision across pending authoritative edits. Refused changes invalidate queued track snapshots until the UI has applied the rollback.
6. **Export snapshot barrier**: `settleTimelineSnapshot()` drains pending session commands and rejects open interactive transactions before saving or exporting; direct and queued exports share `buildRenderSnapshot` and freeze the payload before pickers or async media resolution. `scene3dFields` also serves saves and session snapshots.
7. **Pure core, invariants & zero-panic contracts**: `editor-core` is pure, `commands/dispatch.rs` enforces uniform `validate_timeline` + cycle check + atomic rollback at command/batch boundaries, `napi` stays in `editor-bridge`/`editor-addon`, mutable statics and allowlist sizes are capped, 900-line Rust file ratchets and `cargo-machete` (unused Cargo deps, run in `verify` when installed) prevent bloat, direct `.create_texture(` calls outside audited modules are forbidden, non-test `unwrap_used`/`expect_used`/`panic` are denied workspace-wide, and every source file is mapped in [`ORIGINS.md`](../ORIGINS.md).
8. **Permissive dependencies only**: every external resolved crate must satisfy permissive SPDX licences (exceptions listed in `xtask`); C++ pins in `scripts/ocio-libs.sh` must match [`THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md).

## MCP server and command line (`desktop/packages/mcp-server`)

One table of English-only tools over the native Rust engine (zero external `ffmpeg`/`ffprobe`/`librosa`), with two ways in. `index.mjs` without arguments and with piped input is the MCP stdio server. With arguments, `cli.mjs` turns each tool into a command and its input schema into flags. The packaged apps install it as `app/bin/video-editor`, with the app's own addon, so a command renders what the app renders. `test/cli.test.mjs` requires every tool to give the same answer both ways.

| Tool | Role |
|---|---|
| `catalog` | Lists capabilities, all Session commands (incl. `insertItems`, `patchItems`, `setMarkers`, `setTimelineInOut`, `setUiMeta` with `params`), `cliSubcommands`, GPU/warp effects, transitions, and layer styles (`editor catalog --json`). |
| `search` | Searches guides, capabilities, Rust commands (+ `params`), `cli` subcommands, GPU/warp effects, transitions, layer styles, and SDK reference. |
| `probe` | Inspects media metadata (`editor probe`). |
| `beats` | Finds the tempo, beats and bars of a song through `editor beats`, maps them to timeline frames and inserts sorted markers. |
| `projects`, `create_project`, `import_media`, `trash_project`, `restore_project` | `library.mjs` lists explicit schema 2.1 folders read-only before initialization. Creation can initialize an empty folder. See `test/library.test.ts`. |
| `run` | Executes typed `SessionCommand` batches via `editor apply` with `baseRevision` checks. |
| `frame` | Renders any timeline frame and returns inline PNG image content. |
| `export` | Runs native hardware export with frame-range slicing and audio muxing. |
| `cli` | Invokes any allow-listed `editor` CLI subcommand declared in `editor catalog --json` (`interchange`, `loudness`, `transcribe`, `captions`, `subtitles`, `template`, `render-queue`, `proxy`, `thumbnail`, `filmstrip`, `scenes`, `waveform`, `frame`). |

Set `EDITOR_PROJECT=/path/to/project.json` (or pass `projectPath` per call; optional `EDITOR_CLI_BIN`, `EDITOR_ADDON_PATH` and `EDITOR_WORKSPACE`, the library's folder).
