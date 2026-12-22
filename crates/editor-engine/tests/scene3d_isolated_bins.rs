//! Isolated 3D layers still need an independent sky and a budget for every live output.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::api::EngineApi;
use editor_engine::render_graph::{
    Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::pool::TexturePool;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::working::WorkingFormat;
use serde_json::json;

fn project_json(matte: bool, blur: bool) -> String {
    let mut scene = json!({
        "sky": { "kind": "solid", "color": [0.0, 0.0, 1.0], "intensity": 1.0 }
    });
    if blur {
        scene["motionBlur"] = json!({
            "shutterDegrees": 180.0, "shutterPhase": -90.0,
            "samples": 2, "previewSamples": 2, "accumulateDof": false
        });
    }
    let mut card = json!({
        "id": "card", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 5,
        "shapeType": "rectangle", "fillColor": "#ff0000",
        "transform": { "width": 40, "height": 40 },
        "transform3d": { "is3d": true, "position": [0,0,0], "scale": [100,100,100] }
    });
    let mut items = Vec::new();
    if matte {
        card["trackMatte"] = json!({ "layerId": "mask", "mode": "alpha" });
        items.push(json!({
            "id": "mask", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 5,
            "shapeType": "rectangle", "fillColor": "#ffffff",
            "transform": { "width": 20, "height": 20 }
        }));
    } else {
        card["layerStyles"] = json!([{
            "id": "outline", "kind": "stroke", "color": "#00ff00",
            "opacity": 1.0, "size": 6, "strokePosition": "outside"
        }]);
    }
    items.push(card);
    json!({
        "schemaVersion": SCHEMA_VERSION, "id": "isolated", "name": "isolated",
        "metadata": { "width": 160, "height": 90, "fps": 30 },
        "timeline": {
            "tracks": [
                {"id":"t0","name":"V1","kind":"video","order":0,"visible":true,"muted":false,"solo":false,"volume":0,"items":[]},
                {"id":"t1","name":"V2","kind":"video","order":1,"visible":true,"muted":false,"solo":false,"volume":0,"items":[]}
            ],
            "items": items, "scene3d": scene,
            "transitions": [], "keyframes": [], "compositions": []
        }
    }).to_string()
}

#[test]
fn sky_survives_isolated_styles_and_mattes_without_becoming_part_of_the_layer() {
    let gpu = Gpu::new(false).unwrap();
    for matte in [false, true] {
        for blur in [false, true] {
            let api = EngineApi::open(&project_json(matte, blur), Default::default()).unwrap();
            let (w, _, rgba) = api.render_frame_rgba(&gpu, 2, true).unwrap();
            let corner = (5 * w as usize + 5) * 4;
            let sky = &rgba[corner..corner + 4];
            assert!(
                sky[2] > 220 && sky[0] < 30,
                "matte={matte} blur={blur} sky={sky:?}"
            );
            if !matte {
                // Styling an opaque sky together with the card would erase its outside stroke.
                assert!(
                    rgba.as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| p[1] > 200 && p[0] < 40 && p[2] < 40),
                    "missing green outline, blur={blur}"
                );
            }
        }
    }
}

#[test]
fn budget_includes_every_bin_output_and_motion_composite_before_allocating() {
    let gpu = Gpu::new(false).unwrap();
    let format = wgpu::TextureFormat::Rgba16Float;
    let pool = TexturePool::with_budget_bytes(256 * 1024 * 1024);
    let compositor =
        Compositor::with_pool(&gpu.device, format, WorkingFormat::Float16, pool.clone());
    let accum = if gpu
        .device
        .features()
        .contains(wgpu::Features::FLOAT32_BLENDABLE)
    {
        16
    } else {
        32
    };
    for blur in [false, true] {
        let project = Project::parse(&project_json(false, blur)).unwrap();
        // One shared color + depth (12 B/px), two outputs (16), plus motion accumulation
        // and a sample composite target with two float32 ping-pong buffers (8 + 32).
        let bytes_per_pixel = 28u64 + if blur { accum + 40 } else { 0 };
        let renderer =
            Scene3dRenderer::new(&gpu.device, format, WorkingFormat::Float16, pool.clone())
                .with_memory_limit_bytes(160 * 90 * bytes_per_pixel - 1);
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
            media_paths: None,
            node_cache: None,
            svg_cache: None,
            color: None,
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let err = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut Scene3dAssetCache::default(),
            &mut encoder,
            2,
            (160, 90),
            true,
            Scene3dViewOptions::default(),
        )
        .err()
        .expect("budget refusal");
        assert!(
            err.contains("working-set limit") && err.contains("2 bin output"),
            "{err}"
        );
        assert_eq!(pool.made(), 0);
    }
}
