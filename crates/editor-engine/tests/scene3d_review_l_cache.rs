//! Finding L GPU regression test: real `TwoTierNodeCache` (VRAM + disk) must invalidate
//! cached nested 3D compositions when the nested camera, light keyframes, or extrusions change
//! while the playhead stays on the exact same frame.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::color_kit::OutputTarget;
use editor_engine::disk_cache::{DiskCache, DiskCacheConfig};
use editor_engine::fonts::BundledFontBook;
use editor_engine::render_graph::{PersistentScenePasses, Scene3dViewOptions, TwoTierNodeCache};
use editor_engine::scene::{FrameDrawer, TextKit, place, place_text};
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::text::TextPainter;
use editor_gpu::working::WorkingFormat;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::PathBuf;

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
        label: Some("review l readback"),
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

fn make_nested_3d_project(cam_x: f64, extrusion_depth: f64, light_intensity_f0: f64) -> Project {
    let comp: Value = json!({
        "id": "nested3d",
        "name": "Nested 3D",
        "fps": 30,
        "width": W,
        "height": H,
        "durationInFrames": 60,
        "tracks": [
            {"id": "nt0", "name": "N0", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
            {"id": "nt1", "name": "N1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
        ],
        "items": [{
            "id": "n-box",
            "type": "shape",
            "trackId": "nt0",
            "from": 0,
            "durationInFrames": 60,
            "shapeType": "rectangle",
            "fillColor": "#e06030",
            "transform": {"x": 0, "y": 0, "width": 110, "height": 90, "rotation": 0, "opacity": 1},
            "transform3d": {"is3d": true, "position": [0, 0, 0], "rotation": [12, 28, 0], "scale": [100, 100, 100]},
            "extrusion": {
                "depth": extrusion_depth,
                "direction": "both",
                "bevelStyle": "angular",
                "bevelDepth": 3.0,
                "bevelSegments": 2,
                "frontMaterial": {
                    "baseColor": [0.95, 0.35, 0.2, 1.0],
                    "metallic": 0.1,
                    "roughness": 0.4
                },
                "sideMaterial": {
                    "baseColor": [0.2, 0.75, 0.95, 1.0],
                    "metallic": 0.1,
                    "roughness": 0.4
                }
            }
        }],
        "transitions": [],
        "cameras": [{
            "id": "n-cam",
            "name": "Nested Cam",
            "trackId": "nt1",
            "from": 0,
            "durationInFrames": 60,
            "mode": "twoNode",
            "position": [cam_x, 0.0, -450.0],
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
            "id": "n-light",
            "name": "Key",
            "trackId": "nt1",
            "from": 0,
            "durationInFrames": 60,
            "kind": "directional",
            "color": [1.0, 1.0, 1.0],
            "intensity": 1.0,
            "castsShadows": false,
            "direction": [0.3, 0.4, 0.85],
            "enabled": true
        }],
        "keyframes": [{
            "itemId": "n-light",
            "lanes": [{
                "property": "lightIntensity",
                "keyframes": [
                    {"id": "k0", "frame": 0, "value": light_intensity_f0, "easing": "linear"},
                    {"id": "k1", "frame": 30, "value": light_intensity_f0, "easing": "linear"}
                ]
            }],
            "links": [],
            "expressions": []
        }]
    });
    let val: Value = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "review-l-gpu-cache",
        "name": "Review L GPU Cache",
        "metadata": {
            "width": W,
            "height": H,
            "fps": 30,
            "backgroundColor": "#101218"
        },
        "timeline": {
            "tracks": [
                {"id": "rt0", "name": "R0", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
            ],
            "items": [{
                "id": "root-comp",
                "type": "composition",
                "trackId": "rt0",
                "compositionId": "nested3d",
                "from": 0,
                "durationInFrames": 60,
                "compositionWidth": W,
                "compositionHeight": H,
                "collapseTransformations": false,
                "transform": {"x": 0, "y": 0, "width": W, "height": H, "rotation": 0, "opacity": 1}
            }],
            "transitions": [],
            "keyframes": [],
            "compositions": [comp]
        }
    });
    Project::parse(&val.to_string()).expect("parse nested 3d project")
}

#[allow(clippy::too_many_arguments)]
fn render_frame(
    gpu: &Gpu,
    compositor: &Compositor,
    passes: &PersistentScenePasses,
    fonts: &BundledFontBook,
    painter: &RefCell<TextPainter>,
    project: &Project,
    frame: i64,
    cache: Option<&TwoTierNodeCache>,
) -> (Vec<[f32; 4]>, usize, usize) {
    let format = wgpu::TextureFormat::Rgba16Float;
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("review l canvas"),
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
    let animate_text = |_scene: &editor_core::compose::Scene<'_>,
                        _layer: &editor_core::project::Layer,
                        style: &editor_core::text::TextStyle,
                        _frame: i64| Ok(style.clone());
    let retouch = |_paint: &mut editor_types::text::TextPaint| {};
    let text_kit = TextKit {
        fonts,
        painter,
        queue: &gpu.queue,
        place: &place_text,
        animate: &animate_text,
        retouch: &retouch,
    };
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
        node_cache: cache,
        svg_cache: None,
        color: None,
    };
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let (placed, diag) = drawer
        .layers_with_passes(
            &mut enc,
            frame,
            (W, H),
            false,
            Scene3dViewOptions::default(),
            Some(passes),
        )
        .expect("render scene");
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut enc, &canvas, &resolved, OutputTarget::Sdr)
        .expect("composite");
    gpu.queue.submit([enc.finish()]);
    painter.borrow_mut().after_submit();
    if let Some(c) = cache {
        let _ = c.flush_pending_disk_writes(&gpu.device);
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let _ = c.flush_pending_disk_writes(&gpu.device);
    }
    let pixels = readback_rgba_f32(gpu, &canvas);
    (pixels, diag.vram_hits, diag.ssd_hits)
}

fn temp_cache_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ve-review-l-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn nested_3d_node_cache_invalidates_on_camera_move_extrusion_and_light_keyframe_edit() {
    let gpu = Gpu::shared(false).expect("headless gpu");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let passes =
        PersistentScenePasses::new(format, WorkingFormat::Float16, compositor.pool().clone());
    let fonts = BundledFontBook::from_files(None, &[]);
    let painter = RefCell::new(TextPainter::new(&gpu.device, format));

    let disk_dir = temp_cache_dir("cam-move");
    let disk = DiskCache::open(DiskCacheConfig {
        dir: disk_dir.clone(),
        max_bytes: 32 * 1024 * 1024,
    })
    .expect("disk cache");
    let cache = TwoTierNodeCache::with_disk(32 * 1024 * 1024, disk);

    let proj_initial = make_nested_3d_project(0.0, 24.0, 1.0);
    let (px_first, hits1, _) = render_frame(
        &gpu,
        &compositor,
        &passes,
        &fonts,
        &painter,
        &proj_initial,
        0,
        Some(&cache),
    );
    assert_eq!(hits1, 0, "cold render must miss VRAM cache");

    // Re-rendering the unchanged scene at the same frame must hit the node cache.
    let (px_hit, hits2, _) = render_frame(
        &gpu,
        &compositor,
        &passes,
        &fonts,
        &painter,
        &proj_initial,
        0,
        Some(&cache),
    );
    assert!(
        hits2 >= 1,
        "unchanged nested 3D composition at frame 0 must hit VRAM node cache"
    );
    assert!(
        max_abs_diff(&px_first, &px_hit) < 1e-4,
        "cached render must match initial render"
    );

    // 1. Move the nested camera at the exact same frame 0 (VRAM + disk cache warm).
    let proj_moved_cam = make_nested_3d_project(180.0, 24.0, 1.0);
    let (px_cached_moved, _, _) = render_frame(
        &gpu,
        &compositor,
        &passes,
        &fonts,
        &painter,
        &proj_moved_cam,
        0,
        Some(&cache),
    );
    let (px_cold_moved, _, _) = render_frame(
        &gpu,
        &compositor,
        &passes,
        &fonts,
        &painter,
        &proj_moved_cam,
        0,
        None,
    );
    assert!(
        max_abs_diff(&px_first, &px_cold_moved) > 0.15,
        "moving nested camera must visibly change the rendered image"
    );
    assert!(
        max_abs_diff(&px_cached_moved, &px_cold_moved) < 1e-4,
        "nested camera move at same frame must invalidate node cache (max diff vs cold = {})",
        max_abs_diff(&px_cached_moved, &px_cold_moved)
    );

    // Also verify a fresh session reading the same on-disk cache does not serve the stale initial frame.
    drop(cache);
    let disk2 = DiskCache::open(DiskCacheConfig {
        dir: disk_dir.clone(),
        max_bytes: 32 * 1024 * 1024,
    })
    .expect("reopen disk cache");
    let cache2 = TwoTierNodeCache::with_disk(32 * 1024 * 1024, disk2);
    let (px_disk_moved, _, _) = render_frame(
        &gpu,
        &compositor,
        &passes,
        &fonts,
        &painter,
        &proj_moved_cam,
        0,
        Some(&cache2),
    );
    assert!(
        max_abs_diff(&px_disk_moved, &px_cold_moved) < 1e-4,
        "reopened disk cache must not return stale camera pixels"
    );

    // 2. Change nested extrusion depth at the exact same frame 0.
    let proj_deep_ext = make_nested_3d_project(180.0, 96.0, 1.0);
    let (px_cached_ext, _, _) = render_frame(
        &gpu,
        &compositor,
        &passes,
        &fonts,
        &painter,
        &proj_deep_ext,
        0,
        Some(&cache2),
    );
    let (px_cold_ext, _, _) = render_frame(
        &gpu,
        &compositor,
        &passes,
        &fonts,
        &painter,
        &proj_deep_ext,
        0,
        None,
    );
    assert!(
        max_abs_diff(&px_cold_moved, &px_cold_ext) > 0.1,
        "changing extrusion depth must visibly change the rendered image"
    );
    assert!(
        max_abs_diff(&px_cached_ext, &px_cold_ext) < 1e-4,
        "extrusion depth edit must invalidate node cache (max diff vs cold = {})",
        max_abs_diff(&px_cached_ext, &px_cold_ext)
    );

    // 3. Change nested light keyframe intensity at the exact same frame 0.
    let proj_bright_light = make_nested_3d_project(180.0, 96.0, 2.5);
    let (px_cached_light, _, _) = render_frame(
        &gpu,
        &compositor,
        &passes,
        &fonts,
        &painter,
        &proj_bright_light,
        0,
        Some(&cache2),
    );
    let (px_cold_light, _, _) = render_frame(
        &gpu,
        &compositor,
        &passes,
        &fonts,
        &painter,
        &proj_bright_light,
        0,
        None,
    );
    assert!(
        max_abs_diff(&px_cold_ext, &px_cold_light) > 0.1,
        "editing light keyframe must visibly change the rendered image"
    );
    assert!(
        max_abs_diff(&px_cached_light, &px_cold_light) < 1e-4,
        "light keyframe edit must invalidate node cache (max diff vs cold = {})",
        max_abs_diff(&px_cached_light, &px_cold_light)
    );

    let _ = std::fs::remove_dir_all(&disk_dir);
}
