# Video Editor 2.1 User Guide

Practical reference for editing, grading, compositing, mixing, and exporting in the native macOS and Windows desktop application.

## 1. Workspaces & Icon-Tab Inspector

- **Built-in Workspaces:** Switch between **Edit** (`Alt+1`), **Color** (`Alt+2`), **Motion** (`Alt+3`), and **Audio**, or open the **Workspaces** dialog to save custom dock layouts, reset defaults, or enable **Second-Monitor Transmit** on an external display.
- **Icon-Tab Inspector:** Selecting a clip opens the right-hand inspector with compact icon tabs showing only the groups relevant to the selected layer(s): **Transform** (including **Fit** for video and image layers: `contain` default letterbox in 2D and on 3D videos, `cover` center-crop to fill the box, and `stretch` to fill without preserving aspect ratio — plain 3D images without an explicit `fit` keep filling their box as `stretch` until `fit` is set; and **Cropping** on the layer's transform box with edge feathering and keyframable `cropLeft`/`cropRight`/`cropTop`/`cropBottom`/`cropSoftness` lanes for `text`, `shape`, `composition`, `image`, and `video` layers in 2D and 3D), contextual **Content**, **Effects**, **3D / VFX** (Scene 3D, Particles, Tracking & Warp, and Expression Controls), **Motion**, and **Audio**. Editing a shared field across a multi-selection updates all selected clips atomically.
- **Persistent SSD Disk Cache:** Cached renders persist across sessions on disk with automatic LRU eviction and can be cleared safely without touching source media.
- **10 Languages & Customizable Palette:** Switch UI language in the top bar or **Settings** (`EN`, `IT`, `ES`, `FR`, `DE`, `PT-BR`, `TR`, `JA`, `KO`, `ZH`), and customize the interface palette under **Settings → Appearance** (built-in dark presets plus custom surface and accent pickers with automatic contrast).

## 2. Editorial, 3-Point Editing, Trim & Multicam

- **Source Monitor & 3/4-Point Editing:** Double-click media to open the GPU Source Monitor, mark Source In/Out (`I`/`O`), set track targeting and sync locks, and run **Insert** or **Overwrite** edits (including `fitToFill` speed matching when all four points are marked).
- **2-Up Dynamic Trim:** Use the **Trim** (`T`), **Slip** (`Y`), and **Slide** (`U`) tools for live 2-up Ripple, Roll, Slip, and Slide trims with automatic transition handle repair and undoable history.
- **J/K/L Shuttle & Reverse Audio:** Shuttle forward or reverse (`J`/`K`/`L`) with reverse audio scrubbing and decoded GOP caching for fast backward trim responsiveness.
- **Multicam:** Select multiple camera angles in the Media Library or timeline, open **Multicam**, sync by audio waveform FFT or timecode, cut live in the 2×2 or 3×3 grid viewport, and **Flatten** losslessly when finished (full undo/redo supported).
- **Local Transcription & Text-Based Cuts:** Download the opt-in Whisper base model once in **Settings / Local AI**, transcribe clips locally, edit by deleting sentences or pauses directly from the transcript (rippling synced audio and selected tracks), and export captions as `.srt`, `.vtt`, or `.ass`.

## 3. Color, OpenColorIO ACES 2.0, HDR & Secondary Grading

- **OpenColorIO & Working Format:** In **Project Settings → Color Management**, choose a pinned built-in ACES 2.0 config (`studio` or `cg`) or a local `.ocio` file, pick your working space, display, SDR view, and optional HDR view, and optionally switch the compositor to **`float32` (`Rgba32Float`)** scene-linear precision.
- **HDR Viewport & Export:** Enable the preview **HDR** toggle on macOS EDR or Windows scRGB displays to monitor PQ/HLG output directly; non-HDR displays and media viewers tone-map cleanly via BT.2390.
- **Primary & Secondary Grading:** In the **Color** workspace (`Alt+2`), grade with Color Wheels, RGB/Luma Curves, **Hue Curves** (Hue vs Hue, Hue vs Sat, Hue vs Lum, Lum vs Sat), `.cube` 3D LUTs, Power Windows, and **Shot Color Match** (pick a reference clip/frame to match automatically).
- **Keying:** Use the upgraded **Chroma Key** and **Luma Key** effects with matte preview and spill suppression in the Roto/Keyer inspector section.
- **GPU Scopes:** Monitor Waveform, RGB Parade, Vectorscope, and Histogram in real time.

## 4. 2.5D/3D Compositing, Lights, Particles, Tracking & Warp

- **3D Layers, Cameras, Lights & Materials:** Open the **3D / VFX** inspector tab and enable **3D Layer** in the Scene 3D section to edit Z-position, X/Y/Z orientation, and rotation. Images with alpha channels blend in depth-sorted order without occluding layers behind them, and 3D layers render with hardware mipmaps plus trilinear and anisotropic filtering to stay crisp at oblique angles and distances. Add **1-node or 2-node Cameras** with Depth of Field bokeh, switch viewport camera angles (Active Camera, Top, Left, Custom View), add **Directional, Point, Spot, or Ambient Lights** with per-light shadow maps up to 4096px (`shadowResolution`, pass `0` to reset to automatic 1024; each shadow-casting light allocates its own depth map at its requested size), camera-fitted directional shadow bounds (`shadowFitCamera`, enabled by default on newly created lights and opt-in for saved files that omit it), distance-growing PCSS soft shadows (`shadowLightSize` alongside `shadowDiffusion`), and keyframable light position (`x`/`y`/`z`/`lightPosition`), target (`lightTarget`/`lightTargetX`/`Y`/`Z`), direction (`lightDirection`/`lightDirectionX`/`Y`/`Z`), color (`lightColor`; light colours are sRGB picks, decoded to linear when `linearShading` is enabled or converted to the working space when colour-managed), intensity (`lightIntensity`), and cone (`lightConeAngle`, `lightConeFeather`), and configure composition-wide **3D Scene** options (`scene3d` / `setScene3dSettings`, applied per composition — non-collapsed nested 3D compositions use their own cameras, lights, and `scene3d`, while `collapseTransformations` precomps join their parent's 3D scene; **behavior change:** nested, non-collapsed compositions containing 3D layers previously rendered flat in 2D and now render in 3D, so existing projects with such precomps change on purpose): **Linear-Light Shading** (`linearShading`) so multiple lights add and fall off physically in linear light, camera-tied **3D Sky** (`sky`: solid color, horizon gradient, or equirectangular image; missing or unloaded image media warns and falls back to solid `sky.color`), **Distance Fog** (`fog`: linear or exponential with color, start, and end; off by default), and **3D Motion Blur** (`motionBlur`: `shutterDegrees`, `shutterPhase` which re-centers to `-shutterDegrees / 2` when omitted and previously centered, export `samples` 2–64, separate `previewSamples` 1–64, and `accumulateDof`; off by default) which evaluates keyframes, expressions, links, cameras, lights, and nested compositions at fractional sub-frame times (videos keep whole frames) and averages in linear-light `Rgba32Float`, optionally jittering the lens for accumulation Depth of Field bokeh. When an enclosing composition is already sampling sub-frame motion blur, nested 3D compositions evaluate once per parent sample at the parent's fractional sub-frame time rather than multiplying `N × M` samples, so animations inside nested precomps still blur smoothly across the parent's shutter; 3D render requests that exceed the GPU working-set limit return an error instead of silently lowering quality. Flat 3D layers (`image`, `video`, `text`, `shape`, `composition`, non-extruded and non-glTF) also support per-layer **3D Material** (`material3d` / `setMaterial3d`): toggle `acceptsLights`, `castsShadows`, `receivesShadows`, `shadowStrength` (0–100%), `metallic`, `roughness`, and Fresnel environment `reflection` (so translucent glass panels catch grazing reflections on a single layer) using the same vocabulary as extruded faces.
- **3D Motion Blur vs Optical-Flow Vector Blur:** Use **3D sub-frame motion blur** (`scene3d.motionBlur`) for UI mockups, text, cursors, graphics, animated cameras, and lit/shadowed 3D compositions: it evaluates exact sub-frame geometry with zero static-edge smear and exact linear-light N-sample coverage even on small fast-moving cursors (`~11.6 ms/frame` at 4 preview samples and `~42 ms/frame` at 16 export samples for 20 layers at 1080p). Use **optical-flow vector blur** (`motionBlur` on video clips, `~2.9 ms/frame` at 1080p) for live-action camera footage where sub-frame geometry is unavailable; forward-backward confidence gating, static occlusion vetoes, and nearest-texel velocity edge protection keep static UI text next to moving panels crisp (`0` smeared pixels, max error `0.0002`, down from `0.17`–`0.51`), though optical flow fundamentally cannot track tiny objects jumping farther than their own width (such as a `10 px` cursor jumping `22 px/frame`, which receives `0 px` of optical-flow blur).
- **3D Extrusion & glTF 2.0:** Extrude text and vector shapes with bevel depth and PBR materials, or import `.glb`/`.gltf` 3D models with studio IBL lighting. By default extrusion grows symmetrically in both directions from the layer plane (`direction: "both"`, spanning `[-depth/2, +depth/2]`); set `direction` to `"back"` to keep the front cap flush on `z = 0` and extrude into `+Z` (away from the camera), or `"front"` to keep the back cap on `z = 0` and extrude toward `-Z` (toward the camera).
- **GPU Particle System:** Attach a 3D particle emitter in the **Particles** section inside **3D / VFX** (up to 50k GPU-simulated particles with deterministic frame-accurate seeking).
- **2D, Planar, Mask & 3D Camera Tracking:** Open **Tracking & Warp** inside **3D / VFX** to run 2D point tracking, 4-corner planar tracking, or mask tracking and bind results to layers or Corner Pin. Run the **3D Camera Tracker** to solve camera motion via pure-Rust SfM and spawn a tracked 3D camera + ground-plane target layers.
- **Warp & Deformation:** Place **Puppet Pins** directly in the viewport for ARAP mesh deformation, or add **Mesh Warp**, **Bezier Warp**, and **Liquify** GPU effects.

## 5. Text Animators, Shapes, Expressions & Templates

- **Text Properties, Font Weights & Padding:** Text and subtitle layers default to `textPadding: 16` (16 px of inner padding on each side of the text box; set `textPadding: 0` when aligning text flush to a container edge). `fontWeight` accepts `"normal"`, `"medium"`, `"semibold"`, `"bold"` or CSS numeric weights `100`–`900` (number or string): `400`→`normal`, `500`→`medium`, `600`→`semibold`, `700`→`bold`; `100`–`300` map to `normal` (400) and `800`–`900` map to `bold` (700) with a project warning, and saving writes the canonical weight name.
- **Text Animators & Text-on-Path:** Add stackable **Text Animators** with Range or Wiggly selectors driving per-character position, scale, rotation, opacity, color, and blur, or attach titles to a Bezier path. Full HarfBuzz shaping handles Unicode BiDi, Arabic, CJK, variable fonts, and color emoji.
- **Procedural Shapes & Auto-Orient:** Stack **Trim Paths**, **Repeater**, **Taper**, **Wiggle**, and **Boolean Merge Paths** operators on vector shapes, import **SVG** files natively as crisp vector-rasterized image layers (offline, no external references, auto-rasterized up to 4096 px when scaled up; `<text>` elements in SVGs are not rendered offline and trigger a probe/import warning — convert text to outlines/paths before importing), and enable **Auto-Orient Along Path** on animated motion paths.
- **Graph Editor, Expressions & Templates:** Edit keyframes in the **Value Graph** and **Speed Graph**, write After Effects–compatible expressions (`wiggle`, `loopOut`, `valueAtTime`, `sourceRectAtTime`, `toComp`, Expression Controls), and promote composition controls into reusable **Motion Graphics Templates**.

## 6. Audio Mixer, DSP, Voice Isolation & Plugins

- **Track Mixer:** Open the **Audio Mixer** to route tracks into **Submix Buses**, configure pre/post-fader **Sends**, record **Volume/Pan Automation**, map multichannel clip channels onto mono/stereo tracks, and monitor **ITU-R BS.1770-5 LUFS** loudness and true-peak meters.
- **8-Stage DSP & Voice Isolation:** Each mixer strip provides an 8-stage DSP rack (EQ, compressor, gate, limiter, de-esser, loudness normalize) plus local **Voice Isolation** for dialogue cleanup.
- **Third-Party Plugins:** Open **Plugins** in the toolbar to scan and manage:
  - **CLAP / VST3 / AudioUnit** audio insert plugins (crash-isolated out-of-process with automatic latency compensation / PDC and native plugin UIs).
  - **OpenFX 1.5** GPU/CPU video effects (crash-isolated out-of-process over shared memory).
  - **Sandboxed WASM** effects (loaded via `wasmtime` with zero filesystem or network access).

## 7. Interchange, Collect Project Files, Render Queue & Export

- **Editorial Interchange:** Use **File / Interchange** (or `editor interchange export|import`) to exchange timelines with other NLEs via **OpenTimelineIO (`.otio`)**, **Final Cut Pro XML 1.10 (`.fcpxml`)**, **CMX 3600 EDL (`.edl`)**, and **audio-stem AAF (`.aaf`)**, or run [`scripts/ae-export-bridge.jsx`](../scripts/ae-export-bridge.jsx) in After Effects (CS6–CC 2026) to import an **After Effects ExtendScript JSON** bridge export (not direct binary `.aep` open).
- **Collect Project Files:** Archive or move a project cleanly with **Collect Project Files** (copies used media, LUTs, fonts, and project JSON into a self-contained folder with relative paths).
- **Render Queue & Delivery Codecs:** Open **Export** (`Ctrl/Cmd+Shift+E`) to render immediately or **Add to Render Queue** (persists across launches, supports pause/resume/retry and marker-based segment splitting). Supported outputs include:
  - **Delivery:** 10-bit HEVC Main 10 (SDR + HDR PQ/HLG), H.264, AV1 (NVENC / SVT-AV1).
  - **Mastering & Alpha:** Apple ProRes 422 / 422 HQ / **ProRes 4444** (10-bit alpha, macOS), **WebM VP9 Alpha** (with Opus audio), **Avid DNxHR** HQ / HQX / 444.
  - **Image Sequences:** **OpenEXR** (`16f`/`32f` RGBA) and **PNG** (`8`/`16`-bit RGBA) with optional WAV audio sidecar.
  - **Audio:** AAC, Opus, PCM 16-bit / 24-bit, or None.

## 8. Essential Keyboard Shortcuts

| Action | Shortcut |
|---|---|
| Play / Pause | `Space` |
| Shuttle Reverse / Stop / Forward | `J` / `K` / `L` |
| Previous / Next Frame | `Left` / `Right` |
| Mark In / Out | `I` / `O` |
| Selection / Trim / Razor / Rate Stretch / Slip / Slide | `V` / `T` / `C` / `R` / `Y` / `U` |
| Split at Playhead / Ripple Delete | `Alt+C` / `Ctrl+Delete` (`Cmd+Delete`) |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Shift+Z` (`Cmd+Z` / `Cmd+Shift+Z`) |
| Add Marker / Prev / Next Marker | `M` / `[` / `]` |
| Edit / Color / Motion / Audio Workspaces | `Alt+1` / `Alt+2` / `Alt+3` / Workspace bar |
| Open Export Dialog | `Ctrl+Shift+E` (`Cmd+Shift+E`) |
