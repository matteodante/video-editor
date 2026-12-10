#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! What four boolean masks with 12 px of expansion cost a 4K layer: their rasterization plus the layer's composite
//! pass, in GPU time per frame. Run alone, with `--ignored --nocapture`, so the device is made without validation:
//! `cargo test --release -p editor-engine --test masks_perf -- --ignored --nocapture`.
//!
//! The budgeted case: a full-frame 4K layer of footage-like content (per-pixel noise, which no framebuffer
//! compression can shrink) over another, cut by an ellipse (Add), a star (Subtract), a turned rectangle (Intersect)
//! and a heart (Difference), each grown by 12 px and each moving, so no frame's masks match another's. The masks are
//! tessellated and binned on the CPU each frame (timed apart), rasterized in one pass, and the layer composited with
//! the coverage they leave.

use editor_core::compose::{Scene, layer_placement};
use editor_core::project::{Layer, Project, SCHEMA_VERSION};
use editor_gpu::compositing::masks::{MaskRaster, Prepared};
use editor_gpu::compositing::{Compositor, LayerPlacement, Picture, blend_index};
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
const ROUNDS: u32 = 15;
const FRAMES: i64 = 300;
const BUDGET_MS: f64 = 2.5;
const EXPANSION: f64 = 12.0;

/// A mask layer of `shape` (`width` x `height`, with `extra` fields) on its own track, cutting by `mode`.
fn mask(id: &str, shape: &str, (width, height): (u32, u32), mode: &str, extra: Value) -> Value {
    let mut item = json!({ "id": id, "type": "shape", "trackId": id, "from": 0, "durationInFrames": FRAMES,
        "shapeType": shape, "fillColor": "#ffffff", "isMask": true, "maskType": "alpha", "maskFeather": 0,
        "maskMode": mode, "maskExpansion": EXPANSION,
        "transform": { "x": 0, "y": 0, "width": width, "height": height, "rotation": 0, "opacity": 1 } });
    if let Value::Object(fields) = extra {
        item.as_object_mut().unwrap().extend(fields);
    }
    item
}

/// `id` moving from `from` to `to` (x, y, rotation) over the clip.
fn moving(id: &str, from: [f64; 3], to: [f64; 3]) -> Value {
    let lane = |property: &str, k: usize| {
        json!({ "property": property, "keyframes": [
            { "id": format!("{id}-{property}-0"), "frame": 0, "value": from[k], "easing": "linear" },
            { "id": format!("{id}-{property}-1"), "frame": FRAMES, "value": to[k], "easing": "linear" }] })
    };
    json!({ "itemId": id, "lanes": [lane("x", 0), lane("y", 1), lane("rotation", 2)] })
}

fn project() -> Project {
    let track = |id: &str, order: u32| {
        json!({ "id": id, "name": id, "kind": "video", "order": order, "visible": true,
            "muted": false, "solo": false, "volume": 0, "items": [] })
    };
    let image = |id: &str, media: &str| {
        json!({ "id": id, "type": "image", "mediaId": media, "trackId": id, "from": 0, "durationInFrames": FRAMES,
            "transform": { "x": 0, "y": 0, "width": SIZE.0, "height": SIZE.1, "rotation": 0, "opacity": 1 } })
    };
    let doc = json!({
        "schemaVersion": SCHEMA_VERSION, "id": "perf", "name": "Masks perf",
        "metadata": { "width": SIZE.0, "height": SIZE.1, "fps": 30, "backgroundColor": "#141820" },
        "timeline": {
            "tracks": [track("m0", 0), track("m1", 1), track("m2", 2), track("m3", 3), track("clip", 4),
                track("under", 5)],
            "items": [
                mask("m0", "ellipse", (2600, 1600), "add", json!({})),
                mask("m1", "star", (1300, 1300), "subtract", json!({ "points": 5, "innerRadius": 0.45 })),
                mask("m2", "rectangle", (2900, 1200), "intersect", json!({})),
                mask("m3", "heart", (900, 900), "difference", json!({})),
                image("clip", "footage"),
                image("under", "footage-under")
            ],
            "transitions": [],
            "keyframes": [
                moving("m0", [-300.0, -120.0, 0.0], [300.0, 120.0, 40.0]),
                moving("m1", [400.0, 200.0, 0.0], [-400.0, -200.0, 144.0]),
                moving("m2", [0.0, 80.0, 15.0], [120.0, -80.0, 35.0]),
                moving("m3", [-700.0, 300.0, -20.0], [700.0, -300.0, 20.0])
            ],
            "compositions": []
        }
    });
    Project::parse(&doc.to_string()).expect("parse the perf project")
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

fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn round(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}

/// One frame's layers as the GPU gets them: the layer under, unmasked, and the masked layer with its masks.
struct Frame {
    under: LayerPlacement,
    clip: LayerPlacement,
}

fn frame(scene: &Scene, (under, clip): (&Layer, &Layer), at: i64) -> Frame {
    let mut under = layer_placement(scene, under, SIZE, at)
        .expect("place the layer under")
        .expect("the layer under draws");
    under.masks = Default::default();
    let clip = layer_placement(scene, clip, SIZE, at)
        .expect("place the masked layer")
        .expect("the masked layer draws");
    assert_eq!(clip.masks.count, 4, "the four masks cut the layer");
    assert!(
        (0..4).all(|k| !clip.masks.inline(k)),
        "every mask is rasterized"
    );
    assert!(
        clip.masks
            .active()
            .iter()
            .all(|m| m.expansion == EXPANSION as f32)
    );
    Frame { under, clip }
}

#[derive(Clone, Copy)]
enum Variant {
    /// The layer under alone: what the frame costs without the masked layer.
    Under,
    /// The gate: the masks rasterized, then both layers composited.
    Gate,
    /// The masks rasterized, nothing composited.
    RasterOnly,
    /// Both layers composited, the masks drawn beforehand (outside the clock).
    MaskDrawn,
    /// Both layers composited, the masked layer without its masks.
    Unmasked,
    /// The gate with the masked layer in the multiply blend mode, which reads what is under it.
    GateMultiply,
    /// The layer under alone, on a compositor whose accumulator does not blend.
    UnderNoBlending,
    /// The gate on a compositor whose accumulator does not blend.
    GateNoBlending,
}

const VARIANTS: [(&str, Variant); 8] = [
    ("under only", Variant::Under),
    (
        "masks rasterized + under + masked layer (gate)",
        Variant::Gate,
    ),
    ("masks rasterized only", Variant::RasterOnly),
    (
        "under + masked layer, masks drawn beforehand",
        Variant::MaskDrawn,
    ),
    ("under + the same layer unmasked", Variant::Unmasked),
    (
        "masks rasterized + under + masked layer in multiply",
        Variant::GateMultiply,
    ),
    (
        "under only, accumulator not blended",
        Variant::UnderNoBlending,
    ),
    (
        "masks rasterized + under + masked layer, accumulator not blended",
        Variant::GateNoBlending,
    ),
];

#[test]
#[ignore]
fn four_boolean_masks_with_12px_expansion_cost_at_4k() {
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
    let device = &gpu.device;
    let compositor = Compositor::new(device, CANVAS, WorkingFormat::Float16);
    let pool = compositor.pool().clone();
    let unblended = Compositor::with_pool(device, CANVAS, WorkingFormat::Float16, pool.clone())
        .without_blending();
    let multiply = blend_index("multiply").expect("the multiply blend mode");
    let raster = MaskRaster::new(device);
    let footage = Picture::upload(device, &gpu.queue, &noise(SIZE, 1), SIZE);
    let footage_under = Picture::upload(device, &gpu.queue, &noise(SIZE, 2), SIZE);
    let project = project();
    let scene = Scene::root(&project);
    let layer = |id: &str| project.layers().iter().find(|l| l.id == id).unwrap();
    let layers = (layer("under"), layer("clip"));
    let canvas = device.create_texture(&wgpu::TextureDescriptor {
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
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the GPU finishes");
    };
    let background = project.background;
    let compose_on =
        |compositor: &Compositor,
         encoder: &mut wgpu::CommandEncoder,
         layers: &[(LayerPlacement, &Picture, Option<&Picture>)]| {
            compositor.encode_layers(device, encoder, &canvas, background, layers);
        };
    let compose = |encoder: &mut wgpu::CommandEncoder,
                   layers: &[(LayerPlacement, &Picture, Option<&Picture>)]| {
        compose_on(&compositor, encoder, layers);
    };
    let rasterize = |encoder: &mut wgpu::CommandEncoder, f: &Frame| {
        raster.encode_prepared(
            device,
            encoder,
            &pool,
            &Prepared::new(&f.clip.masks, SIZE),
            SIZE,
        )
    };
    let encode =
        |variant: Variant, encoder: &mut wgpu::CommandEncoder, at: i64, drawn: Option<&Picture>| {
            let f = frame(&scene, layers, at);
            let under = (f.under.clone(), &footage_under, None);
            match variant {
                Variant::Under => compose(encoder, &[under]),
                Variant::Gate => {
                    let coverage = rasterize(encoder, &f);
                    compose(
                        encoder,
                        &[under, (f.clip.clone(), &footage, Some(&coverage))],
                    );
                }
                Variant::RasterOnly => drop(rasterize(encoder, &f)),
                Variant::MaskDrawn => {
                    compose(encoder, &[under, (f.clip.clone(), &footage, drawn)]);
                }
                Variant::Unmasked => {
                    let mut clip = f.clip.clone();
                    clip.masks = Default::default();
                    compose(encoder, &[under, (clip, &footage, None)]);
                }
                Variant::GateMultiply => {
                    let coverage = rasterize(encoder, &f);
                    let mut clip = f.clip.clone();
                    clip.blend_mode = multiply;
                    compose(encoder, &[under, (clip, &footage, Some(&coverage))]);
                }
                Variant::UnderNoBlending => compose_on(&unblended, encoder, &[under]),
                Variant::GateNoBlending => {
                    let coverage = rasterize(encoder, &f);
                    compose_on(
                        &unblended,
                        encoder,
                        &[under, (f.clip.clone(), &footage, Some(&coverage))],
                    );
                }
            }
        };
    let at = |round: u32, i: u32| i64::from(round * BATCH + i) % FRAMES;
    // Per frame, GPU only: BATCH distinct frames encoded, anything submitted while encoding drained, then the batch
    // timed from submit to completion.
    let batched = |variant: Variant, round: u32| {
        let drawn: Vec<Picture> = if matches!(variant, Variant::MaskDrawn) {
            let mut encoder = device.create_command_encoder(&Default::default());
            let drawn = (0..BATCH)
                .map(|i| rasterize(&mut encoder, &frame(&scene, layers, at(round, i))))
                .collect();
            gpu.queue.submit([encoder.finish()]);
            drawn
        } else {
            Vec::new()
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        for i in 0..BATCH {
            encode(variant, &mut encoder, at(round, i), drawn.get(i as usize));
        }
        let commands = encoder.finish();
        wait();
        let started = std::time::Instant::now();
        gpu.queue.submit([commands]);
        wait();
        started.elapsed().as_secs_f64() * 1e3 / f64::from(BATCH)
    };
    // Per frame, as a player sees it: tessellate, bin, encode, submit, wait.
    let single = |at: i64| {
        let started = std::time::Instant::now();
        let mut encoder = device.create_command_encoder(&Default::default());
        encode(Variant::Gate, &mut encoder, at, None);
        gpu.queue.submit([encoder.finish()]);
        wait();
        started.elapsed().as_secs_f64() * 1e3
    };

    // The first frame, cold: no texture of its size in the pool yet.
    let cold_ms = single(FRAMES - 1);
    for (_, variant) in VARIANTS {
        batched(variant, ROUNDS);
    }
    let mut gpu_ms = vec![Vec::new(); VARIANTS.len()];
    let mut wall_ms = Vec::new();
    let mut prepare_ms = Vec::new();
    // Rounds interleave the variants, so a clock or thermal drift reaches them all alike.
    for round in 0..ROUNDS {
        for (i, (_, variant)) in VARIANTS.iter().enumerate() {
            gpu_ms[i].push(batched(*variant, round));
        }
        wall_ms.push(single(at(round, 0)));
        let started = std::time::Instant::now();
        let f = frame(&scene, layers, at(round, 1));
        let prep = Prepared::new(&f.clip.masks, SIZE);
        prepare_ms.push(started.elapsed().as_secs_f64() * 1e3);
        drop(prep);
    }
    assert_eq!(errors.load(Ordering::Relaxed), 0, "wgpu reported errors");

    let medians: Vec<f64> = gpu_ms.iter_mut().map(|g| median(g)).collect();
    let mut rows = Vec::new();
    for (((name, _), g), samples) in VARIANTS.iter().zip(&medians).zip(&gpu_ms) {
        let (min, max) = (samples[0], samples[samples.len() - 1]);
        println!("{name}: GPU {g:.3} ms per frame (min {min:.3}, max {max:.3})");
        rows.push(
            json!({ "variant": name, "gpu_ms_median": round(*g), "gpu_ms_min": round(min),
            "gpu_ms_max": round(max) }),
        );
    }
    let gate = round(medians[1] - medians[0]);
    let wall = median(&mut wall_ms);
    let prepare = median(&mut prepare_ms);
    println!(
        "masks rasterized + masked composite pass: {gate:.3} ms per 4K frame (budget {BUDGET_MS} ms); CPU tessellate + \
         bin {prepare:.3} ms; single frame wall {wall:.3} ms; cold first frame {cold_ms:.3} ms"
    );
    println!(
        "RESULT {}",
        json!({
            "adapter": gpu.adapter_name, "size": [SIZE.0, SIZE.1], "format": "Rgba16Float",
            "batch": BATCH, "rounds": ROUNDS, "frames_per_variant": BATCH * ROUNDS, "budget_ms": BUDGET_MS,
            "variants": rows,
            "gate_raster_plus_composite_pass_gpu_ms": gate,
            "extra": {
                "raster_only_gpu_ms": round(medians[2]),
                "masked_layer_pass_gpu_ms_masks_drawn_beforehand": round(medians[3] - medians[0]),
                "unmasked_layer_pass_gpu_ms": round(medians[4] - medians[0]),
                "gate_with_the_masked_layer_in_multiply_gpu_ms": round(medians[5] - medians[0]),
                "gate_accumulator_not_blended_gpu_ms": round(medians[7] - medians[6]),
                "cpu_tessellate_and_bin_ms": round(prepare),
                "single_frame_wall_ms": round(wall),
                "cold_first_frame_wall_ms": round(cold_ms)
            }
        })
    );
    assert!(
        gate <= BUDGET_MS,
        "four boolean masks with 12 px expansion cost {gate:.3} ms per 4K frame (raster + composite pass), over \
         {BUDGET_MS} ms"
    );
}
