//! Finding M regression tests: persistent `Scene3dRenderer`, `Scene3dAssetCache`, and
//! `ParticlePass` reuse across nested 3D compositions (both 2D-root and 3D-root, arbitrary
//! nesting depth, and parent sub-frame motion blur) without mutex deadlock or cold rebuilds.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

mod support;

use editor_core::compose::text_style_at;
use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{PersistentScenePasses, Scene3dViewOptions};
use editor_engine::scene::{FrameDrawer, TextKit, place, place_text};
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::text::TextPainter;
use editor_gpu::working::WorkingFormat;
use editor_types::text::TextPaint;
use serde_json::{Value, json};
use std::cell::RefCell;

const W: u32 = 320;
const H: u32 = 180;

fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) & 1) as u32;
    let exp = ((h >> 10) & 0x1f) as u32;
    let frac = (h & 0x3ff) as u32;
    let bits = if exp == 0 {
        if frac == 0 {
            sign << 31
        } else {
            let mut e = -14i32;
            let mut m = frac;
            while (m & 0x400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x3ff;
            (sign << 31) | (((e + 127) as u32) << 23) | (m << 13)
        }
    } else if exp == 31 {
        (sign << 31) | (0xff << 23) | (frac << 13)
    } else {
        (sign << 31) | ((exp + 112) << 23) | (frac << 13)
    };
    f32::from_bits(bits)
}

fn readback_rgba_f32(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    let w = texture.width();
    let h = texture.height();
    let row_bytes = (w * 8) as usize;
    let padded = row_bytes.div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("review m readback"),
        size: (padded * h as usize) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = slice.get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let src = y * padded + x * 8;
            let r = f16_to_f32(u16::from_le_bytes([mapped[src], mapped[src + 1]]));
            let g = f16_to_f32(u16::from_le_bytes([mapped[src + 2], mapped[src + 3]]));
            let b = f16_to_f32(u16::from_le_bytes([mapped[src + 4], mapped[src + 5]]));
            let a = f16_to_f32(u16::from_le_bytes([mapped[src + 6], mapped[src + 7]]));
            out.push([r, g, b, a]);
        }
    }
    drop(mapped);
    buf.unmap();
    out
}

fn max_abs_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter()
        .zip(b.iter())
        .flat_map(|(pa, pb)| (0..4).map(move |c| (pa[c] - pb[c]).abs()))
        .fold(0.0f32, f32::max)
}

#[allow(clippy::too_many_arguments)]
fn render_frame(
    gpu: &Gpu,
    compositor: &Compositor,
    painter: &RefCell<TextPainter>,
    project: &Project,
    frame: i64,
    omit_guide_layers: bool,
    passes: Option<&PersistentScenePasses>,
) -> Vec<[f32; 4]> {
    let format = wgpu::TextureFormat::Rgba16Float;
    let book = support::closed_book(&[support::INTER_BOLD]);
    let no_retouch = |_: &mut TextPaint| {};
    let text_kit = TextKit {
        fonts: &book,
        painter,
        queue: &gpu.queue,
        place: &place_text,
        animate: &text_style_at,
        retouch: &no_retouch,
    };
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("review m canvas"),
        size: wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let empty_pics = |_id: &str| None;
    let place_fn = place;
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor,
        format,
        project,
        pictures: &empty_pics,
        place: &place_fn,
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
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (placed, _) = drawer
        .layers_with_passes(
            &mut enc,
            frame,
            (W, H),
            omit_guide_layers,
            Scene3dViewOptions::default(),
            passes,
        )
        .expect("render scene");
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut enc, &canvas, &resolved, OutputTarget::Sdr)
        .expect("composite");
    gpu.queue.submit([enc.finish()]);
    painter.borrow_mut().after_submit();
    readback_rgba_f32(gpu, &canvas)
}

fn make_nested_3d_comp(
    cid: &str,
    fill_hex: &str,
    label: &str,
    with_particles: bool,
    child_comp: Option<&str>,
) -> Value {
    let mut items = vec![
        json!({
            "id": format!("{cid}-card"),
            "type": "shape",
            "trackId": format!("{cid}-t0"),
            "from": 0,
            "durationInFrames": 60,
            "shapeType": "rectangle",
            "fillColor": fill_hex,
            "cornerRadius": 10,
            "transform": {"x": 0, "y": 0, "width": 120, "height": 80, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 0, 20], "rotation": [10, 18, 0], "scale": [100, 100, 100]}
        }),
        json!({
            "id": format!("{cid}-title"),
            "type": "text",
            "trackId": format!("{cid}-t1"),
            "from": 0,
            "durationInFrames": 60,
            "text": label,
            "color": "#ffffff",
            "fontSize": 22,
            "fontFamily": "Inter",
            "fontWeight": 700,
            "transform": {"x": 0, "y": 0, "width": 140, "height": 44, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 0, -15], "rotation": [0, -8, 0], "scale": [100, 100, 100]}
        }),
    ];
    if with_particles {
        items.push(json!({
            "id": format!("{cid}-emitter"),
            "type": "null",
            "trackId": format!("{cid}-t2"),
            "from": 0,
            "durationInFrames": 60,
            "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 0, -10], "rotation": [0, 0, 0], "scale": [100, 100, 100]},
            "metadata": {
                "particleSystem": {
                    "birthRate": 60.0,
                    "maxParticles": 128,
                    "seed": 11,
                    "emitterOrigin": [0.0, 0.0, 0.0]
                }
            }
        }));
    }
    if let Some(child) = child_comp {
        items.push(json!({
            "id": format!("{cid}-child"),
            "type": "composition",
            "trackId": format!("{cid}-t2"),
            "compositionId": child,
            "from": 0,
            "durationInFrames": 60,
            "compositionWidth": 160,
            "compositionHeight": 90,
            "collapseTransformations": false,
            "transform": {"x": 35, "y": 0, "width": 110, "height": 62, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [35, 0, -30], "rotation": [0, -12, 0], "scale": [100, 100, 100]}
        }));
    }
    json!({
        "id": cid,
        "name": cid,
        "fps": 30,
        "width": 160,
        "height": 90,
        "durationInFrames": 60,
        "tracks": [
            {"id": format!("{cid}-t0"), "name": "T0", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
            {"id": format!("{cid}-t1"), "name": "T1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
            {"id": format!("{cid}-t2"), "name": "T2", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
        ],
        "items": items,
        "transitions": [],
        "cameras": [{
            "id": format!("{cid}-cam"),
            "name": "Cam",
            "trackId": format!("{cid}-t0"),
            "from": 0,
            "durationInFrames": 60,
            "mode": "twoNode",
            "position": [0.0, 0.0, -260.0],
            "pointOfInterest": [0.0, 0.0, 0.0],
            "orientation": [0.0, 0.0, 0.0],
            "rotation": [0.0, 0.0, 0.0],
            "focalLengthMm": 50.0,
            "filmSizeMm": 36.0,
            "nearPlane": 1.0,
            "farPlane": 50000.0,
            "enabled": true
        }],
        "lights": [{
            "id": format!("{cid}-light"),
            "name": "Key",
            "trackId": format!("{cid}-t0"),
            "from": 0,
            "durationInFrames": 60,
            "kind": "directional",
            "color": [1.0, 0.98, 0.95],
            "intensity": 1.1,
            "castsShadows": false,
            "direction": [0.2, 0.4, 0.85],
            "enabled": true
        }],
        "keyframes": [{
            "itemId": format!("{cid}-cam"),
            "lanes": [{
                "property": "x",
                "keyframes": [
                    {"id": "k0", "frame": 0, "value": -20.0, "easing": "linear"},
                    {"id": "k1", "frame": 30, "value": 40.0, "easing": "linear"}
                ]
            }],
            "links": [],
            "expressions": []
        }]
    })
}

#[test]
fn nested_3d_inside_3d_root_with_motion_blur_reuses_persistent_passes_without_deadlock() {
    let deep = make_nested_3d_comp("deep", "#33aa66", "DEEP", false, None);
    let mid = make_nested_3d_comp("mid", "#cc5533", "MID", true, Some("deep"));
    let val = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "review-m-nested-in-3d",
        "name": "Review M Nested In 3D",
        "metadata": {"width": W, "height": H, "fps": 30, "backgroundColor": "#101218"},
        "timeline": {
            "tracks": [
                {"id": "rt0", "name": "R0", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "rt1", "name": "R1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
            ],
            "items": [
                {
                    "id": "root-card",
                    "type": "shape",
                    "trackId": "rt0",
                    "from": 0,
                    "durationInFrames": 60,
                    "shapeType": "rectangle",
                    "fillColor": "#283858",
                    "transform": {"x": -60, "y": 0, "width": 120, "height": 90, "rotation": 0, "opacity": 1},
                    "transform3d": {"is3d": true, "position": [-60, 0, 40], "rotation": [0, 12, 0], "scale": [100, 100, 100]}
                },
                {
                    "id": "root-mid",
                    "type": "composition",
                    "trackId": "rt1",
                    "compositionId": "mid",
                    "from": 0,
                    "durationInFrames": 60,
                    "compositionWidth": 160,
                    "compositionHeight": 90,
                    "collapseTransformations": false,
                    "transform": {"x": 50, "y": 0, "width": 160, "height": 90, "rotation": 0, "opacity": 1},
                    "transform3d": {"is3d": true, "position": [50, 0, 0], "rotation": [0, -15, 0], "scale": [100, 100, 100]}
                }
            ],
            "transitions": [],
            "cameras": [{
                "id": "root-cam",
                "name": "Root Cam",
                "trackId": "rt0",
                "from": 0,
                "durationInFrames": 60,
                "mode": "twoNode",
                "position": [0.0, 0.0, -420.0],
                "pointOfInterest": [0.0, 0.0, 0.0],
                "orientation": [0.0, 0.0, 0.0],
                "rotation": [0.0, 0.0, 0.0],
                "focalLengthMm": 50.0,
                "filmSizeMm": 36.0,
                "nearPlane": 1.0,
                "farPlane": 50000.0,
                "enabled": true
            }],
            "lights": [],
            "scene3d": {
                "motionBlur": {
                    "shutterDegrees": 180.0,
                    "samples": 4,
                    "previewSamples": 2
                }
            },
            "keyframes": [{
                "itemId": "root-cam",
                "lanes": [{
                    "property": "x",
                    "keyframes": [
                        {"id": "rk0", "frame": 0, "value": -20.0, "easing": "linear"},
                        {"id": "rk1", "frame": 30, "value": 40.0, "easing": "linear"}
                    ]
                }],
                "links": [],
                "expressions": []
            }],
            "compositions": [mid, deep]
        }
    });
    let project = Project::parse(&val.to_string()).expect("parse 3-level 3D project");

    let gpu = Gpu::shared(false).expect("gpu");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let passes =
        PersistentScenePasses::new(format, WorkingFormat::Float16, compositor.pool().clone());
    let painter = RefCell::new(TextPainter::new(&gpu.device, format));

    let mut last_warm = Vec::new();
    for frame in 0..3 {
        last_warm = render_frame(
            &gpu,
            &compositor,
            &painter,
            &project,
            frame,
            true,
            Some(&passes),
        );
    }

    assert_eq!(
        passes.scene3d_cache_slot_count(),
        3,
        "3 active nesting levels (root -> mid -> deep) must settle at 3 reusable cache slots"
    );
    assert_eq!(
        passes.particle_pass_slot_count(),
        1,
        "nested particle emitter must reuse 1 persistent ParticlePass slot"
    );
    let (hits, misses) = passes.aggregate_static_layer_cache_stats();
    // 5 static 3D layers total across root (1) + mid (2) + deep (2) evaluated across 3 frames * 4 MB samples = 12 samples:
    // expected 5 misses on sample 0 of frame 0 and 55 hits on the remaining 11 samples.
    assert_eq!(
        misses, 5,
        "each static 3D layer must rasterize once, not per sample or frame"
    );
    assert_eq!(
        hits, 55,
        "subsequent sub-frame samples and frames must hit static 3D layer caches"
    );

    let cold = render_frame(&gpu, &compositor, &painter, &project, 2, true, None);
    let diff = max_abs_diff(&last_warm, &cold);
    assert!(
        diff < 1e-4,
        "persistent nested 3D reuse must match cold render identically (max diff = {diff})"
    );
}

#[test]
fn five_nested_3d_compositions_share_single_persistent_cache_slot_on_2d_root() {
    let colors = ["#cc4444", "#44aa44", "#4466cc", "#ccaa33", "#aa44bb"];
    let positions = [(-95, -45), (0, -45), (95, -45), (-50, 45), (50, 45)];
    let mut tracks = Vec::new();
    let mut items = Vec::new();
    let mut comps = Vec::new();
    for i in 0..5 {
        let cid = format!("sub-{i}");
        comps.push(make_nested_3d_comp(
            &cid,
            colors[i],
            &format!("S{i}"),
            false,
            None,
        ));
        tracks.push(json!({
            "id": format!("rt-{i}"), "name": format!("R{i}"), "kind": "video",
            "order": i, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []
        }));
        items.push(json!({
            "id": format!("inst-{i}"),
            "type": "composition",
            "trackId": format!("rt-{i}"),
            "compositionId": cid,
            "from": 0,
            "durationInFrames": 60,
            "compositionWidth": 160,
            "compositionHeight": 90,
            "collapseTransformations": false,
            "transform": {
                "x": positions[i].0, "y": positions[i].1, "width": 90, "height": 54,
                "rotation": 0, "opacity": 1
            }
        }));
    }
    let val = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "review-m-five-nested",
        "name": "Review M Five Nested",
        "metadata": {"width": W, "height": H, "fps": 30, "backgroundColor": "#101218"},
        "timeline": {
            "tracks": tracks,
            "items": items,
            "transitions": [],
            "keyframes": [],
            "compositions": comps
        }
    });
    let project = Project::parse(&val.to_string()).expect("parse 5 nested 3D project");

    let gpu = Gpu::shared(false).expect("gpu");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let passes =
        PersistentScenePasses::new(format, WorkingFormat::Float16, compositor.pool().clone());
    let painter = RefCell::new(TextPainter::new(&gpu.device, format));

    let mut last_warm = Vec::new();
    for frame in 0..4 {
        last_warm = render_frame(
            &gpu,
            &compositor,
            &painter,
            &project,
            frame,
            false,
            Some(&passes),
        );
    }

    assert_eq!(
        passes.scene3d_cache_slot_count(),
        1,
        "5 sequential nested 3D compositions on a 2D root must share 1 persistent cache slot"
    );
    let (hits, misses) = passes.aggregate_static_layer_cache_stats();
    // 5 comps * 2 static 3D layers = 10 misses on frame 0, then 30 hits across frames 1..3.
    assert_eq!(
        misses, 10,
        "each static layer across all 5 nested comps must rasterize once"
    );
    assert_eq!(
        hits, 30,
        "frames 1..3 across all 5 nested comps must hit the warm static cache"
    );

    let cold = render_frame(&gpu, &compositor, &painter, &project, 3, false, None);
    let diff = max_abs_diff(&last_warm, &cold);
    assert!(
        diff < 1e-4,
        "5 nested 3D compositions with persistent passes must match cold render (max diff = {diff})"
    );
}
