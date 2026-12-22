#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

//! Integration tests verifying `StaticLayerPictureCache` and `TextPainter` deferred recycling
//! with Item 8 (crop on text/shape/composition root and child layers) and Item 1 (sub-frame 3D
//! motion blur).

mod support;

use std::cell::RefCell;
use std::collections::HashMap;

use editor_core::compose::text_style_at;
use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, TextKit, place, place_text};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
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

fn readback_rgba8(gpu: &Gpu, tex: &wgpu::Texture, w: u32, h: u32) -> Vec<u8> {
    let bytes_per_row =
        (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cache-int-readback"),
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

#[allow(clippy::too_many_arguments)]
fn render_with_shared_cache(
    gpu: &Gpu,
    compositor: &Compositor,
    renderer: &Scene3dRenderer,
    cache: &mut Scene3dAssetCache,
    text_painter: &RefCell<TextPainter>,
    project: &Project,
    pictures: &HashMap<String, (Picture, (u32, u32))>,
    frame: i64,
    omit_guide_layers: bool,
) -> Vec<u8> {
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let book = closed_book(&[INTER_BOLD]);
    let no_retouch = |_: &mut TextPaint| {};
    let text_kit = TextKit {
        queue: &gpu.queue,
        fonts: &book,
        painter: text_painter,
        place: &place_text,
        retouch: &no_retouch,
        animate: &text_style_at,
    };
    let pic_lookup = |id: &str| pictures.get(id).map(|(p, sz)| (p, *sz));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor,
        format,
        project,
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
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("cache-int-target"),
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
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let (placed, _) = execute_scene_3d_with_cache(
        &drawer,
        renderer,
        cache,
        &mut enc,
        frame,
        (project.width, project.height),
        omit_guide_layers,
        Scene3dViewOptions::default(),
    )
    .expect("execute 3d");
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
        .expect("composite");
    gpu.queue.submit([enc.finish()]);
    text_painter.borrow_mut().after_submit();
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    drop(resolved);
    drop(placed);
    readback_rgba8(gpu, &target, project.width, project.height)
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

fn single_3d_layer_doc(kind: &str, root_crop: Option<Value>, child_crop: Option<Value>) -> Value {
    let mut item = match kind {
        "text" => json!({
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
            "backgroundColor": "#f0dc40",
            "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 },
            "transform3d": { "is3d": true, "position": [0, 0, 0] }
        }),
        "shape" => json!({
            "id": "layer",
            "type": "shape",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 30,
            "shapeType": "rectangle",
            "fillColor": "#e84848",
            "fillEnabled": true,
            "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 },
            "transform3d": { "is3d": true, "position": [0, 0, 0] }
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
            "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 },
            "transform3d": { "is3d": true, "position": [0, 0, 0] }
        }),
        _ => panic!("unexpected kind {kind}"),
    };
    if let Some(c) = root_crop {
        item["crop"] = c;
    }

    let mut child = json!({
        "id": "sub_text",
        "type": "text",
        "trackId": "st0",
        "from": 0,
        "durationInFrames": 30,
        "text": "MMMMMMMM",
        "fontSize": 34,
        "fontFamily": "Inter",
        "fontWeight": "bold",
        "color": "#ffffff",
        "backgroundColor": "#30c070",
        "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 }
    });
    if let Some(c) = child_crop {
        child["crop"] = c;
    }

    json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": format!("cache-{kind}"),
        "name": format!("Cache {kind}"),
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": BG_HEX },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
            "items": [item],
            "cameras": [{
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
            }],
            "lights": [],
            "keyframes": [],
            "transitions": [],
            "compositions": [{
                "id": "sub",
                "name": "Sub",
                "width": 200,
                "height": 100,
                "fps": 30,
                "durationInFrames": 30,
                "tracks": [{ "id": "st0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
                "items": [child],
                "keyframes": [],
                "transitions": []
            }]
        }
    })
}

#[test]
fn wiggle_paths_redraw_at_each_time_even_inside_a_static_precomp() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let painter = RefCell::new(TextPainter::new(&gpu.device, format));
    let pictures = HashMap::new();
    for kind in ["shape", "composition"] {
        let mut doc = single_3d_layer_doc(kind, None, None);
        let mut shape = single_3d_layer_doc("shape", None, None)["timeline"]["items"][0].take();
        shape["metadata"] =
            json!({"shapeModifiers":[{"kind":"wigglePaths","size":20,"wigglesPerSecond":2.0}]});
        if kind == "composition" {
            shape.as_object_mut().unwrap().remove("transform3d");
            shape["trackId"] = json!("st0");
            shape["id"] = json!("child");
            doc["timeline"]["compositions"][0]["items"][0] = shape;
        } else {
            doc["timeline"]["items"][0] = shape;
        }
        let project = Project::parse(&doc.to_string()).unwrap();
        let render = |cache: &mut Scene3dAssetCache, frame| {
            render_with_shared_cache(
                &gpu,
                &compositor,
                &renderer,
                cache,
                &painter,
                &project,
                &pictures,
                frame,
                true,
            )
        };
        let mut cache = Scene3dAssetCache::default();
        let first = render(&mut cache, 0);
        let next = render(&mut cache, 10);
        let fresh = render(&mut Scene3dAssetCache::default(), 10);
        assert!(first != fresh, "{kind}: fixture must animate");
        assert!(
            next == fresh,
            "{kind}: shared cache froze procedural motion"
        );
    }
}

#[test]
fn static_cache_invalidates_on_root_and_child_crop_for_text_shape_composition() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let text_painter = RefCell::new(TextPainter::new(&gpu.device, format));
    let pictures = HashMap::new();
    let mut cache = Scene3dAssetCache::default();

    for kind in ["text", "shape", "composition"] {
        cache.clear();
        let (h0, m0) = cache.static_layer_cache_stats();

        // 1. Render uncropped twice -> 1 miss, 1 hit.
        let uncropped = Project::parse(&single_3d_layer_doc(kind, None, None).to_string()).unwrap();
        let px_full = render_with_shared_cache(
            &gpu,
            &compositor,
            &renderer,
            &mut cache,
            &text_painter,
            &uncropped,
            &pictures,
            0,
            true,
        );
        assert!(
            region_max_diff_from_bg(&px_full, W, 175, 225, 65, 115) > 50,
            "{kind}: uncropped right half should be painted"
        );
        let _ = render_with_shared_cache(
            &gpu,
            &compositor,
            &renderer,
            &mut cache,
            &text_painter,
            &uncropped,
            &pictures,
            1,
            true,
        );
        let (h1, m1) = cache.static_layer_cache_stats();
        assert_eq!(
            (h1 - h0, m1 - m0),
            (1, 1),
            "{kind}: uncropped static layer must miss once and hit on frame 1"
        );

        // 2. Apply root crop { right: 0.5 } on the SAME cache -> must miss and render cropped.
        let cropped = Project::parse(
            &single_3d_layer_doc(kind, Some(json!({ "right": 0.5 })), None).to_string(),
        )
        .unwrap();
        let px_crop = render_with_shared_cache(
            &gpu,
            &compositor,
            &renderer,
            &mut cache,
            &text_painter,
            &cropped,
            &pictures,
            0,
            true,
        );
        let right_err = region_max_diff_from_bg(&px_crop, W, 175, 225, 65, 115);
        assert!(
            right_err <= 2,
            "{kind}: root crop must invalidate static cache (right_err={right_err})"
        );
        // Second frame of static cropped layer hits the cache!
        let _ = render_with_shared_cache(
            &gpu,
            &compositor,
            &renderer,
            &mut cache,
            &text_painter,
            &cropped,
            &pictures,
            1,
            true,
        );
        let (h2, m2) = cache.static_layer_cache_stats();
        assert_eq!(
            (h2 - h1, m2 - m1),
            (1, 1),
            "{kind}: static cropped layer must miss once (new hash) and hit on reuse"
        );
    }

    // 3. Composition child text crop invalidates the cached composition picture.
    cache.clear();
    let (hc0, mc0) = cache.static_layer_cache_stats();
    let comp_uncropped =
        Project::parse(&single_3d_layer_doc("composition", None, None).to_string()).unwrap();
    let _ = render_with_shared_cache(
        &gpu,
        &compositor,
        &renderer,
        &mut cache,
        &text_painter,
        &comp_uncropped,
        &pictures,
        0,
        true,
    );
    let comp_child_cropped = Project::parse(
        &single_3d_layer_doc("composition", None, Some(json!({ "right": 0.5 }))).to_string(),
    )
    .unwrap();
    let px_child = render_with_shared_cache(
        &gpu,
        &compositor,
        &renderer,
        &mut cache,
        &text_painter,
        &comp_child_cropped,
        &pictures,
        0,
        true,
    );
    let right_err = region_max_diff_from_bg(&px_child, W, 175, 225, 65, 115);
    assert!(
        right_err <= 2,
        "composition child crop must invalidate cached 3D composition picture (right_err={right_err})"
    );
    let (hc1, mc1) = cache.static_layer_cache_stats();
    assert_eq!(
        (hc1 - hc0, mc1 - mc0),
        (0, 2),
        "composition child crop must produce a distinct content hash (2 misses, 0 hits)"
    );

    cache.clear();
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak");
}

#[test]
fn subframe_motion_blur_caches_static_once_per_frame_and_skips_cache_for_dynamic_layers() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let text_painter = RefCell::new(TextPainter::new(&gpu.device, format));
    let pictures = HashMap::new();
    let mut cache = Scene3dAssetCache::default();

    // (A) Moving static 3D text under 8-sample sub-frame motion blur:
    // Must be rasterized ONCE (1 miss) and reused across the remaining 7 samples (7 hits).
    let moving_static_doc = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "mb-static",
        "name": "MB Static",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": BG_HEX },
        "timeline": {
            "scene3d": {
                "motionBlur": { "shutterDegrees": 180, "samples": 8, "previewSamples": 8 }
            },
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
            "items": [{
                "id": "card",
                "type": "text",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 30,
                "text": "MOVE",
                "fontSize": 32,
                "fontFamily": "Inter",
                "fontWeight": "bold",
                "color": "#ffffff",
                "backgroundColor": "#e04040",
                "transform": { "x": 0, "y": 0, "width": 120, "height": 80, "rotation": 0, "opacity": 1 },
                "transform3d": { "is3d": true, "position": [0, 0, 0] }
            }],
            "cameras": [{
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
            }],
            "lights": [],
            "keyframes": [{
                "itemId": "card",
                "lanes": [{
                    "property": "x",
                    "keyframes": [
                        { "id": "k0", "frame": 0, "value": -60.0, "easing": "linear" },
                        { "id": "k1", "frame": 10, "value": 60.0, "easing": "linear" }
                    ]
                }]
            }],
            "transitions": []
        }
    });
    let proj_a = Project::parse(&moving_static_doc.to_string()).unwrap();
    let _px_a = render_with_shared_cache(
        &gpu,
        &compositor,
        &renderer,
        &mut cache,
        &text_painter,
        &proj_a,
        &pictures,
        5,
        true,
    );
    assert_eq!(
        cache.static_layer_cache_stats(),
        (7, 1),
        "static moving 3D text under 8-sample motion blur must draw once (1 miss, 7 hits)"
    );

    // (B) Dynamic 3D shape with animated cropRight across the frame under 8-sample motion blur:
    // Must bypass the static cache on every sample (0 new hits, 0 new misses) and blur the moving crop edge.
    let (hb, mb) = cache.static_layer_cache_stats();
    let dynamic_crop_doc = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "mb-dyn-crop",
        "name": "MB Dynamic Crop",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": BG_HEX },
        "timeline": {
            "scene3d": {
                "motionBlur": { "shutterDegrees": 360, "samples": 8, "previewSamples": 8 }
            },
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
            "items": [{
                "id": "bar",
                "type": "shape",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 30,
                "shapeType": "rectangle",
                "fillColor": "#ffffff",
                "fillEnabled": true,
                "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 },
                "transform3d": { "is3d": true, "position": [0, 0, 0] }
            }],
            "cameras": [{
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
            }],
            "lights": [],
            "keyframes": [{
                "itemId": "bar",
                "lanes": [{
                    "property": "cropRight",
                    "keyframes": [
                        { "id": "c0", "frame": 4, "value": 160.0, "easing": "linear" },
                        { "id": "c1", "frame": 6, "value": 40.0, "easing": "linear" }
                    ]
                }]
            }],
            "transitions": []
        }
    });
    let proj_b = Project::parse(&dynamic_crop_doc.to_string()).unwrap();
    let px_b = render_with_shared_cache(
        &gpu,
        &compositor,
        &renderer,
        &mut cache,
        &text_painter,
        &proj_b,
        &pictures,
        5,
        true,
    );
    assert_eq!(
        cache.static_layer_cache_stats(),
        (hb, mb),
        "dynamic cropRight 3D layer must never hit or populate static layer cache"
    );
    // At frame 5 with 360 deg shutter (t in [4.5, 5.5]), cropRight sweeps 130..70 px (60 px span on 200 px quad),
    // so pixels across the center must show intermediate blurred brightness between background and white!
    let mut mid_ramp_px = 0usize;
    for x in 100..220 {
        let r = px_b[((H / 2 * W + x) * 4) as usize];
        if r > 30 && r < 230 {
            mid_ramp_px += 1;
        }
    }
    assert!(
        mid_ramp_px >= 20,
        "animated cropRight under 8-sample motion blur must produce a smooth fractional ramp (mid_ramp_px={mid_ramp_px})"
    );

    // (C) Dynamic nested 3D composition (child moving inside composition) under 8-sample motion blur:
    // Must bypass static cache and produce a blurred moving child.
    let (hc, mc) = cache.static_layer_cache_stats();
    let dynamic_comp_doc = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "mb-dyn-comp",
        "name": "MB Dynamic Comp",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": BG_HEX },
        "timeline": {
            "scene3d": {
                "motionBlur": { "shutterDegrees": 360, "samples": 8, "previewSamples": 8 }
            },
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "order": 0, "items": [] }],
            "items": [{
                "id": "comp_layer",
                "type": "composition",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 30,
                "compositionId": "sub",
                "compositionWidth": 200,
                "compositionHeight": 100,
                "transform": { "x": 0, "y": 0, "width": 200, "height": 100, "rotation": 0, "opacity": 1 },
                "transform3d": { "is3d": true, "position": [0, 0, 0] }
            }],
            "cameras": [{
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
            }],
            "lights": [],
            "keyframes": [],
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
                    "id": "moving_child",
                    "type": "shape",
                    "trackId": "st0",
                    "from": 0,
                    "durationInFrames": 30,
                    "shapeType": "rectangle",
                    "fillColor": "#ffffff",
                    "fillEnabled": true,
                    "transform": { "x": 0, "y": 0, "width": 40, "height": 80, "rotation": 0, "opacity": 1 }
                }],
                "keyframes": [{
                    "itemId": "moving_child",
                    "lanes": [{
                        "property": "x",
                        "keyframes": [
                            { "id": "m0", "frame": 4, "value": -60.0, "easing": "linear" },
                            { "id": "m1", "frame": 6, "value": 60.0, "easing": "linear" }
                        ]
                    }]
                }],
                "transitions": []
            }]
        }
    });
    let proj_c = Project::parse(&dynamic_comp_doc.to_string()).unwrap();
    let px_c = render_with_shared_cache(
        &gpu,
        &compositor,
        &renderer,
        &mut cache,
        &text_painter,
        &proj_c,
        &pictures,
        5,
        true,
    );
    assert_eq!(
        cache.static_layer_cache_stats(),
        (hc, mc),
        "dynamic nested 3D composition must bypass static layer cache"
    );
    let mut comp_mid_px = 0usize;
    for x in 100..220 {
        let r = px_c[((H / 2 * W + x) * 4) as usize];
        if r > 30 && r < 230 {
            comp_mid_px += 1;
        }
    }
    assert!(
        comp_mid_px >= 20,
        "moving child inside 3D composition under 8-sample motion blur must blur smoothly (comp_mid_px={comp_mid_px})"
    );

    cache.clear();
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak");
}

#[test]
fn extrusion_crop_clips_shape_and_text_without_rebuilding_mesh() {
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let painter = RefCell::new(TextPainter::new(&gpu.device, format));
    let pictures = HashMap::new();

    for kind in ["shape", "text"] {
        let mut cache = Scene3dAssetCache::default();
        let mut doc = single_3d_layer_doc(kind, None, None);
        doc["timeline"]["items"][0]["extrusion"] = json!({
            "depth": 12,
            "bevelStyle": "none",
            "frontMaterial": { "baseColor": [1, 0, 0, 1], "acceptsLights": false }
        });
        let mut render = |doc: &Value, frame| {
            let project = Project::parse(&doc.to_string()).unwrap();
            render_with_shared_cache(
                &gpu,
                &compositor,
                &renderer,
                &mut cache,
                &painter,
                &project,
                &pictures,
                frame,
                true,
            )
        };
        let left = |px: &[u8]| region_max_diff_from_bg(px, W, 75, 145, 50, 130);
        let right = |px: &[u8]| region_max_diff_from_bg(px, W, 175, 245, 50, 130);
        let full = render(&doc, 0);
        assert!(left(&full) > 50 && right(&full) > 50, "{kind} full");

        doc["timeline"]["items"][0]["crop"] = json!({"right": 0.5});
        let cropped = render(&doc, 0);
        assert!(left(&cropped) > 50 && right(&cropped) <= 2, "{kind} static");

        if kind == "shape" {
            doc["timeline"]["items"][0]["crop"]["softness"] = json!(-0.4);
            let soft = render(&doc, 0);
            let edge = region_max_diff_from_bg(&soft, W, 154, 156, 88, 92);
            assert!(edge > 2 && edge < left(&soft), "feather {edge}");
        }

        doc["timeline"]["items"][0]
            .as_object_mut()
            .unwrap()
            .remove("crop");
        doc["timeline"]["keyframes"] = json!([{
            "itemId": "layer", "lanes": [{"property": "cropLeft", "keyframes": [
                {"frame": 0, "value": 0, "easing": "linear"},
                {"frame": 10, "value": 100, "easing": "linear"}
            ]}], "links": [], "expressions": []
        }]);
        assert_eq!(render(&doc, 0), full);
        let animated = render(&doc, 10);
        assert!(
            left(&animated) <= 2 && right(&animated) > 50,
            "{kind} animated"
        );
        assert_eq!(cache.cached_extrusion_count(), 1, "{kind} mesh reuse");
    }
}
