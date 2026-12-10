# Architecture

`video-editor` enforces strict crate and UI boundaries via `cargo xtask check-boundaries` and `desktop/scripts/check-boundaries.mjs`.

## Rust workspace (`crates/`)

### `editor-types`
- Zero-dependency shared value types: `ColorInfo`, `BlendMode`, `FrameRate`, `Rect`, `PropertyId`, `PropertyValue`, `Transform3D`, `LayerStyle`, `MaskBooleanMode`, `TrackMatte`, and error enums.

### `editor-ffmpeg-sys`
- Minimal `bindgen` bindings to the repository's LGPL FFmpeg 9.0.2 shared build (never links system/Homebrew FFmpeg or `pkg-config`).
- `libavcodec` statically links pinned `libvpx`, `dav1d`, `SVT-AV1`, and `Opus` (`scripts/ffmpeg-codec-libs.sh`), verified by round-trip and LGPL flag tests.

### `editor-color`
- Links static OpenColorIO 2.5.2 built into `vendor/ocio/<platform>/` with pinned `expat`, `yaml-cpp`, `pystring`, `Imath`, `zlib`, and `minizip-ng` (`scripts/ocio-libs.sh`).
- C++17 shim (`src/shim.cpp`, catching all exceptions) behind `src/ffi.rs` (the crate's only `unsafe`).
- Loads versioned `ocio://` built-in ACES 2.0 configs (refuses unpinned aliases) or local `.ocio` files, lists spaces/displays/views, and bakes processors into shaped 3D LUTs (`log2(x + 2^-14)` over 22 stops for scene-linear; identity for display) with tetrahedral lookup matching the GPU pass.

### `editor-media`
- FFmpeg demuxer, O(log N) VFR seek index, audio resampler, and hardware/software video decode/encode (`VideoToolbox` on macOS; `D3D11VA` / `NVENC` on Windows; `libdav1d` software AV1 fallback).

### `editor-gpu`
- `wgpu` Metal (macOS) and DX12 + DXC (Windows) device, texture pool, scopes, and zero-copy interop (`IOSurface` / `ID3D11Texture2D` NT handle).
- Scene compositor parameterized by project `WorkingFormat` (`Rgba16Float` default, `Rgba32Float` with `// float32:` shader variants in `working.rs`; normal layers blend in place where supported and composite in shader otherwise).
- 50+ GPU effects (including cross-layer Displacement Map, Set Matte, Compound Blur, Calculations), 6 layer styles (`styles/`), signed-distance boolean masks with expansion (`compositing/masks.rs`), track mattes (`compositing/matte.rs`), WGSL transitions, optical-flow retiming, and vector motion blur.
- Color pipeline: `.cube` 3D LUTs, `Lut3dPass` for OpenColorIO baked LUTs, BT.2390 PQ/HLG tone-mapping (`hdr.rs`), HDR viewport blit (`Presentation::Pq` on `Rgba16Float`), optional `R16Uint`/`Rg16Uint` fallback when `TEXTURE_FORMAT_16BIT_NORM` is absent.
- CPU `naga` validation of every WGSL shader and uniform layout (`tests/wgsl_validate.rs`).

### `editor-text` and `editor-lottie`
- `editor-text`: WOFF/SFNT reader, `harfrust` shaping, `skrifa` glyph outlining, and system font scanning.
- `editor-lottie`: `dotlottie-rs` + ThorVG vector animation rasterizer.

### `editor-vision`
- Single ONNX Runtime environment per process loaded from pinned `vendor/onnxruntime/<platform>/` (`ort` without download features, telemetry off; zero HTTP crates).
- SHA-256 verified `ModelStore` plus Whisper base speech-to-text behind `TranscriptProvider` with voiced-frame word timing and `MemoryBudget.transcription_bytes` reservation checks.

### `editor-core`
- Pure deterministic domain crate (zero `std::fs`, `std::net`, `std::process`, `std::thread`, or `tokio`).
- Unified `PropertyRegistry`, authoritative `Session`, modular `commands/`, crash-recovery `journal`, schema `2.1` JSON boundary (`project/io`), and content-addressed DAG `render_plan`.
- Editorial commands (`commands/nle_trim.rs`): 3/4-point insert/overwrite, ripple/roll/slip/slide, speed-curve slicing, transition repair, and `deleteSourceRanges` text cuts (`commands/transcript.rs`).
- Expressions (`expression/`): in-tree AE interpreter compiled once, evaluated under an operation budget with seeded `wiggle`/`random`, Expression Controls, and Motion Graphics Templates (`template.rs`, expanded via `Project::for_render`).
- Audio mixer planning (`audio/mixer.rs`): root tracks, unlimited submix buses, pre/post-fader sends, sample-accurate automation, multichannel clip routing, and BS.1770-5 loudness (`loudness.rs`).
- Layer styles (`timeline/layer_styles.rs`), Precomp Time Remapping, Continuous Rasterization (`timeline/precomp.rs`), shapes, and SRT/WebVTT/ASS subtitle interchange (`subtitle/`).

### `editor-engine`
- Transport-agnostic `EngineApi`, atomic auto-save journal, `StabilizationInspector`, and adaptive `MemoryBudget`.
- Demand-driven `render_graph/` executor with two-tier VRAM + persistent LRU SSD `disk_cache`, `matte.rs`, `layer_inputs.rs`, `precomp.rs`, and `styles.rs`.
- Playback scheduler, keyed media viewers (`viewer.rs`), reverse J/K/L audio (`reverse_audio.rs`), `cpal` 48 kHz lock-free audio mixer + DSP (`audio_mixer.rs`, `audio_out.rs`), OpenColorIO `color_kit.rs`, and hardware SDR/HDR export pipeline.

### `editor-cli`, `editor-bridge`, and `editor-addon`
- `editor-cli`: standalone `editor` binary (`probe`, `apply`, `catalog`, `frame`, `render`, `export`, `loudness`, `transcribe`, `captions`, `subtitles`, `template`, `proxy`, `thumbnail`, `filmstrip`, `waveform`, `audio-pcm`).
- `editor-bridge`: thin N-API wrapper exposing `EngineApi` and keyed viewport streams (`program`, `source`, `trim-in`, `trim-out`, `multicam`, `second-monitor`, `scopes`) to Electron workers.
- `editor-addon`: `.node` cdylib wrapper over `editor-bridge`.

## Boundary invariants

1. **Zero platform leaks outside `editor-gpu`**: `objc2*`, `windows*`, `wgpu-hal`, `metal`, `core-video`, and `io-surface` stay inside `editor-gpu/src/{interop,viewport}/`.
2. **Scoped `unsafe`**: permitted only in `editor-ffmpeg-sys`, FFI wrappers in `editor-media`, GPU/platform interop in `editor-gpu`, and `editor-color/src/ffi.rs`.
3. **HostBridge UI separation**: `editor-ui` and `host-bridge` never import `electron` or Node built-ins. `desktop/scripts/check-boundaries.mjs` enforces `LEGACY_FILE_CAP = 0`, zero cycles, zero feature bypasses, zero `@ts-ignore`, zero new `as any`, zero unallowlisted raw `fetch`/`WebSocket`, and zero placeholder handlers.
4. **Single viewport surface**: only `VideoViewport.tsx` and `src/viewport/` touch raw GPU frame textures.
5. **Pure core & zero-panic contracts**: `editor-core` is pure, `napi` stays in `editor-bridge`/`editor-addon`, mutable statics are allowlisted, direct `.create_texture(` calls outside audited modules are forbidden, non-test `unwrap_used`/`expect_used`/`panic` are denied workspace-wide, and every source file is mapped in [`ORIGINS.md`](../ORIGINS.md).
6. **Permissive dependencies only**: every external resolved crate must satisfy permissive SPDX licences (exceptions listed in `xtask`); C++ pins in `scripts/ocio-libs.sh` must match [`THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md).

## Headless MCP server (`desktop/packages/mcp-server`)

English-only stdio server exposing 7 native Rust tools (zero external `ffmpeg`/`ffprobe`/`librosa`):

| Tool | Role |
|---|---|
| `catalog` | Lists capabilities, commands, and parameter schemas (`editor catalog`). |
| `search` | Searches capabilities, synonyms, and editing/export guides. |
| `probe` | Inspects media metadata (`editor probe`). |
| `beats` | Detects music beats via native 16 kHz PCM decode and inserts sorted markers. |
| `run` | Executes typed `SessionCommand` batches via `editor apply` with `baseRevision` checks. |
| `frame` | Renders any timeline frame and returns inline PNG image content. |
| `export` | Runs native hardware export with frame-range slicing and audio muxing. |

Set `EDITOR_PROJECT=/path/to/project.json` (or pass `projectPath` per call; optional `EDITOR_CLI_BIN` / `EDITOR_ADDON_PATH`).
