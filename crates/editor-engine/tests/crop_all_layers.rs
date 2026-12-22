#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

//! GPU pixel verification for Item 8: crop on every visual layer kind (`text`, `shape`,
//! `composition`, `image`, `video`), in both 2D and 3D, via both static `crop` and keyframed
//! `cropRight` lanes, plus round-trip persistence and 1080p 20-layer cost.

mod support;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use editor_core::commands::{Command, CropPatch};
use editor_core::compose::text_style_at;
use editor_core::project::{Project, SCHEMA_VERSION};
use editor_core::session::Session;
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, TextKit, VideoKit, place, place_text};
use editor_engine::video::Videos;
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::text::TextPainter;
use editor_gpu::working::WorkingFormat;
use editor_types::text::TextPaint;
use serde_json::{Value, json};
use support::{INTER_BOLD, closed_book};

const W: u32 = 320;
const H: u32 = 180;
const BG_HEX: &str = "#081020";
const BG_RGB: [u8; 3] = [8, 16, 32];

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn solid_rgba(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut buf = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        buf.extend_from_slice(&rgba);
    }
    buf
}

fn readback_rgba8(gpu: &Gpu, tex: &wgpu::Texture, w: u32, h: u32) -> Vec<u8> {
    let bytes_per_row =
        (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("crop-readback"),
        size: u64::from(bytes_per_row) * u64::from(h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        let src = &mapped[y * bytes_per_row as usize..y * bytes_per_row as usize + w as usize * 4];
        out[y * w as usize * 4..(y + 1) * w as usize * 4].copy_from_slice(src);
    }
    drop(mapped);
    buf.unmap();
    out
}

fn region_max_diff_from_bg(rgba: &[u8], w: u32, x0: u32, x1: u32, y0: u32, y1: u32) -> u8 {
    let mut max_d = 0u8;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * w + x) * 4) as usize;
            let d = rgba[i]
                .abs_diff(BG_RGB[0])
                .max(rgba[i + 1].abs_diff(BG_RGB[1]))
                .max(rgba[i + 2].abs_diff(BG_RGB[2]));
            max_d = max_d.max(d);
        }
    }
    max_d
}

fn region_non_bg_count(rgba: &[u8], w: u32, x0: u32, x1: u32, y0: u32, y1: u32) -> usize {
    let mut count = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * w + x) * 4) as usize;
            let d = rgba[i]
                .abs_diff(BG_RGB[0])
                .max(rgba[i + 1].abs_diff(BG_RGB[1]))
                .max(rgba[i + 2].abs_diff(BG_RGB[2]));
            if d > 18 {
                count += 1;
            }
        }
    }
    count
}

fn render_project(
    gpu: &Gpu,
    project: &Project,
    pictures: &HashMap<String, (Picture, (u32, u32))>,
    videos: Option<&Videos>,
    is_3d: bool,
) -> Vec<u8> {
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let book = closed_book(&[INTER_BOLD]);
    let text_painter = RefCell::new(TextPainter::new(&gpu.device, format));
    let no_retouch = |_: &mut TextPaint| {};
    let text_kit = TextKit {
        queue: &gpu.queue,
        fonts: &book,
        painter: &text_painter,
        place: &place_text,
        retouch: &no_retouch,
        animate: &text_style_at,
    };
    let pic_lookup = |id: &str| pictures.get(id).map(|(p, sz)| (p, *sz));
    let frames =
        |e: &mut wgpu::CommandEncoder, l: &str, m: &str, s: f64| videos.unwrap().frame(e, l, m, s);
    let video_kit = videos.map(|_| VideoKit {
        frames: &frames,
        frame_from_path: None,
        original_path: None,
        resolved_path: None,
        stages: None,
        queue: None,
        retime: None,
        require_providers: false,
    });
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project,
        pictures: &pic_lookup,
        place: &place,
        text: Some(&text_kit),
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: video_kit.as_ref(),
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };

    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("crop-target"),
        size: wgpu::Extent3d {
            width: project.width,
            height: project.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });

    let size = (project.width, project.height);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let mut cache = Scene3dAssetCache::default();
    let placed = if is_3d {
        let renderer = Scene3dRenderer::new(
            &gpu.device,
            format,
            WorkingFormat::Float16,
            compositor.pool().clone(),
        );
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut encoder,
            0,
            size,
            true,
            Scene3dViewOptions::default(),
        )
        .expect("3D render");
        placed
    } else {
        drawer.layers(&mut encoder, 0).expect("2D render")
    };
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut encoder, &target, &resolved, OutputTarget::Sdr)
        .expect("composite");
    gpu.queue.submit([encoder.finish()]);
    if let Some(v) = videos {
        v.retire(&gpu.queue);
    }
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    drop(resolved);
    drop(placed);
    cache.clear();
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak detected");
    readback_rgba8(gpu, &target, project.width, project.height)
}

#[derive(Clone, Copy)]
enum CropMode {
    None,
    StaticRightHalf,
    KeyframedRightHalf,
}

fn build_layer_item(kind: &str, mode: CropMode, is_3d: bool, with_text_bg: bool) -> (Value, Value) {
    let mut item = match kind {
        "text" => {
            let mut obj = json!({
                "id": "layer",
                "type": "text",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 30,
                "text": "MMMMMMMM",
                "fontSize": 34,
                "fontFamily": "Inter",
                "fontWeight": "bold",
                "color": "#ff3838",
                "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 }
            });
            if with_text_bg {
                obj["backgroundColor"] = json!("#f0dc40");
            }
            obj
        }
        "shape" => json!({
            "id": "layer",
            "type": "shape",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 30,
            "shapeType": "rectangle",
            "fillColor": "#e84848",
            "fillEnabled": true,
            "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 }
        }),
        "composition" => json!({
            "id": "layer",
            "type": "composition",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 30,
            "compositionId": "sub",
            "compositionWidth": 200,
            "compositionHeight": 100,
            "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 }
        }),
        "image" => json!({
            "id": "layer",
            "type": "image",
            "mediaId": "img",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 30,
            "sourceWidth": 200,
            "sourceHeight": 100,
            "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 }
        }),
        "video" => json!({
            "id": "layer",
            "type": "video",
            "mediaId": "vid",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 30,
            "sourceWidth": 256,
            "sourceHeight": 144,
            "sourceFps": 30,
            "sourceStart": 0,
            "sourceDuration": 60,
            "speed": 1,
            "fit": "stretch",
            "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 }
        }),
        other => panic!("unexpected kind {other}"),
    };

    if is_3d {
        item["transform3d"] = json!({
            "is3d": true,
            "position": [0, 0, 0],
            "rotation": [0, 0, 0]
        });
        item["material3d"] = json!({
            "acceptsLights": false,
            "receivesShadows": false,
            "castsShadows": false
        });
    }

    let mut keyframes = json!([]);
    match mode {
        CropMode::None => {}
        CropMode::StaticRightHalf => {
            item["crop"] = json!({ "right": 0.5 });
        }
        CropMode::KeyframedRightHalf => {
            let crop_px = if kind == "video" { 128.0 } else { 100.0 };
            keyframes = json!([{
                "itemId": "layer",
                "lanes": [{
                    "property": "cropRight",
                    "keyframes": [{
                        "id": "k0",
                        "frame": 0,
                        "value": crop_px,
                        "easing": "linear"
                    }]
                }]
            }]);
        }
    }

    (item, keyframes)
}

fn build_project_json(kind: &str, mode: CropMode, is_3d: bool, with_text_bg: bool) -> Value {
    let (item, keyframes) = build_layer_item(kind, mode, is_3d, with_text_bg);
    let cameras = if is_3d {
        json!([{
            "id": "cam",
            "name": "Cam",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 30,
            "mode": "twoNode",
            "position": [0, 0, -400],
            "pointOfInterest": [0, 0, 0],
            "focalLengthMm": 50,
            "filmSizeMm": 36
        }])
    } else {
        json!([])
    };
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": format!("crop-{kind}"),
        "name": format!("Crop {kind}"),
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": BG_HEX },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
            "items": [item],
            "cameras": cameras,
            "lights": [],
            "keyframes": keyframes,
            "transitions": [],
            "compositions": [{
                "id": "sub",
                "name": "Sub",
                "width": 200,
                "height": 100,
                "fps": 30,
                "durationInFrames": 30,
                "tracks": [{ "id": "st0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
                "items": [{
                    "id": "sub_fill",
                    "type": "shape",
                    "trackId": "st0",
                    "from": 0,
                    "durationInFrames": 30,
                    "shapeType": "rectangle",
                    "fillColor": "#40d070",
                    "fillEnabled": true,
                    "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 }
                }],
                "keyframes": [],
                "transitions": []
            }]
        }
    })
}

fn make_pictures(gpu: &Gpu) -> HashMap<String, (Picture, (u32, u32))> {
    let mut pictures = HashMap::new();
    let img_rgba = solid_rgba(200, 100, [240, 140, 40, 255]);
    pictures.insert(
        "img".into(),
        (
            Picture::upload(&gpu.device, &gpu.queue, &img_rgba, (200, 100)),
            (200, 100),
        ),
    );
    pictures
}

fn make_videos<'a>(gpu: &'a Gpu, importer: &'a Importer) -> Videos<'a> {
    let clip =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4");
    Videos::new(
        &gpu.device,
        &gpu.queue,
        importer,
        HashMap::from([("vid".into(), clip)]),
    )
}

#[test]
fn crop_2d_all_five_visual_layer_kinds() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(true).expect("GPU");
    let pictures = make_pictures(&gpu);
    let importer = Importer::new(&gpu).expect("video importer");
    let videos = make_videos(&gpu, &importer);

    for (kind, with_text_bg) in [
        ("text", true),
        ("text", false),
        ("shape", false),
        ("composition", false),
        ("image", false),
        ("video", false),
    ] {
        let label = if kind == "text" && !with_text_bg {
            "text_glyphs_only"
        } else {
            kind
        };
        let uncropped_doc = build_project_json(kind, CropMode::None, false, with_text_bg);
        let uncropped_proj = Project::parse(&uncropped_doc.to_string()).expect("parse uncropped");
        let uncropped = render_project(&gpu, &uncropped_proj, &pictures, Some(&videos), false);

        // Box spans x in [60, 260], y in [40, 140]. Check interior left [75, 145] and right [175, 245].
        let left_full = region_non_bg_count(&uncropped, W, 75, 145, 55, 125);
        let right_full = region_non_bg_count(&uncropped, W, 175, 245, 55, 125);
        assert!(
            left_full > 100 && right_full > 100,
            "2D {label} uncropped must paint both halves (left={left_full}, right={right_full})"
        );

        for (mode_name, mode) in [
            ("static_crop", CropMode::StaticRightHalf),
            ("keyframed_cropRight", CropMode::KeyframedRightHalf),
        ] {
            let doc = build_project_json(kind, mode, false, with_text_bg);
            let proj = Project::parse(&doc.to_string()).expect("parse cropped");
            let cropped = render_project(&gpu, &proj, &pictures, Some(&videos), false);

            let left_cropped = region_non_bg_count(&cropped, W, 75, 145, 55, 125);
            let right_max_err = region_max_diff_from_bg(&cropped, W, 175, 245, 55, 125);
            eprintln!(
                "2D {label} {mode_name}: left_px={left_cropped} (uncropped={left_full}), right_max_bg_err={right_max_err}"
            );
            assert!(
                left_cropped > 100,
                "2D {label} {mode_name}: left half must remain visible (left_px={left_cropped})"
            );
            assert!(
                right_max_err <= 2,
                "2D {label} {mode_name}: right half must be cropped to background (max_err={right_max_err})"
            );
        }
    }
}

#[test]
fn crop_3d_all_five_visual_layer_kinds() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(true).expect("GPU");
    let pictures = make_pictures(&gpu);
    let importer = Importer::new(&gpu).expect("video importer");
    let videos = make_videos(&gpu, &importer);

    for kind in ["text", "shape", "composition", "image", "video"] {
        let uncropped_doc = build_project_json(kind, CropMode::None, true, true);
        let uncropped_proj = Project::parse(&uncropped_doc.to_string()).expect("parse 3d");
        let uncropped = render_project(&gpu, &uncropped_proj, &pictures, Some(&videos), true);

        // At z=0 with camera at z=-400 (50mm/36mm), quad covers roughly central [85..235, 52..128].
        let left_full = region_non_bg_count(&uncropped, W, 95, 150, 62, 118);
        let right_full = region_non_bg_count(&uncropped, W, 170, 225, 62, 118);
        assert!(
            left_full > 100 && right_full > 100,
            "3D {kind} uncropped must paint both halves (left={left_full}, right={right_full})"
        );

        for (mode_name, mode) in [
            ("static_crop", CropMode::StaticRightHalf),
            ("keyframed_cropRight", CropMode::KeyframedRightHalf),
        ] {
            let doc = build_project_json(kind, mode, true, true);
            let proj = Project::parse(&doc.to_string()).expect("parse 3d cropped");
            let cropped = render_project(&gpu, &proj, &pictures, Some(&videos), true);

            let left_cropped = region_non_bg_count(&cropped, W, 95, 150, 62, 118);
            let right_max_err = region_max_diff_from_bg(&cropped, W, 170, 225, 62, 118);
            eprintln!(
                "3D {kind} {mode_name}: left_px={left_cropped} (uncropped={left_full}), right_max_bg_err={right_max_err}"
            );
            assert!(
                left_cropped > 100,
                "3D {kind} {mode_name}: left half must remain visible (left_px={left_cropped})"
            );
            assert!(
                right_max_err <= 2,
                "3D {kind} {mode_name}: right half must be transparent revealing background (max_err={right_max_err})"
            );
        }
    }
}

#[test]
fn crop_rotated_and_feathered_text_and_shape() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(true).expect("GPU");
    let pictures = HashMap::new();

    for kind in ["text", "shape"] {
        // Rotated 90 deg: local +X (right) becomes canvas +Y (bottom), so right=0.5 crops bottom half!
        let mut doc = build_project_json(kind, CropMode::StaticRightHalf, false, true);
        doc["timeline"]["items"][0]["transform"]["rotation"] = json!(90);
        let proj = Project::parse(&doc.to_string()).expect("parse rotated 90");
        let px = render_project(&gpu, &proj, &pictures, None, false);
        // Box rotated 90 deg around (160, 90): spans x in [110, 210], y in [-10, 190].
        // Top half y in [10, 75] is visible; bottom half y in [105, 170] is cropped away.
        let top_px = region_non_bg_count(&px, W, 125, 195, 15, 75);
        let bottom_err = region_max_diff_from_bg(&px, W, 125, 195, 105, 165);
        assert!(top_px > 100, "90deg {kind}: top half visible ({top_px})");
        assert!(
            bottom_err <= 2,
            "90deg {kind}: bottom half cropped (err={bottom_err})"
        );

        // Arbitrary 35 deg rotation (outline mask path): local right corner (+80, 0) rotated 35 deg
        // lands at canvas (160 + 65, 90 + 46) = (225, 136); local left corner (-80, 0) lands at (95, 44).
        let mut doc35 = build_project_json(kind, CropMode::StaticRightHalf, false, true);
        doc35["timeline"]["items"][0]["transform"]["rotation"] = json!(35);
        let proj35 = Project::parse(&doc35.to_string()).expect("parse rotated 35");
        let px35 = render_project(&gpu, &proj35, &pictures, None, false);
        let left_rot = region_non_bg_count(&px35, W, 85, 115, 35, 60);
        let right_rot_err = region_max_diff_from_bg(&px35, W, 210, 235, 120, 145);
        assert!(
            left_rot > 40,
            "35deg {kind}: local left corner must stay visible ({left_rot})"
        );
        assert!(
            right_rot_err <= 2,
            "35deg {kind}: local right corner must be cropped (err={right_rot_err})"
        );

        // Feathered crop on text & shape: softness produces an intermediate alpha gradient near x=160.
        let mut doc_f = build_project_json(kind, CropMode::None, false, true);
        doc_f["timeline"]["items"][0]["crop"] = json!({ "right": 0.5, "softness": -0.2 });
        let proj_f = Project::parse(&doc_f.to_string()).expect("parse feathered");
        let px_f = render_project(&gpu, &proj_f, &pictures, None, false);
        let far_left = px_f[((90 * W + 80) * 4) as usize];
        let edge_px = px_f[((90 * W + 152) * 4) as usize];
        let far_right = px_f[((90 * W + 210) * 4) as usize];
        assert!(
            far_left > 180
                && edge_px > BG_RGB[0] + 15
                && edge_px < far_left - 15
                && far_right.abs_diff(BG_RGB[0]) <= 2,
            "feathered {kind}: expected smooth falloff across crop edge (left={far_left}, edge={edge_px}, right={far_right})"
        );
    }
}

#[test]
fn crop_command_roundtrip_and_unchanged_default() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(true).expect("GPU");
    let pictures = HashMap::new();

    for kind in ["text", "shape"] {
        let base_doc = build_project_json(kind, CropMode::None, false, true);
        let mut session = Session::from_json(&base_doc.to_string(), 1).expect("session");
        let before_px = render_project(&gpu, session.project(), &pictures, None, false);

        session
            .apply(
                Command::SetCrop {
                    composition_id: None,
                    item_id: "layer".into(),
                    crop: Some(CropPatch {
                        left: None,
                        right: Some(0.5),
                        top: None,
                        bottom: None,
                        softness: None,
                        refit: None,
                    }),
                },
                None,
            )
            .expect("SetCrop");
        let saved = session.saved_project_json(None, None).expect("save");
        let reloaded = Project::parse(&saved).expect("reload");
        assert_eq!(
            reloaded.layers()[0].crop.and_then(|c| c.right),
            Some(0.5),
            "{kind}: crop.right must survive save and Project::parse reload"
        );
        let cropped_px = render_project(&gpu, &reloaded, &pictures, None, false);
        assert!(
            region_max_diff_from_bg(&cropped_px, W, 175, 245, 55, 125) <= 2,
            "{kind}: reloaded cropped layer must crop right half"
        );

        session.undo(None).expect("undo");
        let undone_px = render_project(&gpu, session.project(), &pictures, None, false);
        assert_eq!(
            before_px, undone_px,
            "{kind}: undo must restore bit-identical uncropped output"
        );
    }
}

#[test]
fn crop_cost_1080p_20_layers() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gpu = Gpu::new(true).expect("GPU");
    let mut pictures: HashMap<String, (Picture, (u32, u32))> = HashMap::new();
    let img = solid_rgba(128, 72, [220, 120, 60, 255]);
    pictures.insert(
        "img".into(),
        (
            Picture::upload(&gpu.device, &gpu.queue, &img, (128, 72)),
            (128, 72),
        ),
    );

    let make_20 = |cropped: bool| {
        let mut items = Vec::new();
        for i in 0..20 {
            let col = (i % 5) as f64 - 2.0;
            let row = (i / 5) as f64 - 1.5;
            let x = col * 320.0;
            let y = row * 220.0;
            let mut item = match i % 3 {
                0 => json!({
                    "id": format!("l{i}"),
                    "type": "text",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "text": "CROP",
                    "fontSize": 32,
                    "fontFamily": "Inter",
                    "fontWeight": "bold",
                    "color": "#ffffff",
                    "backgroundColor": "#3060a0",
                    "transform": { "x": x, "y": y, "width": 240, "height": 120, "rotation": 0, "opacity": 1 }
                }),
                1 => json!({
                    "id": format!("l{i}"),
                    "type": "shape",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "shapeType": "rectangle",
                    "fillColor": "#c04040",
                    "fillEnabled": true,
                    "transform": { "x": x, "y": y, "width": 240, "height": 120, "rotation": 0, "opacity": 1 }
                }),
                _ => json!({
                    "id": format!("l{i}"),
                    "type": "image",
                    "mediaId": "img",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 30,
                    "sourceWidth": 128,
                    "sourceHeight": 72,
                    "transform": { "x": x, "y": y, "width": 240, "height": 120, "rotation": 0, "opacity": 1 }
                }),
            };
            if cropped {
                item["crop"] = json!({ "right": 0.35, "left": 0.1 });
            }
            items.push(item);
        }
        let doc = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "crop-bench",
            "name": "Crop Bench",
            "metadata": { "width": 1920, "height": 1080, "fps": 30, "backgroundColor": BG_HEX },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
                "items": items,
                "keyframes": [],
                "transitions": []
            }
        });
        Project::parse(&doc.to_string()).expect("parse 20-layer")
    };

    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let book = closed_book(&[INTER_BOLD]);
    let text_painter = RefCell::new(TextPainter::new(&gpu.device, format));
    let no_retouch = |_: &mut TextPaint| {};
    let text_kit = TextKit {
        queue: &gpu.queue,
        fonts: &book,
        painter: &text_painter,
        place: &place_text,
        retouch: &no_retouch,
        animate: &text_style_at,
    };
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("crop-bench-1080p"),
        size: wgpu::Extent3d {
            width: 1920,
            height: 1080,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });

    for (label, cropped) in [("uncropped", false), ("cropped", true)] {
        let project = make_20(cropped);
        let pic_lookup = |id: &str| pictures.get(id).map(|(p, sz)| (p, *sz));
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &project,
            pictures: &pic_lookup,
            place: &place,
            text: Some(&text_kit),
            lottie: None,
            transitions: None,
            effects: None,
            pin: None,
            video: None,
            media_paths: None,
            node_cache: None,
            svg_cache: None,
            color: None,
        };
        // Warmup
        for _ in 0..2 {
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let placed = drawer.layers(&mut enc, 0).expect("warmup");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            text_painter.borrow_mut().after_submit();
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        }
        let iters = 8;
        let t0 = Instant::now();
        for _ in 0..iters {
            let mut enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let placed = drawer.layers(&mut enc, 0).expect("bench");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            text_painter.borrow_mut().after_submit();
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);
        eprintln!("ITEM8_BENCH_1080P_20LAYERS {label}: {ms:.2} ms/frame");
        assert_eq!(compositor.pool().live_bytes(), 0, "pool leak in bench");
    }
}
