#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! What Drop Shadow, Outer Glow and a cross-layer Displacement Map add to a 4K frame's GPU time. Run alone, with
//! `--ignored --nocapture`, so the device is made without validation:
//! `cargo test --release -p editor-engine --test layer_styles_perf -- --ignored --nocapture`.

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::kits::{Effects, Texts, Transitions};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const CANVAS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const SIZE: (u32, u32) = (3840, 2160);
/// Frames encoded into one command buffer before the clock starts: their time from submit to completion, over BATCH,
/// is the GPU's time per frame with no CPU encoding in it.
const BATCH: u32 = 10;
const ROUNDS: usize = 15;
const BUDGET_MS: f64 = 3.5;

/// A 4K title card on a dark background; the displacement map is a soft disc on a hidden track.
fn project(styles: bool, displace: bool) -> Project {
    let mut title = json!({
        "id": "title", "type": "text", "trackId": "t1", "from": 0, "durationInFrames": 60,
        "text": "TITLE CARD", "color": "#f2f2f2", "fontFamily": "Inter", "fontSize": 280,
        "transform": { "x": 0, "y": 0, "width": 2600, "height": 520, "rotation": 0, "opacity": 1 }
    });
    if styles {
        title["layerStyles"] = json!([
            { "id": "ds", "kind": "dropShadow", "color": "#000000", "opacity": 0.75, "angle": 135,
              "distance": 11, "spread": 10, "size": 12 },
            { "id": "og", "kind": "outerGlow", "color": "#ffe680", "opacity": 0.8, "spread": 0, "size": 18 }
        ]);
    }
    if displace {
        title["effects"] = json!([{ "id": "dm", "enabled": true, "effect": { "type": "gpu-effect",
            "gpuEffectType": "gpu-displacement-map",
            "params": { "layer": "map", "horizontalSource": "luminance", "verticalSource": "luminance",
                "maxHorizontal": 40, "maxVertical": 40 } } }]);
    }
    let track = |id: &str, order: u32, visible: bool| {
        json!({ "id": id, "name": id, "kind": "video", "order": order, "visible": visible,
            "muted": false, "solo": false, "volume": 0, "items": [] })
    };
    let doc = json!({
        "schemaVersion": SCHEMA_VERSION, "id": "perf", "name": "Layer styles perf",
        "metadata": { "width": SIZE.0, "height": SIZE.1, "fps": 30, "backgroundColor": "#141820" },
        "timeline": {
            "tracks": [track("map", 0, false), track("t1", 1, true)],
            "items": [
                title,
                { "id": "map", "type": "image", "mediaId": "disc", "trackId": "map", "from": 0,
                  "durationInFrames": 60,
                  "transform": { "x": 0, "y": 0, "width": 2000, "height": 2000, "rotation": 0, "opacity": 1 } }
            ],
            "transitions": [], "keyframes": [], "compositions": []
        }
    });
    Project::parse(&doc.to_string()).expect("parse the perf project")
}

fn disc(side: u32) -> Vec<u8> {
    (0..side * side)
        .flat_map(|i| {
            let c = f64::from(side) / 2.0;
            let (x, y) = (f64::from(i % side) + 0.5 - c, f64::from(i / side) + 0.5 - c);
            let v = (255.0 * (1.0 - x.hypot(y) / c).clamp(0.0, 1.0)).round() as u8;
            [v, v, v, 255]
        })
        .collect()
}

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

#[test]
#[ignore]
fn drop_shadow_outer_glow_and_displacement_map_cost_at_4k() {
    let gpu = Gpu::new(false).expect("the GPU");
    println!("adapter: {}", gpu.adapter_name);
    let errors = Arc::new(AtomicUsize::new(0));
    {
        let errors = errors.clone();
        gpu.device.on_uncaptured_error(Arc::new(move |e| {
            eprintln!("wgpu error: {e}");
            errors.fetch_add(1, Ordering::Relaxed);
        }));
    }
    let compositor = Compositor::new(&gpu.device, CANVAS);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool(&gpu.device, CANVAS, pool.clone()).expect("effects");
    let texts = Texts::new(&gpu.device, CANVAS);
    let transitions = Transitions::with_pool(&gpu.device, CANVAS, pool).expect("transitions");
    let (effect_kit, text_kit, transition_kit) =
        (effects.kit(), texts.kit(&gpu.queue), transitions.kit());
    let map = Picture::upload(&gpu.device, &gpu.queue, &disc(1024), (1024, 1024));
    let pictures = |id: &str| (id == "disc").then_some((&map, (1024, 1024)));
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("perf canvas"),
        size: wgpu::Extent3d {
            width: SIZE.0,
            height: SIZE.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: CANVAS,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let wait = || {
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the GPU finishes");
    };

    let variants = [
        ("plain title", project(false, false)),
        ("Drop Shadow + Outer Glow", project(true, false)),
        ("Displacement Map", project(false, true)),
        (
            "Drop Shadow + Outer Glow + Displacement Map",
            project(true, true),
        ),
    ];
    let drawers: Vec<FrameDrawer> = variants
        .iter()
        .map(|(_, project)| FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format: CANVAS,
            project,
            pictures: &pictures,
            place: &place,
            text: Some(&text_kit),
            lottie: None,
            transitions: Some(&transition_kit),
            effects: Some(&effect_kit),
            pin: None,
            video: None,
            media_paths: None,
            node_cache: None,
        })
        .collect();
    let encode = |drawer: &FrameDrawer, encoder: &mut wgpu::CommandEncoder| {
        let placed = drawer.layers_at(encoder, 10, SIZE).expect("draw the frame");
        let resolved = drawer.resolve(&placed).expect("resolve the frame");
        compositor.encode_layers(
            &gpu.device,
            encoder,
            &canvas,
            drawer.project.background,
            &resolved,
        );
    };
    // Per frame, GPU only: BATCH frames encoded, anything the drawing submitted on its own drained, then the batch
    // timed from submit to completion.
    let batched = |drawer: &FrameDrawer| {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for _ in 0..BATCH {
            encode(drawer, &mut encoder);
        }
        let commands = encoder.finish();
        wait();
        let started = std::time::Instant::now();
        gpu.queue.submit([commands]);
        wait();
        started.elapsed().as_secs_f64() * 1e3 / f64::from(BATCH)
    };
    // Per frame, as a player sees it: encode, submit, wait.
    let single = |drawer: &FrameDrawer| {
        let started = std::time::Instant::now();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encode(drawer, &mut encoder);
        gpu.queue.submit([encoder.finish()]);
        wait();
        started.elapsed().as_secs_f64() * 1e3
    };

    for drawer in &drawers {
        batched(drawer);
        single(drawer);
    }
    let mut gpu_ms = vec![Vec::new(); drawers.len()];
    let mut wall_ms = vec![Vec::new(); drawers.len()];
    // Rounds interleave the variants, so a clock or thermal drift reaches them all alike.
    for _ in 0..ROUNDS {
        for (i, drawer) in drawers.iter().enumerate() {
            gpu_ms[i].push(batched(drawer));
            wall_ms[i].push(single(drawer));
        }
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0, "wgpu reported errors");

    let medians: Vec<(f64, f64)> = gpu_ms
        .iter_mut()
        .zip(&mut wall_ms)
        .map(|(g, w)| (median(g), median(w)))
        .collect();
    for (((name, _), (g, w)), samples) in variants.iter().zip(&medians).zip(&gpu_ms) {
        println!(
            "{name}: GPU {g:.3} ms per frame (min {:.3}, max {:.3}), wall {w:.3} ms",
            samples[0],
            samples[samples.len() - 1]
        );
    }
    let extra = |i: usize| medians[i].0 - medians[0].0;
    println!(
        "{{\"adapter\":{:?},\"size\":[{},{}],\"batch\":{BATCH},\"rounds\":{ROUNDS},\
         \"gpu_ms\":{{\"plain\":{:.3},\"styles\":{:.3},\"displacement\":{:.3},\"all\":{:.3}}},\
         \"wall_ms\":{{\"plain\":{:.3},\"styles\":{:.3},\"displacement\":{:.3},\"all\":{:.3}}},\
         \"extra_gpu_ms\":{{\"styles\":{:.3},\"displacement\":{:.3},\"all\":{:.3}}},\"budget_ms\":{BUDGET_MS}}}",
        gpu.adapter_name,
        SIZE.0,
        SIZE.1,
        medians[0].0,
        medians[1].0,
        medians[2].0,
        medians[3].0,
        medians[0].1,
        medians[1].1,
        medians[2].1,
        medians[3].1,
        extra(1),
        extra(2),
        extra(3)
    );
    assert!(
        extra(3) <= BUDGET_MS,
        "Drop Shadow + Outer Glow + Displacement Map add {:.3} ms per 4K frame, over {BUDGET_MS} ms",
        extra(3)
    );
}
