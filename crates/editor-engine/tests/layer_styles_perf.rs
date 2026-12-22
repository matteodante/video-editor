#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! What Drop Shadow, Outer Glow and a cross-layer Displacement Map add to a 4K frame's GPU time. Run each test alone,
//! with nothing else loading the machine (the device is made without validation), the gate first:
//! `cargo test --release -p editor-engine --test layer_styles_perf -- --ignored --nocapture --exact
//! drop_shadow_outer_glow_and_displacement_map_cost_at_4k`, then the same with
//! `drop_shadow_and_outer_glow_by_placement_and_with_the_node_cache_at_4k`. Each prints one `RESULT` JSON line.
//!
//! The budgeted case is the hardest realistic one: the styles and the displacement on a full-frame 4K layer that
//! holds footage-like content (per-pixel noise, which no framebuffer compression can shrink), displaced by a second
//! such layer, with the defaults a new style and a new Displacement Map get. A 4K title card on a flat background is
//! measured beside it, under its own key, as is the same footage with two different small style sizes (two full
//! resolution blurs instead of one).

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::kits::{Effects, Texts, Transitions};
use editor_engine::render_graph::TwoTierNodeCache;
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::working::WorkingFormat;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const CANVAS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const SIZE: (u32, u32) = (3840, 2160);
/// Frames encoded into one command buffer before the clock starts: their time from submit to completion, over BATCH,
/// is the GPU's time per frame with no CPU encoding in it.
const BATCH: u32 = 10;
const ROUNDS: usize = 15;
const BUDGET_MS: f64 = 3.5;

/// A new Drop Shadow and a new Outer Glow, as `LayerStyle::with_defaults` makes them.
fn default_styles() -> Value {
    json!([
        { "id": "ds", "kind": "dropShadow", "color": "#000000", "opacity": 0.75, "angle": 120,
          "distance": 5, "spread": 0, "size": 5 },
        { "id": "og", "kind": "outerGlow", "color": "#ffffbe", "opacity": 0.75, "spread": 0, "size": 5 }
    ])
}

/// A new Displacement Map (the effect's defaults) reading the layer `map`.
fn default_displacement() -> Value {
    json!([{ "id": "dm", "enabled": true, "effect": { "type": "gpu-effect",
        "gpuEffectType": "gpu-displacement-map",
        "params": { "layer": "map", "horizontalSource": "luminance", "verticalSource": "luminance",
            "maxHorizontal": 20, "maxVertical": 20 } } }])
}

/// `subject` on a visible track over the background, `map` on a hidden track above it.
fn project(
    mut subject: Value,
    map: &Value,
    styles: Option<Value>,
    effects: Option<Value>,
) -> Project {
    if let Some(styles) = styles {
        subject["layerStyles"] = styles;
    }
    if let Some(effects) = effects {
        subject["effects"] = effects;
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
            "items": [subject, map],
            "transitions": [], "keyframes": [], "compositions": []
        }
    });
    Project::parse(&doc.to_string()).expect("parse the perf project")
}

fn image(id: &str, track: &str, media: &str, (width, height): (u32, u32)) -> Value {
    json!({ "id": id, "type": "image", "mediaId": media, "trackId": track, "from": 0, "durationInFrames": 60,
        "transform": { "x": 0, "y": 0, "width": width, "height": height, "rotation": 0, "opacity": 1 } })
}

/// Opaque per-pixel noise: as incompressible as footage gets.
fn noise((width, height): (u32, u32), seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..width * height {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let [r, g, b, ..] = state.to_le_bytes();
        out.extend_from_slice(&[r, g, b, 255]);
    }
    out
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
    let compositor = Compositor::new(&gpu.device, CANVAS, WorkingFormat::Float16);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool(&gpu.device, CANVAS, WorkingFormat::Float16, pool.clone())
        .expect("effects");
    let texts = Texts::new(&gpu.device, CANVAS);
    let transitions = Transitions::with_pool(&gpu.device, CANVAS, WorkingFormat::Float16, pool)
        .expect("transitions");
    let (effect_kit, text_kit, transition_kit) =
        (effects.kit(), texts.kit(&gpu.queue), transitions.kit());
    let footage = Picture::upload(&gpu.device, &gpu.queue, &noise(SIZE, 1), SIZE);
    let footage_map = Picture::upload(&gpu.device, &gpu.queue, &noise(SIZE, 2), SIZE);
    let disc_map = Picture::upload(&gpu.device, &gpu.queue, &disc(1024), (1024, 1024));
    let pictures = |id: &str| match id {
        "footage" => Some((&footage, SIZE)),
        "footage-map" => Some((&footage_map, SIZE)),
        "disc" => Some((&disc_map, (1024, 1024))),
        _ => None,
    };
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

    let clip = image("clip", "t1", "footage", SIZE);
    let clip_map = image("map", "map", "footage-map", SIZE);
    let title = json!({
        "id": "title", "type": "text", "trackId": "t1", "from": 0, "durationInFrames": 60,
        "text": "TITLE CARD", "color": "#f2f2f2", "fontFamily": "Inter", "fontSize": 280,
        "transform": { "x": 0, "y": 0, "width": 2600, "height": 520, "rotation": 0, "opacity": 1 }
    });
    let title_map = image("map", "map", "disc", (2000, 2000));
    let title_styles = json!([
        { "id": "ds", "kind": "dropShadow", "color": "#000000", "opacity": 0.75, "angle": 135,
          "distance": 11, "spread": 10, "size": 12 },
        { "id": "og", "kind": "outerGlow", "color": "#ffe680", "opacity": 0.8, "spread": 0, "size": 18 }
    ]);
    let mut two_sizes = default_styles();
    two_sizes[1]["size"] = json!(4);
    let variants = [
        (
            "footage: plain",
            project(clip.clone(), &clip_map, None, None),
        ),
        (
            "footage: Drop Shadow + Outer Glow",
            project(clip.clone(), &clip_map, Some(default_styles()), None),
        ),
        (
            "footage: Displacement Map",
            project(clip.clone(), &clip_map, None, Some(default_displacement())),
        ),
        (
            "footage: Drop Shadow + Outer Glow + Displacement Map",
            project(
                clip.clone(),
                &clip_map,
                Some(default_styles()),
                Some(default_displacement()),
            ),
        ),
        (
            "footage, glow size 4: Drop Shadow + Outer Glow + Displacement Map",
            project(
                clip,
                &clip_map,
                Some(two_sizes),
                Some(default_displacement()),
            ),
        ),
        (
            "title card: plain",
            project(title.clone(), &title_map, None, None),
        ),
        (
            "title card: Drop Shadow + Outer Glow",
            project(title.clone(), &title_map, Some(title_styles.clone()), None),
        ),
        (
            "title card: Displacement Map",
            project(
                title.clone(),
                &title_map,
                None,
                Some(default_displacement()),
            ),
        ),
        (
            "title card: Drop Shadow + Outer Glow + Displacement Map",
            project(
                title,
                &title_map,
                Some(title_styles),
                Some(default_displacement()),
            ),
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
            svg_cache: None,
            color: None,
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

    // The first frame of each variant, cold: its textures not yet in the pool.
    let cold_ms: Vec<f64> = drawers.iter().map(&single).collect();
    for drawer in &drawers {
        batched(drawer);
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
    let mut rows = Vec::new();
    for ((((name, _), (g, w)), samples), cold) in
        variants.iter().zip(&medians).zip(&gpu_ms).zip(&cold_ms)
    {
        let (min, max) = (samples[0], samples[samples.len() - 1]);
        println!(
            "{name}: GPU {g:.3} ms per frame (min {min:.3}, max {max:.3}), wall {w:.3} ms, cold first frame {cold:.3} ms"
        );
        rows.push(json!({ "variant": name, "gpu_ms_median": round(*g), "gpu_ms_min": round(min),
            "gpu_ms_max": round(max), "wall_ms_median": round(*w), "cold_first_frame_wall_ms": round(*cold) }));
    }
    let extra = |i: usize, base: usize| round(medians[i].0 - medians[base].0);
    let gate = extra(3, 0);
    println!(
        "RESULT {}",
        json!({
            "adapter": gpu.adapter_name, "size": [SIZE.0, SIZE.1], "format": "Rgba16Float",
            "batch": BATCH, "rounds": ROUNDS, "budget_ms": BUDGET_MS, "variants": rows,
            "gate_extra_gpu_ms": gate,
            "extra_gpu_ms": {
                "footage": { "styles": extra(1, 0), "displacement": extra(2, 0), "all": gate },
                "footage_glow_size_4_stress": { "all": extra(4, 0) },
                "flat_title_card": { "styles": extra(6, 5), "displacement": extra(7, 5), "all": extra(8, 5) }
            }
        })
    );
    assert!(
        gate <= BUDGET_MS,
        "Drop Shadow + Outer Glow + Displacement Map add {gate:.3} ms per 4K footage frame, over {BUDGET_MS} ms"
    );
}

fn round(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}

/// The footage layer of the budgeted case, placed by `transform`, with `styles`, under `mask` (a mask layer on a track
/// above it) when there is one, lasting `frames`.
fn placed_project(
    transform: Value,
    styles: Option<Value>,
    mask: Option<Value>,
    frames: i64,
) -> Project {
    let mut subject = image("clip", "t1", "footage", SIZE);
    subject["transform"] = transform;
    subject["durationInFrames"] = json!(frames);
    if let Some(styles) = styles {
        subject["layerStyles"] = styles;
    }
    let mut tracks = vec![
        json!({ "id": "t1", "name": "t1", "kind": "video", "order": 1, "visible": true,
        "muted": false, "solo": false, "volume": 0, "items": [] }),
    ];
    let mut items = vec![subject];
    if let Some(mask) = mask {
        tracks.push(
            json!({ "id": "m", "name": "m", "kind": "video", "order": 0, "visible": true,
            "muted": false, "solo": false, "volume": 0, "items": [] }),
        );
        items.push(mask);
    }
    let doc = json!({
        "schemaVersion": SCHEMA_VERSION, "id": "perf-placed", "name": "Layer styles by placement perf",
        "metadata": { "width": SIZE.0, "height": SIZE.1, "fps": 30, "backgroundColor": "#141820" },
        "timeline": { "tracks": tracks, "items": items, "transitions": [], "keyframes": [], "compositions": [] }
    });
    Project::parse(&doc.to_string()).expect("parse the placed perf project")
}

/// What Drop Shadow + Outer Glow (the defaults) add to the budgeted footage layer when it is not drawn untouched over
/// the whole canvas, and with the node cache on, each case under its own key; not the gate. Run alone, like the gate
/// (see the top of this file).
#[test]
#[ignore]
fn drop_shadow_and_outer_glow_by_placement_and_with_the_node_cache_at_4k() {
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
    let compositor = Compositor::new(&gpu.device, CANVAS, WorkingFormat::Float16);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool(&gpu.device, CANVAS, WorkingFormat::Float16, pool.clone())
        .expect("effects");
    let texts = Texts::new(&gpu.device, CANVAS);
    let transitions = Transitions::with_pool(&gpu.device, CANVAS, WorkingFormat::Float16, pool)
        .expect("transitions");
    let (effect_kit, text_kit, transition_kit) =
        (effects.kit(), texts.kit(&gpu.queue), transitions.kit());
    let footage = Picture::upload(&gpu.device, &gpu.queue, &noise(SIZE, 1), SIZE);
    let pictures = |id: &str| (id == "footage").then_some((&footage, SIZE));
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
    // The node cache as playback opens it on a 16 GB machine: half of a 256 MiB texture pool, in VRAM only.
    let node_cache = TwoTierNodeCache::with_vram_budget(128 * 1024 * 1024);

    let at = |x: f64, y: f64, width: f64, height: f64| json!({ "x": x, "y": y, "width": width, "height": height, "rotation": 0, "opacity": 1 });
    let untouched = at(0.0, 0.0, 3840.0, 2160.0);
    let scaled = at(0.0, 0.0, 2880.0, 1620.0);
    let moved = at(240.0, 135.0, 3840.0, 2160.0);
    let ellipse = json!({ "id": "mask", "type": "shape", "trackId": "m", "from": 0, "durationInFrames": 60,
        "shapeType": "ellipse", "isMask": true,
        "transform": { "x": 0, "y": 0, "width": 3000, "height": 1800, "rotation": 0, "opacity": 1 } });
    // (name, placement, mask, through the node cache): each case plain, then with the styles.
    let cases: [(&str, Value, Option<Value>, bool); 5] = [
        ("untouched", untouched.clone(), None, false),
        ("scaled to 75 %", scaled, None, false),
        ("moved by (240, 135)", moved, None, false),
        (
            "under an ellipse mask",
            untouched.clone(),
            Some(ellipse),
            false,
        ),
        (
            "untouched, node cache on, every frame a new node",
            untouched,
            None,
            true,
        ),
    ];
    let mut variants = Vec::new();
    for (name, transform, mask, cached) in &cases {
        let frames = if *cached { 1_000_000 } else { 60 };
        for styles in [None, Some(default_styles())] {
            let label = format!(
                "footage {name}: {}",
                if styles.is_some() {
                    "Drop Shadow + Outer Glow"
                } else {
                    "plain"
                }
            );
            let project = placed_project(transform.clone(), styles, mask.clone(), frames);
            variants.push((label, project, *cached));
        }
    }
    let drawers: Vec<(FrameDrawer, bool)> = variants
        .iter()
        .map(|(_, project, cached)| {
            let drawer = FrameDrawer {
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
                node_cache: cached.then_some(&node_cache),
                svg_cache: None,
                color: None,
            };
            (drawer, *cached)
        })
        .collect();
    // Through the cache every frame is a new one, so each draws its styled layer and stores it; otherwise frame 10,
    // as the gate draws it.
    let next_frame = std::cell::Cell::new(0i64);
    let encode = |(drawer, cached): &(FrameDrawer, bool), encoder: &mut wgpu::CommandEncoder| {
        let frame = if *cached {
            next_frame.set(next_frame.get() + 1);
            next_frame.get()
        } else {
            10
        };
        let placed = drawer
            .layers_at(encoder, frame, SIZE)
            .expect("draw the frame");
        let resolved = drawer.resolve(&placed).expect("resolve the frame");
        compositor.encode_layers(
            &gpu.device,
            encoder,
            &canvas,
            drawer.project.background,
            &resolved,
        );
    };
    let batched = |drawer: &(FrameDrawer, bool)| {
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
    for drawer in &drawers {
        batched(drawer);
        batched(drawer);
    }
    let mut gpu_ms = vec![Vec::new(); drawers.len()];
    for _ in 0..ROUNDS {
        for (i, drawer) in drawers.iter().enumerate() {
            gpu_ms[i].push(batched(drawer));
        }
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0, "wgpu reported errors");
    let medians: Vec<f64> = gpu_ms.iter_mut().map(|g| median(g)).collect();
    let mut rows = Vec::new();
    for (((name, _, _), g), samples) in variants.iter().zip(&medians).zip(&gpu_ms) {
        let (min, max) = (samples[0], samples[samples.len() - 1]);
        println!("{name}: GPU {g:.3} ms per frame (min {min:.3}, max {max:.3})");
        rows.push(
            json!({ "variant": name, "gpu_ms_median": round(*g), "gpu_ms_min": round(min),
            "gpu_ms_max": round(max) }),
        );
    }
    let extra = |case: usize| round(medians[2 * case + 1] - medians[2 * case]);
    println!(
        "RESULT {}",
        json!({
            "adapter": gpu.adapter_name, "size": [SIZE.0, SIZE.1], "format": "Rgba16Float",
            "batch": BATCH, "rounds": ROUNDS, "variants": rows,
            "styles_extra_gpu_ms": {
                "untouched": extra(0), "scaled_75_percent": extra(1), "moved_240_135": extra(2),
                "ellipse_mask": extra(3), "node_cache_on_every_frame_new": extra(4)
            }
        })
    );
}
