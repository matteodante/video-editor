//! Finding 9 regression tests: `Scene3dAssetCache` file-identity glTF invalidation, exact
//! non-rounded lit-quad geometry, and bounded LRU caches across long animated-size runs.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use support::{pixel, readback_rgba8};

fn build_solid_cube_glb(rgba: [u8; 4], extra_pad_bytes: usize) -> Vec<u8> {
    support::build_solid_cube_glb(40.0, rgba, (4, 4), extra_pad_bytes)
}

#[test]
fn gltf_cache_invalidates_when_file_overwritten_at_same_path() {
    let dir = std::env::temp_dir().join(format!("ve_gltf_stamp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let glb_path = dir.join("cube.glb");
    std::fs::write(&glb_path, build_solid_cube_glb([240, 20, 20, 255], 0)).unwrap();

    let proj_json = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "gltf-stamp",
        "name": "gltf-stamp",
        "metadata": { "width": 160, "height": 90, "fps": 30 },
        "media": { "m0": glb_path.to_string_lossy() },
        "timeline": {
            "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }],
            "items": [{
                "id": "g0", "type": "gltf", "trackId": "t0", "mediaId": "m0", "from": 0, "durationInFrames": 5,
                "scale": 1.0, "iblIntensity": 1.0,
                "transform": { "x": 0, "y": 0, "width": 100, "height": 100 },
                "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
            }],
            "lights": [{
                "id": "amb", "name": "A", "trackId": "t0", "from": 0, "durationInFrames": 5,
                "kind": "ambient", "color": [1.0, 1.0, 1.0], "intensity": 1.0
            }],
            "transitions": [], "keyframes": [], "compositions": []
        }
    })
    .to_string();
    let project = Project::parse(&proj_json).unwrap();
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let files: HashMap<String, PathBuf> = [("m0".into(), glb_path.clone())].into();

    let render_center = |cache: &mut Scene3dAssetCache| -> [u8; 4] {
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gltf stamp target"),
            size: wgpu::Extent3d {
                width: 160,
                height: 90,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let empty = |_: &str| None;
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &project,
            pictures: &empty,
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: None,
            pin: None,
            video: None,
            media_paths: Some(&files),
            node_cache: None,
            svg_cache: None,
            color: None,
        };
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            cache,
            &mut enc,
            0,
            (160, 90),
            true,
            Scene3dViewOptions::default(),
        )
        .unwrap();
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        let rgba = readback_rgba8(&gpu, &target);
        pixel(&rgba, 160, 80, 45)
    };

    let px_red = render_center(&mut cache);
    assert!(
        px_red[0] > 180 && px_red[1] < 80,
        "initial GLB must render red, got {px_red:?}"
    );
    assert_eq!(cache.cached_gltf_count(), 1);

    // Overwrite the exact same file path with a green GLB (different byte_len & mtime).
    std::fs::write(&glb_path, build_solid_cube_glb([20, 240, 20, 255], 16)).unwrap();
    let px_green = render_center(&mut cache);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        px_green[1] > 180 && px_green[0] < 80,
        "overwritten GLB at same path must reload green instead of serving stale red, got {px_green:?}"
    );
    assert_eq!(
        cache.cached_gltf_count(),
        1,
        "stale GLB entry for the overwritten path must be evicted"
    );
}

#[test]
fn lit_quad_uses_exact_fractional_size_without_rounding_collision() {
    // Two lit quads whose unscaled widths (1.51 and 2.49) both round to `2`, scaled 40x in X:
    // - Quad A (1.51 * 40 = 60.4 px wide) must leave x = center + 40 BLACK.
    // - Quad B (2.49 * 40 = 99.6 px wide) must paint x = center + 40 WHITE.
    // Rounding the mesh key to `(u32, u32)` would give Quad B Quad A's 1.51-wide mesh.
    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let white_px: Vec<u8> = (0..16 * 16).flat_map(|_| [255u8, 255, 255, 255]).collect();
    let white = Picture::upload(&gpu.device, &gpu.queue, &white_px, (16, 16));

    let make = |width: f64| {
        Project::parse(
            &json!({
                "schemaVersion": SCHEMA_VERSION,
                "id": "frac-quad",
                "name": "frac-quad",
                "metadata": { "width": 200, "height": 100, "fps": 30, "backgroundColor": "#000000" },
                "media": { "w": "w.png" },
                "timeline": {
                    "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }],
                    "items": [{
                        "id": "q", "type": "image", "trackId": "t0", "mediaId": "w", "from": 0, "durationInFrames": 5,
                        "fit": "stretch",
                        "transform": { "x": 0, "y": 0, "width": width, "height": 40.0, "opacity": 1.0 },
                        "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [4000, 100, 100] },
                        "material3d": { "acceptsLights": true, "receivesShadows": false, "castsShadows": false, "metallic": 0.0, "roughness": 1.0 }
                    }],
                    "lights": [{
                        "id": "amb", "name": "A", "trackId": "t0", "from": 0, "durationInFrames": 5,
                        "kind": "ambient", "color": [1.0, 1.0, 1.0], "intensity": 1.0
                    }],
                    "transitions": [], "keyframes": [], "compositions": []
                }
            })
            .to_string(),
        )
        .unwrap()
    };

    let render_probe = |proj: &Project, cache: &mut Scene3dAssetCache| -> [u8; 4] {
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("frac quad target"),
            size: wgpu::Extent3d {
                width: 200,
                height: 100,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let lookup = |_: &str| Some((&white, (16, 16)));
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: proj,
            pictures: &lookup,
            place: &place,
            text: None,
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
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            cache,
            &mut enc,
            0,
            (200, 100),
            true,
            Scene3dViewOptions::default(),
        )
        .unwrap();
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        let rgba = readback_rgba8(&gpu, &target);
        pixel(&rgba, 200, 140, 50)
    };

    let p_narrow = make(1.51);
    let p_wide = make(2.49);
    let px_narrow = render_probe(&p_narrow, &mut cache);
    let px_wide = render_probe(&p_wide, &mut cache);
    assert!(
        px_narrow[0] < 20,
        "1.51*40=60.4px quad must not cover x=center+40, got {px_narrow:?}"
    );
    assert!(
        px_wide[0] > 200,
        "2.49*40=99.6px quad must cover x=center+40 (no rounded-key reuse of 1.51 mesh), got {px_wide:?}"
    );
}

#[test]
fn asset_cache_stays_bounded_over_long_animated_size_and_gltf_run() {
    let dir = std::env::temp_dir().join(format!("ve_asset_bound_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 40 distinct GLB files (> 32 cap) plus 320 frames of animated extrusion + lit-quad sizes (> 256 cap).
    let mut media_json = serde_json::Map::new();
    let mut files: HashMap<String, PathBuf> = HashMap::new();
    let mut gltf_items = Vec::new();
    let base_glb = build_solid_cube_glb([180, 190, 210, 255], 0);
    for i in 0..40usize {
        let mid = format!("g{i}");
        let path = dir.join(format!("cube_{i}.glb"));
        std::fs::write(&path, &base_glb).unwrap();
        media_json.insert(mid.clone(), json!(path.to_string_lossy()));
        files.insert(mid.clone(), path);
        gltf_items.push(json!({
            "id": format!("gltf_{i}"), "type": "gltf", "trackId": "t2", "mediaId": mid,
            "from": i as i64 * 8, "durationInFrames": 8, "scale": 0.5, "iblIntensity": 0.5,
            "transform": { "x": -60, "y": 0, "width": 60, "height": 60 },
            "transform3d": { "is3d": true, "position": [-60, 0, 0], "scale": [100, 100, 100] }
        }));
    }
    media_json.insert("w".into(), json!("w.png"));

    let mut items = vec![
        json!({
            "id": "ext", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 320,
            "shapeType": "rectangle", "fillColor": "#cc5533",
            "transform": { "x": 0, "y": 0, "width": 40.0, "height": 40.0 },
            "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] },
            "extrusion": { "depth": 12.0, "bevelStyle": "none" }
        }),
        json!({
            "id": "card", "type": "image", "trackId": "t1", "mediaId": "w", "from": 0, "durationInFrames": 320,
            "fit": "stretch",
            "transform": { "x": 60, "y": 0, "width": 30.0, "height": 30.0 },
            "transform3d": { "is3d": true, "position": [60, 0, 0], "scale": [100, 100, 100] },
            "material3d": { "acceptsLights": true, "receivesShadows": false, "castsShadows": false }
        }),
    ];
    items.extend(gltf_items);

    let proj = Project::parse(
        &json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "asset-bound",
            "name": "asset-bound",
            "metadata": { "width": 160, "height": 90, "fps": 30 },
            "media": Value::Object(media_json),
            "timeline": {
                "tracks": [
                    { "id": "t0", "name": "Ext", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                    { "id": "t1", "name": "Card", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                    { "id": "t2", "name": "Gltf", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
                ],
                "items": items,
                "lights": [{
                    "id": "amb", "name": "A", "trackId": "t0", "from": 0, "durationInFrames": 320,
                    "kind": "ambient", "color": [1.0, 1.0, 1.0], "intensity": 1.0
                }],
                "keyframes": [
                    {
                        "itemId": "ext",
                        "lanes": [{
                            "property": "width",
                            "keyframes": [
                                { "id": "ek0", "frame": 0, "value": 40.0, "easing": "linear" },
                                { "id": "ek1", "frame": 319, "value": 359.0, "easing": "linear" }
                            ]
                        }]
                    },
                    {
                        "itemId": "card",
                        "lanes": [{
                            "property": "width",
                            "keyframes": [
                                { "id": "ck0", "frame": 0, "value": 30.0, "easing": "linear" },
                                { "id": "ck1", "frame": 319, "value": 349.0, "easing": "linear" }
                            ]
                        }]
                    }
                ],
                "transitions": [], "compositions": []
            }
        })
        .to_string(),
    )
    .unwrap();

    let gpu = Gpu::new(false).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let white_px: Vec<u8> = (0..16 * 16).flat_map(|_| [255u8, 255, 255, 255]).collect();
    let white = Picture::upload(&gpu.device, &gpu.queue, &white_px, (16, 16));
    let lookup = |id: &str| (id == "w").then_some((&white, (16, 16)));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &proj,
        pictures: &lookup,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: None,
        pin: None,
        video: None,
        media_paths: Some(&files),
        node_cache: None,
        svg_cache: None,
        color: None,
    };

    for f in 0..320i64 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            f,
            (160, 90),
            true,
            Scene3dViewOptions::default(),
        )
        .unwrap();
        drop(placed);
        gpu.queue.submit([enc.finish()]);
    }
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        cache.cached_extrusion_count() > 0 && cache.cached_extrusion_count() <= 256,
        "extrusion cache must be populated and bounded <= 256, got {}",
        cache.cached_extrusion_count()
    );
    assert!(
        cache.cached_extrusion_bytes() <= 64 * 1024 * 1024,
        "extrusion cache bytes exceeded 64 MiB: {}",
        cache.cached_extrusion_bytes()
    );
    assert!(
        cache.cached_gltf_count() > 0 && cache.cached_gltf_count() <= 32,
        "glTF cache must be populated and bounded <= 32, got {}",
        cache.cached_gltf_count()
    );
    assert!(
        cache.cached_gltf_bytes() <= 128 * 1024 * 1024,
        "glTF cache bytes exceeded 128 MiB: {}",
        cache.cached_gltf_bytes()
    );
    assert_eq!(
        cache.cached_lit_quad_count(),
        1,
        "lit quad cache must reuse a single unit mesh"
    );
    drop(cache);
    assert_eq!(compositor.pool().live_bytes(), 0);
}
