#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::api::EngineApi;
use editor_engine::disk_cache::DiskCacheConfig;
use editor_gpu::device::Gpu;
use proptest::prelude::*;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

fn make_nested_five_layer_json(
    width: u32,
    height: u32,
    bg_hex: &str,
    mid_hex: &str,
    title: &str,
    blur_radius: f64,
) -> String {
    let sub = json!({
        "id": "sub-1",
        "name": "Sub",
        "fps": 30,
        "width": width,
        "height": height,
        "durationInFrames": 60,
        "transitions": [],
        "keyframes": [],
        "tracks": [
            {"id": "st2", "name": "S2", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
            {"id": "st1", "name": "S1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
        ],
        "items": [
            {
                "id": "sub-bg", "type": "shape", "trackId": "st1",
                "from": 0, "durationInFrames": 60,
                "shapeType": "rectangle", "fillColor": bg_hex,
                "transform": {"x": 0, "y": 0, "width": width, "height": height, "rotation": 0, "opacity": 1},
                "effects": [
                    {"id": "fx-sub-blur", "enabled": true, "effect": {"type": "gpu-effect", "gpuEffectType": "gpu-gaussian-blur", "params": {"radius": blur_radius, "samples": 16}}}
                ]
            },
            {
                "id": "sub-circle", "type": "shape", "trackId": "st2",
                "from": 0, "durationInFrames": 60,
                "shapeType": "circle", "fillColor": "#33aaee",
                "transform": {"x": 20, "y": -10, "width": height / 2, "height": height / 2, "rotation": 0, "opacity": 1}
            }
        ]
    });
    json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "p-rg",
        "name": "RenderGraph Parity",
        "metadata": {
            "width": width,
            "height": height,
            "fps": 30,
            "backgroundColor": "#101218"
        },
        "timeline": {
            "tracks": [
                {"id": "v5", "name": "V5", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "v4", "name": "V4", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "v3", "name": "V3", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "v2", "name": "V2", "kind": "video", "order": 3, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "v1", "name": "V1", "kind": "video", "order": 4, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
            ],
            "items": [
                {
                    "id": "bg-comp", "type": "composition", "trackId": "v1",
                    "compositionId": "sub-1", "from": 0, "durationInFrames": 60,
                    "compositionWidth": width, "compositionHeight": height, "sourceStart": 0, "speed": 1,
                    "transform": {"x": 0, "y": 0, "width": width, "height": height, "rotation": 0, "opacity": 1}
                },
                {
                    "id": "mid-rect", "type": "shape", "trackId": "v2",
                    "from": 0, "durationInFrames": 60,
                    "shapeType": "rectangle", "fillColor": mid_hex,
                    "transform": {"x": -40, "y": 20, "width": width / 3, "height": height / 3, "rotation": 12, "opacity": 0.9},
                    "effects": [
                        {"id": "fx-blur", "enabled": true, "effect": {"type": "gpu-effect", "gpuEffectType": "gpu-gaussian-blur", "params": {"radius": blur_radius, "samples": 16}}}
                    ]
                },
                {
                    "id": "mid-adj", "type": "adjustment", "trackId": "v3",
                    "from": 0, "durationInFrames": 60,
                    "effects": [
                        {"id": "fx-c", "enabled": true, "effect": {"type": "gpu-effect", "gpuEffectType": "gpu-contrast", "params": {"contrast": 1.18}}},
                        {"id": "fx-v", "enabled": true, "effect": {"type": "gpu-effect", "gpuEffectType": "gpu-vignette", "params": {"amount": 0.25}}}
                    ]
                },
                {
                    "id": "badge-star", "type": "shape", "trackId": "v4",
                    "from": 0, "durationInFrames": 60,
                    "shapeType": "star", "fillColor": "#eedd55", "points": 5, "innerRadius": 0.45,
                    "transform": {"x": 80, "y": -40, "width": width / 6, "height": width / 6, "rotation": 0, "opacity": 1}
                },
                {
                    "id": "top-title", "type": "text", "trackId": "v5",
                    "from": 0, "durationInFrames": 60,
                    "text": title, "color": "#ffffff", "fontSize": (height / 10).max(16),
                    "transform": {"x": 0, "y": -(height as i64 / 4), "width": (width * 3) / 4, "height": height / 4, "rotation": 0, "opacity": 1}
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [sub]
        }
    })
    .to_string()
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ve-rg-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn ssd_disk_cache_hits_after_restart_and_matches_cold_byte_for_byte() {
    let gpu = Gpu::new(true).expect("GPU");
    let cache_dir = temp_dir("ssd-parity");
    let quota = 64 * 1024 * 1024;

    let j1 = make_nested_five_layer_json(320, 180, "#224466", "#cc5533", "FIRST TITLE", 6.0);
    let j2 = make_nested_five_layer_json(320, 180, "#224466", "#cc5533", "SECOND TITLE", 6.0);

    // 1. Cold render of j1 populating SSD disk cache
    let api1 = EngineApi::open(&j1, HashMap::new())
        .expect("open j1")
        .with_disk_cache(DiskCacheConfig::with_dir(&cache_dir, quota));
    let (_, _, _, diag1) = api1
        .render_frame_rgba_with_diagnostics(&gpu, 5, false)
        .expect("render j1");
    assert_eq!(diag1.ssd_hits, 0);
    assert!(
        diag1.ssd_bytes > 0,
        "SSD cache should store intermediate nodes"
    );

    // 2. Restart (fresh EngineApi) with j2 (top title changed), reading from existing SSD cache
    let api2_cached = EngineApi::open(&j2, HashMap::new())
        .expect("open j2 cached")
        .with_disk_cache(DiskCacheConfig::with_dir(&cache_dir, quota));
    let (w_c, h_c, pixels_cached, diag2) = api2_cached
        .render_frame_rgba_with_diagnostics(&gpu, 5, false)
        .expect("render j2 cached");
    assert!(
        diag2.ssd_hits >= 1,
        "expected SSD Disk Cache hit for unchanged lower stack, got diag={diag2:?}"
    );
    assert!(
        diag2.rendered_nodes < diag2.total_nodes,
        "cached render must skip lower subgraph nodes: diag={diag2:?}"
    );

    // 3. Cold render of j2 with empty cache dir: must match byte-for-byte!
    let cold_dir = temp_dir("cold-ref");
    let api2_cold = EngineApi::open(&j2, HashMap::new())
        .expect("open j2 cold")
        .with_disk_cache(DiskCacheConfig::with_dir(&cold_dir, quota));
    let (w_r, h_r, pixels_cold, diag_cold) = api2_cold
        .render_frame_rgba_with_diagnostics(&gpu, 5, false)
        .expect("render j2 cold");
    assert_eq!(diag_cold.ssd_hits, 0);
    assert_eq!((w_c, h_c), (w_r, h_r));
    assert_eq!(
        pixels_cached, pixels_cold,
        "SSD cached top-title render must match cold render byte for byte"
    );

    let _ = std::fs::remove_dir_all(&cache_dir);
    let _ = std::fs::remove_dir_all(&cold_dir);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(6))]
    #[test]
    fn proptest_cached_versus_cold_pixel_identity(
        r in 20u8..220u8,
        g in 20u8..220u8,
        b in 20u8..220u8,
        suffix in 1u32..500u32,
    ) {
        let gpu = Gpu::new(true).expect("GPU");
        let cache_dir = temp_dir("proptest");
        let quota = 32 * 1024 * 1024;
        let bg = format!("#{r:02x}{g:02x}{b:02x}");
        let mid = format!("#{:02x}{:02x}{:02x}", 255 - r, g, b);

        let j1 = make_nested_five_layer_json(160, 90, &bg, &mid, "BASE", 4.0);
        let j2 = make_nested_five_layer_json(160, 90, &bg, &mid, &format!("T-{suffix}"), 4.0);

        let api1 = EngineApi::open(&j1, HashMap::new())
            .unwrap()
            .with_disk_cache(DiskCacheConfig::with_dir(&cache_dir, quota));
        let _ = api1.render_frame_rgba_with_diagnostics(&gpu, 2, false).unwrap();

        let api_cached = EngineApi::open(&j2, HashMap::new())
            .unwrap()
            .with_disk_cache(DiskCacheConfig::with_dir(&cache_dir, quota));
        let (_, _, cached_pixels, diag) =
            api_cached.render_frame_rgba_with_diagnostics(&gpu, 2, false).unwrap();
        prop_assert!(diag.ssd_hits >= 1);

        let cold_dir = temp_dir("proptest-cold");
        let api_cold_graph = EngineApi::open(&j2, HashMap::new())
            .unwrap()
            .with_disk_cache(DiskCacheConfig::with_dir(&cold_dir, quota));
        let (_, _, cold_graph_pixels, diag_cold) =
            api_cold_graph.render_frame_rgba_with_diagnostics(&gpu, 2, false).unwrap();
        prop_assert_eq!(diag_cold.ssd_hits, 0);
        prop_assert_eq!(&cached_pixels, &cold_graph_pixels);

        let api_cold = EngineApi::open(&j2, HashMap::new()).unwrap();
        let (_, _, cold_pixels) = api_cold.render_frame_rgba(&gpu, 2, false).unwrap();
        let max_diff = cached_pixels
            .iter()
            .zip(&cold_pixels)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        prop_assert!(max_diff <= 1, "single-pass export diverged by {max_diff} LSB");

        let _ = std::fs::remove_dir_all(&cache_dir);
        let _ = std::fs::remove_dir_all(&cold_dir);
    }
}

#[test]
fn top_title_edit_beats_cold_render_by_at_least_2x() {
    let gpu = Gpu::new(true).expect("GPU");
    let cache_dir = temp_dir("perf-2x");
    let quota = 256 * 1024 * 1024;

    // 1080p 5-layer nested composition with heavy lower Gaussian blur stack + adjustment.
    let j1 = make_nested_five_layer_json(1920, 1080, "#1c3355", "#bb4422", "TITLE A", 18.0);
    let j2 = make_nested_five_layer_json(1920, 1080, "#1c3355", "#bb4422", "TITLE B", 18.0);
    let p1 = Project::parse(&j1).expect("p1");
    let p2 = Project::parse(&j2).expect("p2");

    let working = editor_gpu::working::WorkingFormat::Float16;
    let compositor = editor_gpu::compositing::Compositor::new(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        working,
    );
    let pool = compositor.pool().clone();
    let effects = editor_engine::kits::Effects::with_pool(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        working,
        pool.clone(),
    )
    .expect("effects");
    let texts = editor_engine::kits::Texts::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
    let transitions = editor_engine::kits::Transitions::with_pool(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        working,
        pool.clone(),
    )
    .expect("transitions");
    let pin = editor_gpu::compositing::pin::PinWarper::with_pool(
        &gpu.device,
        wgpu::TextureFormat::Rgba16Float,
        pool,
    );
    let effect_kit = effects.kit();
    let text_kit = texts.kit(&gpu.queue);
    let transition_kit = transitions.kit();
    let render_once =
        |proj: &Project, node_cache: Option<&editor_engine::render_graph::TwoTierNodeCache>| {
            let no_pic =
                |_: &str| -> Option<(&editor_gpu::compositing::Picture, (u32, u32))> { None };
            let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bench-target"),
                size: wgpu::Extent3d {
                    width: 1920,
                    height: 1080,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let drawer = editor_engine::scene::FrameDrawer {
                device: &gpu.device,
                queue: Some(&gpu.queue),
                compositor: &compositor,
                format: wgpu::TextureFormat::Rgba16Float,
                project: proj,
                pictures: &no_pic,
                place: &editor_engine::scene::place,
                text: Some(&text_kit),
                lottie: None,
                transitions: Some(&transition_kit),
                effects: Some(&effect_kit),
                pin: Some(&pin),
                video: None,
                media_paths: None,
                node_cache,
                svg_cache: None,
                color: None,
            };
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let (placed, diag) = drawer
                .layers_with_diagnostics(&mut enc, 5, (1920, 1080), false)
                .expect("layers");
            let resolved = drawer.resolve(&placed).expect("resolve");
            compositor.encode_layers(&gpu.device, &mut enc, &target, proj.background, &resolved);
            gpu.queue.submit([enc.finish()]);
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            if let Some(c) = node_cache {
                c.flush_pending_disk_writes(&gpu.device).expect("flush");
            }
            diag
        };

    // Warm up GPU pipelines cleanly before timing.
    let _ = render_once(&p1, None);

    // Populate VRAM + SSD cache using p1.
    let vram_cache = editor_engine::render_graph::TwoTierNodeCache::open(
        256 * 1024 * 1024,
        Some(DiskCacheConfig::with_dir(&cache_dir, quota)),
    )
    .expect("cache");
    let _ = render_once(&p1, Some(&vram_cache));

    let t_cold = Instant::now();
    for _ in 0..3 {
        let _ = render_once(&p2, None);
    }
    let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0 / 3.0;

    let t_vram = Instant::now();
    let mut vram_diag = Default::default();
    for _ in 0..3 {
        vram_diag = render_once(&p2, Some(&vram_cache));
    }
    let vram_ms = t_vram.elapsed().as_secs_f64() * 1000.0 / 3.0;
    assert!(vram_diag.vram_hits >= 1, "expected VRAM hit: {vram_diag:?}");
    let ratio = cold_ms / vram_ms.max(0.001);
    assert!(
        ratio >= 2.0,
        "cached top-title re-render ({vram_ms:.2} ms) must beat cold render ({cold_ms:.2} ms) by >= 2x (got {ratio:.2}x)"
    );
    println!("render_graph_cache: cold_ms={cold_ms:.2} vram_ms={vram_ms:.2} speedup={ratio:.2}x");

    let _ = std::fs::remove_dir_all(&cache_dir);
}

#[test]
fn uncached_export_render_graph_matches_cached_render_byte_for_byte() {
    let gpu = Gpu::new(true).expect("GPU");
    let json = make_nested_five_layer_json(320, 180, "#243b55", "#d95f43", "PARITY CHECK", 6.0);

    let api_uncached = EngineApi::open(&json, HashMap::new()).expect("open uncached");
    let (w_u, h_u, px_uncached, diag_u) = api_uncached
        .render_frame_rgba_with_diagnostics(&gpu, 5, false)
        .expect("render uncached");
    assert_eq!(diag_u.vram_hits, 0);
    assert_eq!(diag_u.ssd_hits, 0);

    let api_cached = EngineApi::open(&json, HashMap::new())
        .expect("open cached")
        .with_disk_cache(DiskCacheConfig::with_dir(
            temp_dir("uncached-vs-cached"),
            32 * 1024 * 1024,
        ));
    let (w_c, h_c, px_cached, _) = api_cached
        .render_frame_rgba_with_diagnostics(&gpu, 5, false)
        .expect("render cached");
    assert_eq!((w_u, h_u), (w_c, h_c));
    assert_eq!(
        px_uncached, px_cached,
        "node_cache=None unified RenderGraph execution must match cached render byte for byte"
    );
    let _ = std::fs::remove_dir_all(temp_dir("uncached-vs-cached"));
}

#[test]
fn node_cache_caches_and_invalidates_media_fingerprints() {
    let dir = temp_dir("fp-ttl");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let file_path = dir.join("clip.bin");
    std::fs::write(&file_path, b"initial-content").expect("write initial");

    let mut files = HashMap::new();
    files.insert("m1".to_owned(), file_path.clone());

    let cache = editor_engine::render_graph::TwoTierNodeCache::with_vram_budget(1024 * 1024);
    let first = cache.media_fingerprints_for(&files);
    assert_eq!(first["m1"].byte_len, b"initial-content".len() as u64);

    // Overwrite with larger payload; within TTL window cached fingerprint is returned until invalidated.
    std::fs::write(&file_path, b"updated-larger-payload").expect("write updated");
    let cached = cache.media_fingerprints_for(&files);
    assert_eq!(cached["m1"].byte_len, first["m1"].byte_len);

    cache.invalidate_media_fingerprints();
    let refreshed = cache.media_fingerprints_for(&files);
    assert_eq!(
        refreshed["m1"].byte_len,
        b"updated-larger-payload".len() as u64
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cached_multiply_prefix_over_transparent_background_matches_uncached() {
    let gpu = Gpu::new(true).expect("GPU");
    let dir = temp_dir("multiply-prefix");
    let json = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "multiply-prefix",
        "name": "Multiply Prefix",
        "metadata": { "width": 128, "height": 72, "fps": 30, "backgroundColor": "#ff0000" },
        "media": {},
        "timeline": {
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "tracks": [
                {"id": "t1", "name": "T1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "t2", "name": "T2", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                {"id": "t3", "name": "T3", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
            ],
            "items": [
                {
                    "id": "low1", "trackId": "t3", "from": 0, "durationInFrames": 30,
                    "type": "shape", "shapeType": "rectangle", "fillColor": "#00ff00",
                    "transform": { "x": -30, "y": 0, "width": 40, "height": 40 }
                },
                {
                    "id": "low2", "trackId": "t2", "from": 0, "durationInFrames": 30,
                    "type": "shape", "shapeType": "rectangle", "fillColor": "#0000ff",
                    "transform": { "x": 30, "y": 0, "width": 40, "height": 40 }
                },
                {
                    "id": "top-mult", "trackId": "t1", "from": 0, "durationInFrames": 30,
                    "type": "shape", "shapeType": "rectangle", "fillColor": "#808080",
                    "blendMode": "multiply",
                    "transform": { "x": 0, "y": 0, "width": 128, "height": 72 }
                }
            ]
        }
    })
    .to_string();

    let uncached = EngineApi::open(&json, HashMap::new()).expect("open uncached");
    let (_, _, px_uncached) = uncached
        .render_frame_rgba(&gpu, 0, false)
        .expect("render uncached");

    let cached_one = EngineApi::open(&json, HashMap::new())
        .expect("open cached")
        .with_disk_cache(DiskCacheConfig::with_dir(&dir, 16 * 1024 * 1024));
    let (_, _, px_cached_1, _) = cached_one
        .render_frame_rgba_with_diagnostics(&gpu, 0, false)
        .expect("render cached miss");
    let cached_two = EngineApi::open(&json, HashMap::new())
        .expect("open cached 2")
        .with_disk_cache(DiskCacheConfig::with_dir(&dir, 16 * 1024 * 1024));
    let (_, _, px_cached_2, diag) = cached_two
        .render_frame_rgba_with_diagnostics(&gpu, 0, false)
        .expect("render cached hit");
    assert!(
        diag.ssd_hits >= 1,
        "expected SSD hit on CompositePrefix: {diag:?}"
    );

    let max_diff_hit = px_uncached
        .iter()
        .zip(&px_cached_2)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff_hit <= 1,
        "cached multiply prefix diverged from uncached by {max_diff_hit} LSB (uncached corner {:?}, cached {:?})",
        &px_uncached[0..4],
        &px_cached_2[0..4]
    );
    assert_eq!(px_cached_1, px_cached_2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shared_node_cache_invalidates_when_png_media_path_changes() {
    let gpu = Gpu::new(true).expect("GPU");
    let dir = temp_dir("png-swap");
    let cache_dir = dir.join("cache");
    std::fs::create_dir_all(&dir).expect("mkdir");

    let write_solid_png = |path: &std::path::Path, rgba: [u8; 4]| {
        let mut buf = Vec::with_capacity(16 * 16 * 4);
        for _ in 0..(16 * 16) {
            buf.extend_from_slice(&rgba);
        }
        let file = std::fs::File::create(path).expect("create png");
        let mut enc = png::Encoder::new(file, 16, 16);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("header");
        writer.write_image_data(&buf).expect("data");
    };

    let png_red = dir.join("red.png");
    let png_green = dir.join("green.png");
    write_solid_png(&png_red, [255, 0, 0, 255]);
    write_solid_png(&png_green, [0, 255, 0, 255]);

    let json = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "png-swap",
        "name": "PNG Swap",
        "metadata": { "width": 64, "height": 64, "fps": 30, "backgroundColor": "#000000" },
        "media": { "img1": "placeholder.png" },
        "timeline": {
            "transitions": [],
            "keyframes": [],
            "compositions": [],
            "tracks": [
                {"id": "t1", "name": "T1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
            ],
            "items": [
                {
                    "id": "clip1", "trackId": "t1", "from": 0, "durationInFrames": 30,
                    "type": "image", "mediaId": "img1",
                    "transform": { "x": 0, "y": 0, "width": 64, "height": 64 },
                    "effects": [{ "id": "fx1", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-contrast", "params": { "contrast": 1.0 } } }]
                }
            ]
        }
    })
    .to_string();

    let mut media1 = HashMap::new();
    media1.insert("img1".to_owned(), png_red);
    let api1 = EngineApi::open(&json, media1)
        .expect("open 1")
        .with_disk_cache(DiskCacheConfig::with_dir(&cache_dir, 16 * 1024 * 1024));
    let (_, _, px1, _) = api1
        .render_frame_rgba_with_diagnostics(&gpu, 0, false)
        .expect("render 1");
    assert!(
        px1[0] > 200 && px1[1] < 20,
        "expected red pixel, got {:?}",
        &px1[0..4]
    );

    let mut media2 = HashMap::new();
    media2.insert("img1".to_owned(), png_green);
    let api2 = EngineApi::open(&json, media2)
        .expect("open 2")
        .with_disk_cache(DiskCacheConfig::with_dir(&cache_dir, 16 * 1024 * 1024));
    let (_, _, px2, _) = api2
        .render_frame_rgba_with_diagnostics(&gpu, 0, false)
        .expect("render 2");
    assert!(
        px2[1] > 200 && px2[0] < 20,
        "expected green pixel after overriding image media path on shared cache, got {:?}",
        &px2[0..4]
    );

    let _ = std::fs::remove_dir_all(&dir);
}
