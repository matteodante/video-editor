# Architecture

`editor` is organized around strict crate and UI boundaries enforced in code by [`cargo xtask check-boundaries`](../xtask/src/main.rs) and [`desktop/scripts/check-boundaries.mjs`](../desktop/scripts/check-boundaries.mjs).

## Rust Workspace (`crates/`)

| Crate | Purpose |
|---|---|
| `editor-types` | Zero-dependency shared value types (`ColorInfo`, `BlendMode`, `FrameRate`, `Rect`, `PropertyId`, `PropertyValue`, `Transform3D`, `LayerStyle`, `MaskBooleanMode`, error enums). |
| `editor-ffmpeg-sys` | Minimal `bindgen` bindings to the repository's own LGPL FFmpeg 9.0.2 shared build (never links system/Homebrew FFmpeg or `pkg-config`). Its `libavcodec` statically carries pinned `libvpx` (VP9), `dav1d`, `SVT-AV1` and `Opus` (`scripts/ffmpeg-codec-libs.sh`); the crate's tests round-trip each one and check the configuration stays LGPL. |
| `editor-media` | FFmpeg demuxer, packet indexer, hardware/software video & audio decode/encode (`VideoToolbox` / `D3D11VA` / `NVENC`), and O(log N) VFR seek index. Hardware decode always opens FFmpeg's own decoder for the codec (where the hwaccels live); software decode takes FFmpeg's default, `libdav1d` for AV1. |
| `editor-gpu` | `wgpu` Metal (macOS) & DX12 + DXC (Windows) device, 16-bit half-float scene compositor, 50+ GPU effects (four of them, Displacement Map, Set Matte, Compound Blur and Calculations, reading a second layer), six layer styles (`styles/`: Drop Shadow, Inner Shadow, Outer Glow, Inner Glow, Bevel, Stroke; the compositor's layer pass draws a styled picture's composite as it draws the layer, so no styled full-resolution picture is written in between), WGSL transitions, vector optical-flow/blur passes, color conversion + `.cube` 3D LUTs (with optional `R16Uint`/`Rg16Uint` WGSL unpack fallback when `TEXTURE_FORMAT_16BIT_NORM` is absent), waveform/parade/vectorscope scopes, zero-copy surface interop (`IOSurface` / `ID3D11Texture2D` NT handle), and CPU `naga` WGSL/uniform layout test (`tests/wgsl_validate.rs`). |
| `editor-text` | WOFF/SFNT reader, `harfrust` text shaping, `skrifa` glyph outlining, and OS system font scanning. |
| `editor-lottie` | `dotlottie-rs` + ThorVG Lottie vector animation rasterizer. |
| `editor-core` | Pure deterministic core: unified `PropertyRegistry`, authoritative `Session`, modular `commands/`, crash-recovery `journal`, timeline evaluator, speed curves, transforms, expressions, keyframe graph, corner-pin homography, shapes, subtitles, audio mixer planning (a strip graph of root tracks and unlimited submix buses with pre- and post-fader sends, sample-accurate volume and pan automation lanes, and multichannel clip routing), BS.1770-5 loudness metering, schema `2.1` project parser/serializer (`project/io.rs`), layer style evaluation (`timeline/layer_styles.rs`), Precomp Time Remapping (a remapped composition clip and the sound linked to it by `linkedGroupId` stay silent) and Continuous Rasterization canvas sizing (`timeline/precomp.rs`), and content-addressed DAG `render_plan` (`RenderGraph`, whose layer hashes fold in nested canvases and cross-layer effect sources). |
| `editor-engine` | Transport-agnostic `EngineApi` + atomic disk auto-save journal + `StabilizationInspector`, `MemoryBudget` adaptive cache/decoder limits, demand-driven `render_graph/` executor with two-tier VRAM + persistent LRU SSD `disk_cache` (layer styles applied after effects and masks, before the blend mode, in `styles.rs`, and stored in the node cache drawn; cross-layer effect sources drawn with a cycle guard in `layer_inputs.rs`; per-instance nested scenes in `precomp.rs`), playback clock & ahead-queue scheduler, `cpal` 48 kHz lock-free ring-buffer audio mixer + DSP (bus graph with per-strip peak and LUFS meters and live fader moves, decoders opened 2 s ahead on a helper thread, mixing worker under the macOS time-constraint policy with each block a cycle of its own audio work interval (`AudioWorkIntervalCreate`), biquad EQ, WSOLA stretch, pitch shift, ducking), scene frame drawer, and hardware export pipeline. |
| `editor-cli` | Standalone CLI binary (`editor`) for probing media (`probe`), executing typed project commands (`apply`), querying capabilities (`catalog`), rendering media frames (`frame`) or timeline frames (`render --frame`), exporting video (`export`, which reports the mix's BS.1770 integrated loudness and true-peak), metering a file's loudness after BS.1770-5 Annexes 1 and 2 (`loudness`), and benchmarking pipelines. |
| `editor-bridge` | N-API binding surface connecting the Rust engine and keyed viewport streams (`program`, `source`, `trim-in`, `trim-out`, `multicam`, `second-monitor`, `scopes`) to Node/Electron worker processes. |
| `editor-addon` | Native `.node` shared-library wrapper over `editor-bridge` loaded by Electron's engine utility process and headless MCP server. |

## Boundary Invariants

1. **Zero Platform Leaks Outside `editor-gpu`**: `objc2*`, `windows*`, `wgpu-hal`, `metal`, `core-video`, and `io-surface` may only be imported in `crates/editor-gpu/src/interop/` and `crates/editor-gpu/src/viewport/`. Presentation handles (`IOSurfaceRef`, `CreateSharedHandle`, `sharedTexture`, `ntHandle`) never cross into `editor-core`, render passes, or decoders (save decoder-to-engine D3D11/D3D12 handle sharing inside `interop/d3d11.rs`).
2. **Scoped `unsafe`**: `unsafe` blocks are permitted only inside `editor-ffmpeg-sys`, FFI wrappers in `editor-media`, and GPU/platform interop modules in `editor-gpu`.
3. **HostBridge UI Separation**: `desktop/packages/editor-ui` and `desktop/packages/host-bridge` cannot import `electron`, Node built-ins (`fs`, `child_process`), or Electron IPC globals. Only `desktop/packages/electron-main` and app `electron/` entrypoints talk to OS APIs. Enforced via TypeScript Compiler API AST in `desktop/scripts/check-boundaries.mjs` (`LEGACY_FILE_CAP = 0`, zero runtime cycles, zero cross-feature `deps/` bypasses, zero `@ts-ignore`, zero new `as any`, zero new raw `fetch`/`WebSocket` outside the 14-file ratchet `RAW_NETWORK_ALLOWLIST`, and zero placeholder handlers).
4. **Single Viewport Surface**: Inside `editor-ui`, only `VideoViewport.tsx` and `src/viewport/` touch raw GPU frame textures (`sharedTexture`, `VideoFrame`, `importExternalTexture`, `getContext('webgpu')`).
5. **Pure Core & Zero Panic Contracts**: `editor-core` is strictly pure (zero `std::fs`/`std::net`/`std::process`/`std::thread`/`tokio`), `napi` is confined to `editor-bridge`/`editor-addon`, mutable statics are allowlisted, non-test `.create_texture(` calls outside audited init/pool/upload modules in `editor-engine`/`editor-gpu` are forbidden, workspace `[workspace.lints.clippy]` denies non-test `unwrap_used`/`expect_used`/`panic` across all shipping crates (`clippy.toml` permits them inside `#[test]`), and every source file under `crates/`, `desktop/`, `scripts/`, and `xtask/` is mapped in [`ORIGINS.md`](../ORIGINS.md). External or downstream extensions plug in cleanly via `ClipStageProvider`, `ColorSpaceRegistry`, `StabilizationInspector`, and `EditorExtensions` without altering this `AGPL-3.0-or-later` / Commercial core.

## Headless MCP Server (`desktop/packages/mcp-server`)

The English-only stdio MCP server (`desktop/packages/mcp-server/src/index.mjs`) exposes seven deterministic tools backed by native Rust decoding, rendering, and export (zero external `ffmpeg`, `ffprobe`, or `librosa`):

| Tool | Role |
|---|---|
| `catalog` | Lists built-in native capabilities, commands, and parameter schemas from Rust (`editor catalog`). |
| `search` | Searches the capabilities reference, synonyms, and editing/export guides. |
| `probe` | Inspects video, audio, or image metadata natively via the Rust engine (`editor probe`). |
| `beats` | Detects music beats natively via Rust audio decode (`decodeAudioMono16k` / `editor audio-pcm`) and inserts sorted markers via `editor apply`. |
| `run` | Executes typed `SessionCommand` batches (`{ commands }`) against `project.json` via Rust `editor apply` (`Session` + journal/atomic save + rotating `backups/`). |
| `frame` | Renders any integer timeline frame through `editor-addon` / `editor` CLI and returns inline PNG image content. |
| `export` | Runs the native hardware encoder (`hevc`, `h264`, `prores422`, `prores422hq`) with frame-range slicing and audio muxing. |

Set `EDITOR_PROJECT=/path/to/project.json` before starting the MCP stdio server (or pass `projectPath` explicitly to `beats`, `run`, `frame`, and `export`; optionally set `EDITOR_CLI_BIN` or `EDITOR_ADDON_PATH`).
