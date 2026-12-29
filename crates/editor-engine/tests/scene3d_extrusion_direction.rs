//! GPU pixel tests for 3D extrusion direction (`both` default, `back`, `front`):
//! - Verifies `both` spans `[-depth/2, +depth/2]`, `back` spans `[0, +depth]`, and `front` spans
//!   `[-depth, 0]` relative to the layer plane `z = 0` from a side-on 3D camera.
//! - Verifies legacy projects omitting `direction` default to `both` with byte-identical output.
//! - Measures 1080p 20-layer cost with zero texture-pool leaks.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

mod support;

use editor_core::compose::Scene;
use editor_core::project::{CameraViewPreset, Project, SCHEMA_VERSION};
use editor_core::scene3d_camera::resolve_camera_state;
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use glam::{Mat4, Vec3, Vec4};
use std::collections::HashMap;
use std::time::Instant;
use support::make_render_target;

const W: u32 = 320;
const H: u32 = 200;

fn make_target(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat) -> wgpu::Texture {
    make_render_target(
        &gpu.device,
        "scene3d extrusion direction target",
        size,
        format,
    )
}

fn render_pixels(gpu: &Gpu, project: &Project) -> Vec<[f32; 4]> {
    let media: HashMap<String, (Picture, (u32, u32))> = HashMap::new();
    support::render_scene3d_f32(gpu, project, &media, 0, false, false)
}

fn project_world_to_pixel(project: &Project, size: (u32, u32), world: Vec3) -> (u32, u32) {
    let scene = Scene::root_at(project, size);
    let cam = resolve_camera_state(&scene, 0, CameraViewPreset::ActiveCamera, None);
    let vp = Mat4::from_cols_array(&cam.view_proj);
    let clip = vp * Vec4::new(world.x, world.y, world.z, 1.0);
    let ndc = clip.truncate() / clip.w;
    let px = ((ndc.x * 0.5 + 0.5) * size.0 as f32)
        .round()
        .clamp(0.0, (size.0 - 1) as f32) as u32;
    let py = ((0.5 - ndc.y * 0.5) * size.1 as f32)
        .round()
        .clamp(0.0, (size.1 - 1) as f32) as u32;
    (px, py)
}

fn px_at(px: &[[f32; 4]], w: u32, x: u32, y: u32) -> [f32; 4] {
    px[(y * w + x) as usize]
}

fn side_view_extrusion_project(direction_json: &str) -> Project {
    let json = format!(
        r##"{{
            "schemaVersion": "{SCHEMA_VERSION}",
            "id": "ext-dir-test",
            "name": "Extrusion Direction",
            "metadata": {{ "width": {W}, "height": {H}, "fps": 30 }},
            "timeline": {{
                "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
                "cameras": [{{
                    "id": "cam1",
                    "name": "Side Cam",
                    "from": 0,
                    "durationInFrames": 30,
                    "mode": "twoNode",
                    "position": [320, 0, 0],
                    "pointOfInterest": [0, 0, 0],
                    "focalLengthMm": 50,
                    "filmSizeMm": 36
                }}],
                "lights": [{{
                    "id": "amb1",
                    "name": "Ambient",
                    "from": 0,
                    "durationInFrames": 30,
                    "kind": "ambient",
                    "color": [1, 1, 1],
                    "intensity": 1.0
                }}],
                "items": [{{
                    "id": "slab",
                    "type": "shape",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 30,
                    "shapeType": "rectangle",
                    "fillColor": "#ff2222",
                    "transform": {{ "x": 0, "y": 0, "width": 120, "height": 120 }},
                    "transform3d": {{ "is3d": true, "position": [0, 0, 0] }},
                    "extrusion": {{
                        "depth": 80,
                        {direction_json}
                        "bevelStyle": "none",
                        "bevelDepth": 0,
                        "frontMaterial": {{ "baseColor": [1, 0.1, 0.1, 1], "acceptsLights": false }},
                        "sideMaterial": {{ "baseColor": [1, 0.1, 0.1, 1], "acceptsLights": false }}
                    }}
                }}],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }}
        }}"##
    );
    let project = Project::parse(&json).expect("parse project");
    assert!(
        project.warnings.is_empty(),
        "unexpected parse warnings for `{direction_json}`: {:?}",
        project.warnings
    );
    project
}

#[test]
fn extrusion_direction_both_back_front_match_expected_z_spans() {
    let gpu = Gpu::new(true).expect("GPU");

    let p_default = side_view_extrusion_project("");
    let p_both = side_view_extrusion_project(r#""direction": "both","#);
    let p_back = side_view_extrusion_project(r#""direction": "back","#);
    let p_front = side_view_extrusion_project(r#""direction": "front","#);

    let px_default = render_pixels(&gpu, &p_default);
    let px_both = render_pixels(&gpu, &p_both);
    let px_back = render_pixels(&gpu, &p_back);
    let px_front = render_pixels(&gpu, &p_front);

    // Omitting `direction` must remain identical to `"both"`.
    assert_eq!(px_default, px_both, "default extrusion must match `both`");

    // Sample points along the side wall at x = +60 (facing the side camera at x = +320) for 4 Z depths.
    let probe = |buf: &[[f32; 4]], z: f32| -> f32 {
        let (px, py) = project_world_to_pixel(&p_both, (W, H), Vec3::new(60.0, 0.0, z));
        px_at(buf, W, px, py)[0]
    };

    // `both`: z in [-40, +40] -> -20 and +20 hit, -60 and +60 miss.
    assert!(probe(&px_both, -60.0) < 0.05, "both z=-60 should be empty");
    assert!(
        probe(&px_both, -20.0) > 0.7,
        "both z=-20 should be extruded"
    );
    assert!(probe(&px_both, 20.0) > 0.7, "both z=+20 should be extruded");
    assert!(probe(&px_both, 60.0) < 0.05, "both z=+60 should be empty");

    // `back`: z in [0, +80] -> +20 and +60 hit, -60 and -20 miss.
    assert!(probe(&px_back, -60.0) < 0.05, "back z=-60 should be empty");
    assert!(probe(&px_back, -20.0) < 0.05, "back z=-20 should be empty");
    assert!(probe(&px_back, 20.0) > 0.7, "back z=+20 should be extruded");
    assert!(probe(&px_back, 60.0) > 0.7, "back z=+60 should be extruded");

    // `front`: z in [-80, 0] -> -60 and -20 hit, +20 and +60 miss.
    assert!(
        probe(&px_front, -60.0) > 0.7,
        "front z=-60 should be extruded"
    );
    assert!(
        probe(&px_front, -20.0) > 0.7,
        "front z=-20 should be extruded"
    );
    assert!(probe(&px_front, 20.0) < 0.05, "front z=+20 should be empty");
    assert!(probe(&px_front, 60.0) < 0.05, "front z=+60 should be empty");

    // Round-trip serialization: `back` and `front` survive save/reload, `both` omits default.
    let saved_default = p_default.to_json().expect("to_json default");
    let default_val: serde_json::Value =
        serde_json::from_str(&saved_default).expect("json default");
    assert!(
        default_val["timeline"]["items"][0]["extrusion"]
            .get("direction")
            .is_none(),
        "default direction `both` should be omitted on save"
    );
    let saved_back = p_back.to_json().expect("to_json back");
    assert!(
        saved_back.contains(r#""direction":"back""#)
            || saved_back.contains(r#""direction": "back""#)
    );
    let reloaded_back = Project::parse(&saved_back).expect("reload back");
    assert!(reloaded_back.warnings.is_empty());
    assert_eq!(render_pixels(&gpu, &reloaded_back), px_back);

    let saved_front = p_front.to_json().expect("to_json front");
    assert!(
        saved_front.contains(r#""direction":"front""#)
            || saved_front.contains(r#""direction": "front""#)
    );
    let reloaded_front = Project::parse(&saved_front).expect("reload front");
    assert!(reloaded_front.warnings.is_empty());
    assert_eq!(render_pixels(&gpu, &reloaded_front), px_front);
}

#[test]
fn extrusion_direction_1080p_20_layers_cost_and_zero_leaks() {
    let gpu = Gpu::new(true).expect("GPU");
    let build = |dir: Option<&str>| -> Project {
        let dir_entry = dir
            .map(|d| format!(r#""direction": "{d}","#))
            .unwrap_or_default();
        let mut items = Vec::with_capacity(20);
        for i in 0..20 {
            let x = ((i % 5) as f64 - 2.0) * 260.0;
            let y = ((i / 5) as f64 - 1.5) * 200.0;
            items.push(format!(
                r##"{{
                    "id": "s{i}",
                    "type": "shape",
                    "trackId": "t1",
                    "from": 0,
                    "durationInFrames": 30,
                    "shapeType": "rectangle",
                    "fillColor": "#4488cc",
                    "transform": {{ "x": 0, "y": 0, "width": 160, "height": 100 }},
                    "transform3d": {{ "is3d": true, "position": [{x}, {y}, {}] }},
                    "extrusion": {{ "depth": 30, {dir_entry} "bevelStyle": "angular", "bevelDepth": 3 }}
                }}"##,
                (i as f64) * 25.0
            ));
        }
        let json = format!(
            r##"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "id": "ext-dir-bench",
                "name": "Extrusion Bench",
                "metadata": {{ "width": 1920, "height": 1080, "fps": 30 }},
                "timeline": {{
                    "tracks": [{{ "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}],
                    "lights": [{{ "id": "l1", "name": "Key", "from": 0, "durationInFrames": 30, "kind": "directional", "direction": [0.3, 0.4, 0.85], "intensity": 1.2 }}],
                    "items": [{}],
                    "transitions": [],
                    "keyframes": [],
                    "compositions": []
                }}
            }}"##,
            items.join(",")
        );
        Project::parse(&json).expect("bench project")
    };

    let p_both = build(None);
    let p_back = build(Some("back"));
    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let renderer = Scene3dRenderer::new(
        &gpu.device,
        format,
        WorkingFormat::Float16,
        compositor.pool().clone(),
    );
    let mut cache = Scene3dAssetCache::default();
    let media: HashMap<String, (Picture, (u32, u32))> = HashMap::new();
    let target = make_target(&gpu, (1920, 1080), format);

    let mut measure = |proj: &Project| -> f64 {
        let pictures = |id: &str| media.get(id).map(|(p, sz)| (p, *sz));
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: proj,
            pictures: &pictures,
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: None,
            pin: None,
            video: None,
            media_paths: None,
            node_cache: None,
            color: None,
            svg_cache: None,
        };
        let mut run_once = || {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let (placed, _) = execute_scene_3d_with_cache(
                &drawer,
                &renderer,
                &mut cache,
                &mut enc,
                0,
                (1920, 1080),
                false,
                Scene3dViewOptions::default(),
            )
            .expect("exec");
            let resolved = drawer.resolve(&placed).expect("resolve");
            drawer
                .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
                .expect("composite");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
        };
        run_once(); // warm mesh cache
        let t0 = Instant::now();
        for _ in 0..5 {
            run_once();
        }
        t0.elapsed().as_secs_f64() * 1000.0 / 5.0
    };

    let ms_both = measure(&p_both);
    let ms_back = measure(&p_back);
    println!(
        "[bench] 1080p 20-layer 3D extrusion direction: both={ms_both:.2} ms/frame, back={ms_back:.2} ms/frame"
    );

    cache.clear();
    assert_eq!(compositor.pool().live_bytes(), 0, "pool leak");
}
