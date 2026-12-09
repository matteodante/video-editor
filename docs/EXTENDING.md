# Extending `video-editor`

`video-editor` is dual-licensed (`AGPL-3.0-or-later` + Commercial). Instead of a runtime dynamic-plugin loader with an unstable C ABI, it exposes **compile-time typed extension points** across Rust (`editor-gpu`, `editor-engine`, `editor-bridge`) and TypeScript (`@editor/host-bridge`). Downstream applications compose custom color transforms, pre-composite GPU stages, inspector panels, and cloud workflows in their own repository without patching core shaders or breaking package boundaries.

For example, a downstream `AGPL-3.0-or-later` or commercially licensed desktop application can embed this core unmodified and plug in native stabilization, camera log color transforms, and custom workflows at the composition root.

## 1. Custom Input Color Spaces (`InputColorSpace` + `ColorSpaceRegistry`)

Defined in `crates/editor-gpu/src/input_color.rs` and registered via `editor_bridge::register_color_space`.

Implement `InputColorSpace` to convert any camera log or HDR encoding into the engine's `Rgba16Float` display-referred working space before LUTs, color wheels, and effects run:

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

## 2. Custom Pre-Composite GPU Video Stages (`ClipStageProvider`)

Defined in `crates/editor-engine/src/scene.rs` and registered via `editor_bridge::register_clip_stage_provider`.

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
| `brand` | Custom `appName`, `Logo` component, `mcpServerName`, CSS theme variables, and extra license notice sections |
| `i18nOverrides` | Per-locale translation overrides merged at runtime via `applyI18nOverrides` |
| `previewOverlays` | Interactive canvas/DOM overlays rendered over `<VideoViewport/>` with exact player/project coordinates and optional `viewportKey` (`'program' \| 'source' \| 'trim-in' \| 'trim-out' \| 'multicam' \| 'second-monitor' \| 'scopes'`) |
| `clipPropertySections` | Additional inspector panels for selected timeline items |
| `mediaLifecycle` | Deletion guards, media hydration, project saver hooks, and bundle export/import extras |
| `animatableProperties` | Custom keyframeable clip properties |
| `colorProfiles` | Extra input color-space options surfaced in the color inspector |
| `telemetry` & `sdk` | Optional opt-in diagnostics and custom host callbacks (`createShadowApi`, `setStabilization`, `dispatchCommand`, `onSessionDelta`, `onInstall`) for the scripting/SDK layer |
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

## 4. Electron Shell & MCP Configuration

Downstream desktop shells call `launchDesktopShell` from `@editor/electron-main/app-shell` and supply host-level options without modifying core shell code:

- `appTitle`, `scheme`, `addonPath`: application window title, custom URL scheme, and native `.node` addon path.
- `cloudOrigin`, `cloudForwardedHeaders`, `aiServiceName`: optional remote API origin, forwarded headers, and service display name.
- `enableAgentSetupMenu`: enables the native `AI Agents` top-level application menu (enabled in `apps/standalone/electron/main.ts`, omitted when a downstream shell manages agent setup inside the app).

For headless agent integrations, `@editor/mcp-server` reads `MCP_SERVER_NAME` from the environment (direct server invocations default to `editor`, while the standalone launcher sets `video-editor`) alongside `EDITOR_*` binary, addon, media, and project paths.

## Boundary Verification

After adding or modifying extensions inside this repository, run the automated boundary checks to confirm package isolation, scoped `unsafe`, and `HostBridge` separation:

```sh
cargo xtask check-boundaries
npm --prefix desktop run check
```
