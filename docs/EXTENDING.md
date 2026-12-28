# Extending `video-editor`

`video-editor` is dual-licensed (`AGPL-3.0-or-later` + Commercial). It exposes **compile-time typed extension points** across Rust (`editor-gpu`, `editor-engine`, `editor-bridge`) and TypeScript (`@editor/host-bridge`) for downstream host applications, alongside **crash-isolated and sandboxed runtime plugin hosts** (OpenFX 1.5, WebAssembly, CLAP/VST3/AU audio plugins, and an After Effects ExtendScript JSON bridge) for end-user effects and audio processing.

For example, a downstream `AGPL-3.0-or-later` or commercially licensed desktop application can embed this core unmodified and plug in native stabilization, camera log color transforms, and custom workflows at the composition root.

## 1. Custom Input Color Spaces (`InputColorSpace` + `ColorSpaceRegistry`)

Defined in `crates/editor-gpu/src/input_color.rs` and registered via `editor_bridge::register_color_space`.

Implement `InputColorSpace` to convert any camera log or HDR encoding into the engine's working format (`Rgba16Float`, or `Rgba32Float` in a `float32` project) before LUTs, color wheels, and effects run:

```rust
use editor_gpu::color::InputColorSpace;
use std::sync::Arc;

pub struct MyCameraLog;

impl InputColorSpace for MyCameraLog {
    fn id(&self) -> &'static str {
        "my-camera-log"
    }

    fn display_name(&self) -> &'static str {
        "My Camera Log"
    }

    fn wgsl_transform_fn(&self) -> &'static str {
        r#"
fn transformInput(c: vec3f) -> vec3f {
    // Runs on Rgba16Float textures inside the GPU staging shader.
    return max(pow(c, vec3f(0.45)), vec3f(0.0));
}
"#
    }

    fn cpu_reference(&self, rgb: [f64; 3]) -> [f64; 3] {
        rgb.map(|v| v.max(0.0).powf(0.45))
    }
}

pub fn init_addon() {
    editor_bridge::register_color_space(Arc::new(MyCameraLog));
}
```

`ColorSpaceRegistry` compiles your WGSL snippet directly into the staging shader and pairs it with `cpu_reference` for unit-test verification.

`wgsl_transform_fn` returns `&str`, so a space may also build its WGSL once and hold it. `target()` says what `transformInput` gives: `InputTarget::DisplayReferred` (the default, display codes such as sRGB, as above) or `InputTarget::SceneLinear`. In a colour-managed project (below), display-referred output enters the working space through the config's sRGB display space like every other SDR layer; scene-linear output is taken as already in the working space.

### Colour-managed projects (OpenColorIO)

A project's `metadata.colorManagement` (`config`, `workingSpace`, `display`, `view`, `hdrView`; set with the `setProjectMetadata` command) switches it to scene-linear compositing through `crates/editor-color` (static OpenColorIO) and `crates/editor-engine/src/color_kit.rs`. Every transform runs as a baked 65³ 3D LUT texture.

- `config` is a built-in config pinned by its versioned URI (`ocio://studio-config-v4.0.0_aces-v2.0_ocio-v2.5`, `ocio://cg-config-v4.0.0_aces-v2.0_ocio-v2.5`), never `ocio://default` or a `-latest` alias, or the absolute path of a `.ocio` file.
- `workingSpace` must be a colour space of the config, and `view` a view of `display`.
- SDR layers enter through the config's `sRGB - Display` space (or `sRGB Encoded Rec.709 (sRGB)`).
- Where the config defines the `Rec.2100-PQ - Display` space and display, PQ video enters as its own BT.2020 codes, and the viewport's HDR mode and PQ export render through that display under `hdrView`. The HDR mode shows those codes as extended-range sRGB with SDR white at the level that keeps mid grey where the SDR view puts it. `Rec.2100-HLG - Display` does the same for HLG.
- Without `colorManagement` nothing is baked and frames are byte-identical to an unmanaged build.

The host bridge's `color.describeConfig(config)` lists a config's working spaces, displays and views, and whether it supports PQ and HLG.

## 2. Custom Pre-Composite GPU Video Stages (`ClipStageProvider`)

Defined in `crates/editor-engine/src/scene/` and registered via `editor_bridge::register_clip_stage_provider`.

A `ClipStageProvider` intercepts decoded `Rgba16Float` source frames in both real-time playback and export, runs custom `wgpu` compute or render passes on the shared `Gpu` device, and returns a transformed `Picture` before optical flow, effects, and compositing execute.

```rust
use editor_engine::scene::{ClipStageProvider, StageOutput, VideoStageRequest};
use editor_gpu::pool::TexturePool;
use std::sync::Arc;

pub struct MyCustomStageProvider;

impl ClipStageProvider for MyCustomStageProvider {
    fn apply_video_stage(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pool: &TexturePool,
        format: wgpu::TextureFormat,
        source_texture: &wgpu::Texture,
        req: &VideoStageRequest<'_>,
    ) -> Result<StageOutput, String> {
        // Inspect req.settings, req.original_path, req.source_frame, req.project_size.
        // Dispatch wgpu passes into a pooled texture or return Ok(None) to pass through.
        let _ = (device, queue, encoder, pool, format, source_texture, req);
        Ok(None)
    }
}

pub fn register_stages() {
    editor_bridge::register_clip_stage_provider(Arc::new(MyCustomStageProvider));
}
```

If your stage also exposes probe metadata or smoothing parameters to the UI, implement `editor_engine::api::StabilizationInspector` (re-exported by `editor_bridge::StabilizationInspector`) and register it with `editor_bridge::register_stabilization_inspector`.

## 3. Typed Desktop UI & SDK Extensions (`EditorExtensions`)

Defined in `desktop/packages/host-bridge/src/extensions.ts`, with typed session commands, deltas, crash-recovery checks, and keyed viewport streams in `desktop/packages/host-bridge/src/session.ts`.

The React editor (`@editor/ui`) accepts an optional `EditorExtensions` object from the host application entrypoint. All slots default to no-ops in the standalone app (`desktop/apps/standalone`):

| Slot | Purpose |
|---|---|
| `appOverlays` | App-level React overlays mounted above the shell (e.g. host license or notice dialogs) |
| `headerActions` | Extra toolbar actions injected into the desktop header |
| `brand` | Custom `appName`, `Logo` component, `mcpServerName`, CSS theme variables, and extra license notice sections |
| `i18nOverrides` | Per-locale translation overrides merged at runtime via `applyI18nOverrides` |
| `previewOverlays` | Interactive canvas/DOM overlays rendered over `<VideoViewport/>` with exact player/project coordinates and optional `viewportKey` (`'program' \| 'source' \| 'trim-in' \| 'trim-out' \| 'multicam' \| 'second-monitor' \| 'scopes'`) |
| `clipPropertySections` | Additional inspector panels for selected timeline items (rendered inside Transform) |
| `clipInspectorTabs` | Dedicated icon tabs added to the clip inspector after 3D (`id`, `labelKey`, `icon`, `sections`, `isShown`, optional `isActive`), persisted as `ext:<id>` per workspace |
| `clipSourceMarks` | Source-frame range marks (`startFrame`, `endFrame`, `label`) drawn as edge strips on timeline clips, mapped through trim, speed curves, and reverse |
| `missingFilesOf` | Reports missing extension-managed files per timeline item (`id`, `label`, `clipName`, optional source-frame range `startFrame`/`endFrame`) for the toolbar missing count and blocking export preflight |
| `clearMediaBoundItemFields` | Returns extension-owned media-bound item fields to clear (or transform box updates) when replacing a clip's media, merged into the single `PatchItems` undo batch |
| `onClipMediaReplaced` | Side-effect callback invoked after a `Replace media...` batch succeeds so extensions can drop runtime overlays, parked jobs, or cached session state for the replaced clips |
| `mediaLifecycle` | Deletion guards, media hydration, project saver hooks, and bundle export/import extras |
| `animatableProperties` | Custom keyframeable clip properties |
| `colorProfiles` | Extra input color-space options surfaced in the color inspector |
| `telemetry` | Optional host diagnostics & privacy hook (`install`, `reportError`, `track`, `trackExportFinished`, `exportedFormat`, `hasPrivacySettings`, `PrivacyPanel`, `AppNotices`); no-op in standalone `video-editor`, which stays 100% offline with zero telemetry |
| `sdk` | Custom host callbacks (`createShadowApi`, `getStabilization`, `setStabilization`, `dispatchCommand`, `onSessionDelta`, `onInstall`) for the scripting/SDK layer |
| `rotoProvider` | Optional custom foreground/background rotoscoping and mask propagation backend (`segmentFrame`, optional `propagate`, model install/status, and cache clearing) |
| `inpaintProvider` | Optional custom object-removal / video inpainting backend (`removeObject`, optional `cancelJob`, local or remote progress reporting) |
| `onSessionDelta` | Optional listener notified on authoritative Rust `SessionDelta` updates |
| `onStartup` | Host initialization callback executed once when the desktop editor starts |

Example composition root in a downstream Electron renderer (`src/main.tsx`):

```tsx
import { mountEditor } from '@editor/ui'
import type { EditorExtensions } from '@editor/host-bridge'

export const customExtensions: EditorExtensions = {
  brand: {
    appName: 'My Studio',
  },
  colorProfiles: {
    profiles: [{ id: 'my-camera-log', label: 'My Camera Log' }],
  },
  clipPropertySections: [MyCustomInspectorSection],
}

mountEditor(customExtensions)
```

## 4. Runtime Plugin Hosts & Bridges

End-user runtime extensions run outside the editor core process or inside a strict sandbox so third-party crashes never destabilize playback or sessions:

- **OpenFX 1.5 Image Effects (`crates/editor-plugins/`, `editor-ofx-worker`):** Discovers standard `.ofx.bundle` directories, isolates each third-party binary in a dedicated `editor-ofx-worker` subprocess communicating over shared-memory `Rgba32Float` frame buffers, and manages worker lifecycle through the process-wide `OfxPluginPool` singleton. If a plugin crashes (`SIGSEGV`/abort), the host recovers cleanly and marks only that effect slot failed.
- **Sandboxed WebAssembly Effects (`crates/editor-plugins/`, `wasmtime`):** Loads portable `.wasm` image effect modules via `WasmPluginPool` with **zero WASI**, zero filesystem/network/clock capabilities, and strict per-frame fuel and linear-memory caps.
- **CLAP / VST3 / AudioUnit Audio Plugins (`crates/editor-audio-host/`, `editor-audio-worker`):** Scans and hosts CLAP 1.2, VST3 (`>= 3.8.0` MIT), and macOS AudioUnit inserts out-of-process over lock-free shared-memory audio rings with automatic per-bus Plugin Delay Compensation (PDC), parameter automation, and optional native plugin editor windows.
- **After Effects ExtendScript Bridge (`crates/editor-core/src/interchange/ae_bridge/`):** Imports structured JSON compositions exported by the bundled ES3 `ae-export-bridge.jsx` script (layers, transforms, keyframes, masks, text, expressions, and solids) directly into schema `2.1` projects via `editor interchange import` or the desktop Interchange dialog.

## 5. Electron Shell & MCP Configuration

Downstream desktop shells call `launchDesktopShell` from `@editor/electron-main/app-shell` and supply host-level options without modifying core shell code:

- `appTitle`, `scheme`, `addonPath`, `windowsAppUserModelId`: application window title, custom URL scheme, native `.node` addon path, and Windows AUMID.
- `offlineOnly`, `disabledOptionalFeatures`, `localModelsDir`, `localModelSha256`: `HostBridge.networkPolicy` and local SHA-256 verified model-pack rules (`LocalPackOptions`; standalone builds keep network access disabled by default).
- `authorizeOperation`, `wrapSave`, `onReady`: `OperationPolicy` hooks for host-level gating of mutating workspace/export/edit operations and extra IPC registration.
- `openWorkspace`, `validateSessionPath`, `developmentExamples`: workspace bootstrap, session path validation, and non-packaged example library root.
- `cloudOrigin`, `cloudForwardedHeaders`: optional remote API origin and forwarded headers for commercial host shells.
- `enableAgentSetupMenu`: enables the native `AI Agents` top-level application menu (enabled in `apps/standalone/electron/main.ts`, omitted when a downstream shell manages agent setup inside the app).

For headless agent integrations, `@editor/mcp-server` reads `MCP_SERVER_NAME` from the environment (direct server invocations default to `editor`, while the standalone launcher sets `video-editor`) alongside `EDITOR_*` binary, addon, media, and project paths.

## Boundary Verification

After adding or modifying extensions inside this repository, run the automated boundary checks to confirm package isolation, scoped `unsafe`, and `HostBridge` separation:

```sh
cargo xtask check-boundaries
npm --prefix desktop run check
```
