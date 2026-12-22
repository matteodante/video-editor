#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

//! GPU pixel and export verification for SVG image layers:
//! - Crisp vector rasterization when a small intrinsic SVG (32x32) is scaled up 16x (512x512)
//! - End-to-end rendering through `EngineApi::render_frame` and `export_project`
//! - Dynamic upscaling in `FrameDrawer` when an SVG is preloaded at intrinsic size

use editor_core::project::RenderProject;
use editor_engine::api::EngineApi;
use editor_engine::export::{
    ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_alpha_options,
};
use editor_gpu::device::Gpu;
use editor_types::AlphaMode;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "editor-engine-{prefix}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 32x32 SVG with a crisp 45-degree diagonal split: white upper-right, black lower-left.
/// If rasterized at 32x32 and bilinearly upscaled to 512x512, the diagonal edge blurs across
/// ~16 pixels; when rasterized at 512x512, the transition is <= 2 pixels wide.
const DIAGONAL_SVG_32: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">
  <polygon points="0,0 32,0 32,32" fill="#ffffff"/>
</svg>"##;

#[test]
fn svg_scales_up_crisply_in_gpu_render_and_exports_cleanly() {
    let tmp = TempDir::new("svg-gpu");
    let svg_path = tmp.0.join("diag.svg");
    std::fs::write(&svg_path, DIAGONAL_SVG_32).expect("write svg");

    let proj_json = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "svg-proj",
        "name": "SVG Scale Test",
        "metadata": {
            "width": 512,
            "height": 512,
            "fps": 30,
            "backgroundColor": "#000000"
        },
        "media": {
            "svg0": svg_path.to_string_lossy()
        },
        "timeline": {
            "tracks": [
                { "id": "t0", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "img0",
                    "trackId": "t0",
                    "from": 0,
                    "durationInFrames": 4,
                    "type": "image",
                    "mediaId": "svg0",
                    "sourceWidth": 32,
                    "sourceHeight": 32,
                    "transform": { "x": 0, "y": 0, "width": 512, "height": 512 }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "markers": []
        }
    })
    .to_string();

    let gpu = Gpu::new(false).expect("gpu");
    let mut files = HashMap::new();
    files.insert("svg0".to_owned(), svg_path.clone());

    let api = EngineApi::open(&proj_json, files.clone()).expect("open project");
    let (w, h, rgba) = api
        .render_frame_rgba(&gpu, 0, true)
        .expect("render SVG frame");
    assert_eq!((w, h), (512, 512));

    // Check row y = 256 across the diagonal x = 256:
    // 4 px left of the diagonal (x = 252) must be dark (< 10), and 4 px right (x = 260) must be bright (> 245).
    // A blurry 32x32 texture stretched 16x would be ~50% grey across [248..264].
    let luma = |x: u32, y: u32| -> u8 {
        let idx = ((y * 512 + x) * 4) as usize;
        rgba[idx]
    };
    let left_far = luma(252, 256);
    let right_far = luma(260, 256);
    assert!(
        left_far < 10 && right_far > 245,
        "expected crisp diagonal edge at 512x512 (left={left_far}, right={right_far}); SVG appears blurry"
    );

    // Count transition pixels (20..=235) along row y = 256: crisp 512px raster has <= 3 antialiased pixels.
    let mid_pixels = (0..512u32)
        .filter(|&x| {
            let v = luma(x, 256);
            (20..=235).contains(&v)
        })
        .count();
    assert!(
        mid_pixels <= 3,
        "expected <= 3 antialiased edge pixels along row 256, got {mid_pixels}"
    );

    // Verify export pipeline encodes the SVG project cleanly.
    let project = RenderProject::parse(&proj_json).expect("parse project");
    let out_mp4 = tmp.0.join("svg-out.mp4");
    let cancel = AtomicBool::new(false);
    let opts = ExportOptions {
        codec: ExportCodec::H264,
        audio_codec: ExportAudioCodec::None,
        ..ExportOptions::default()
    };
    let summary = export_project_with_alpha_options(
        &gpu,
        &project,
        files,
        0..2,
        &out_mp4,
        &opts,
        AlphaMode::None,
        &cancel,
        &mut |_| {},
    )
    .expect("export SVG project");
    assert_eq!(summary.frames, 2);
    assert!(std::fs::metadata(&out_mp4).expect("mp4 exists").len() > 0);
}

#[test]
fn svg_upscale_fallback_caches_without_evicting_converted_stills() {
    use editor_core::project::{ColorManagement, Project};
    use editor_engine::color_kit::ColorKit;
    use editor_engine::scene::{FrameDrawer, place};
    use editor_gpu::compositing::{Compositor, Picture};
    use std::time::Instant;

    let tmp = TempDir::new("svg-cache-before");
    let svg_path = tmp.0.join("complex.svg");
    // 64x64 SVG with 120 overlapping vector shapes so rasterization at 1024x1024 is measurably non-trivial.
    let mut svg = String::from(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">"##,
    );
    for idx in 0..120u32 {
        let cx = (idx * 7) % 64;
        let cy = (idx * 11) % 64;
        let r = 4 + (idx % 12);
        svg.push_str(&format!(
            r##"<circle cx="{cx}" cy="{cy}" r="{r}" fill="#{0:02x}{1:02x}{2:02x}" fill-opacity="0.7"/>"##,
            (idx * 37) % 255,
            (idx * 73) % 255,
            (idx * 131) % 255,
        ));
    }
    svg.push_str("</svg>");
    std::fs::write(&svg_path, &svg).expect("write complex svg");

    let proj_json = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "svg-cache-proj",
        "name": "SVG Cache Test",
        "metadata": {
            "width": 1024,
            "height": 1024,
            "fps": 30,
            "backgroundColor": "#000000",
            "colorManagement": ColorManagement::aces()
        },
        "media": { "svg0": svg_path.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }],
            "items": [{
                "id": "img0",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 60,
                "type": "image",
                "mediaId": "svg0",
                "sourceWidth": 64,
                "sourceHeight": 64,
                "transform": { "x": 0, "y": 0, "width": 1024, "height": 1024 }
            }],
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "markers": []
        }
    })
    .to_string();
    let project = Project::parse(&proj_json).expect("parse");
    let gpu = Gpu::new(false).expect("gpu");
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(
        &gpu.device,
        format,
        editor_core::project::WorkingFormat::Float16,
    );
    let color = ColorKit::new(&gpu.device, &ColorManagement::aces()).expect("ACES color kit");

    // Preload SVG at intrinsic 64x64 so `draw_layer` hits the upscale fallback for 1024x1024.
    let (rgba, dim) = editor_media::svg::read_svg(&svg_path).expect("read intrinsic");
    assert_eq!(dim, (64, 64));
    let pic = Picture::upload(&gpu.device, &gpu.queue, &rgba, dim);
    let mut pictures = HashMap::new();
    pictures.insert("svg0".to_owned(), (pic, dim));
    let mut media_paths = HashMap::new();
    media_paths.insert("svg0".to_owned(), svg_path.clone());

    let pic_lookup = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &pic_lookup,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths: Some(&media_paths),
        node_cache: None,
        color: Some(&color),
    };

    let svg_cache = editor_engine::svg_targets::SvgRasterCache::new();
    let _svg_guard = svg_cache.enter();

    let t0 = Instant::now();
    let mut t_after_cold = t0;
    for frame in 0..20 {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let placed = drawer.layers(&mut encoder, frame).expect("draw frame");
        assert_eq!(placed.len(), 1);
        gpu.queue.submit(Some(encoder.finish()));
        if frame == 0 {
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            t_after_cold = Instant::now();
        }
    }
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let warm_ms = t_after_cold.elapsed().as_secs_f64() * 1000.0;
    let still_cache_entries = compositor.converted_still_cache_len();
    eprintln!(
        "SVG upscale 20 steady frames (cached): total={elapsed_ms:.2} ms ({:.2} ms/frame avg, {:.2} ms/frame warm), rasterizations={}, converted_still_cache_len={still_cache_entries}",
        elapsed_ms / 20.0,
        warm_ms / 19.0,
        svg_cache.rasterization_count(),
    );
    assert_eq!(
        svg_cache.rasterization_count(),
        1,
        "20 steady frames at the same scale must rasterize only once"
    );
    assert_eq!(
        still_cache_entries, 1,
        "steady zoomed SVG must reuse one converted still entry across frames instead of churning the still cache"
    );

    // 2. Smooth 30-frame scale animation (200 -> 1400 px) must only rasterize at quantized steps.
    let anim_json = serde_json::json!({
        "schemaVersion": "2.1",
        "id": "svg-anim-proj",
        "name": "SVG Scale Anim Test",
        "metadata": { "width": 1440, "height": 1440, "fps": 30, "backgroundColor": "#000000" },
        "media": { "svg0": svg_path.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t0", "kind": "video", "visible": true, "solo": false, "muted": false, "order": 0, "items": [] }],
            "items": [{
                "id": "img0",
                "trackId": "t0",
                "from": 0,
                "durationInFrames": 30,
                "type": "image",
                "mediaId": "svg0",
                "sourceWidth": 64,
                "sourceHeight": 64,
                "transform": { "x": 0, "y": 0, "width": 200, "height": 200 }
            }],
            "transitions": [],
            "keyframes": [{
                "itemId": "img0",
                "lanes": [
                    { "property": "width", "keyframes": [
                        { "id": "kw0", "frame": 0, "value": 200.0, "easing": "linear" },
                        { "id": "kw1", "frame": 29, "value": 1400.0, "easing": "linear" }
                    ]},
                    { "property": "height", "keyframes": [
                        { "id": "kh0", "frame": 0, "value": 200.0, "easing": "linear" },
                        { "id": "kh1", "frame": 29, "value": 1400.0, "easing": "linear" }
                    ]}
                ]
            }],
            "compositions": [],
            "markers": []
        }
    })
    .to_string();
    let anim_project = Project::parse(&anim_json).expect("parse anim project");
    let anim_cache = editor_engine::svg_targets::SvgRasterCache::new();
    {
        let _anim_guard = anim_cache.enter();
        let anim_drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &anim_project,
            pictures: &pic_lookup,
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: None,
            pin: None,
            video: None,
            media_paths: Some(&media_paths),
            node_cache: None,
            color: None,
        };
        for frame in 0..30 {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let placed = anim_drawer
                .layers(&mut encoder, frame)
                .expect("draw anim frame");
            assert_eq!(placed.len(), 1);
            gpu.queue.submit(Some(encoder.finish()));
        }
    }
    let anim_rasters = anim_cache.rasterization_count();
    eprintln!("SVG scale animation 30 frames (200..1400 px): rasterizations={anim_rasters}");
    assert!(
        (2..=6).contains(&anim_rasters),
        "30-frame 200..1400px scale animation should quantize to 2..=6 rasterizations, got {anim_rasters}"
    );

    // 3. Modifying the SVG file on disk automatically invalidates the cached raster.
    let updated_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><rect width="64" height="64" fill="#ff0000"/></svg>"##;
    std::fs::write(&svg_path, updated_svg).expect("overwrite svg");
    let before_reload = svg_cache.rasterization_count();
    {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let placed = drawer
            .layers(&mut encoder, 0)
            .expect("draw after overwrite");
        assert_eq!(placed.len(), 1);
        gpu.queue.submit(Some(encoder.finish()));
    }
    assert_eq!(
        svg_cache.rasterization_count(),
        before_reload + 1,
        "overwriting the SVG file must invalidate the cached raster and re-rasterize once"
    );

    // 4. Explicit bounded LRU eviction keeps cache size within its configured cap.
    let bounded = editor_engine::svg_targets::SvgRasterCache::with_limits(2, 64 * 1024 * 1024);
    for (id, dim) in [("a", 256), ("b", 384), ("c", 512)] {
        bounded
            .get_or_rasterize(&gpu.device, &gpu.queue, id, &svg_path, dim, dim)
            .expect("bounded raster");
    }
    assert!(
        bounded.len() <= 2,
        "bounded SVG cache must not exceed max_entries (2), got {}",
        bounded.len()
    );
    bounded.invalidate_media("c");
    assert!(bounded.len() <= 1);
    bounded.clear();
    assert!(bounded.is_empty());
    assert_eq!(bounded.total_bytes(), 0);
}
