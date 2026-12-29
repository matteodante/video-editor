#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Wave PERF-4 Engine baseline & post-fix benchmarks (`P4.3` streaming `tracker.rs` memory
//! across a 120-frame video span and `scene/effects.rs` CPU OFX/WASM staging & conversion).
//!
//! Run serialized via `./scripts/heavy.sh --`:
//! `cargo test --manifest-path video-editor/Cargo.toml --release -p editor-engine --test perf4_engine_bench -- --ignored --nocapture`

use editor_core::project::{Project, SCHEMA_VERSION};
use editor_core::track::{PointTrackConfig, TrackDirection};
use editor_engine::kits::Effects;
use editor_engine::render_graph::{PersistentScenePasses, Scene3dViewOptions};
use editor_engine::scene::{FrameDrawer, place};
use editor_engine::tracker::track_point_video;
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::pool::TexturePool;
use editor_gpu::working::WorkingFormat;
use editor_plugins::BUILTIN_WASM_TINT_GAIN_ID;
use serde_json::json;
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

struct TrackingAllocator;

static LIVE_BYTES: AtomicU64 = AtomicU64::new(0);
static PEAK_BYTES: AtomicU64 = AtomicU64::new(0);
static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static TOTAL_ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);

#[global_allocator]
static GLOBAL: TrackingAllocator = TrackingAllocator;

// SAFETY: Integration test allocator delegating directly to System with atomic byte accounting.
unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let sz = layout.size() as u64;
            ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            TOTAL_ALLOC_BYTES.fetch_add(sz, Ordering::Relaxed);
            let cur = LIVE_BYTES.fetch_add(sz, Ordering::Relaxed) + sz;
            let mut peak = PEAK_BYTES.load(Ordering::Relaxed);
            while cur > peak {
                match PEAK_BYTES.compare_exchange_weak(
                    peak,
                    cur,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(actual) => peak = actual,
                }
            }
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            let old_sz = layout.size() as u64;
            let new_sz = new_size as u64;
            if new_sz >= old_sz {
                let delta = new_sz - old_sz;
                TOTAL_ALLOC_BYTES.fetch_add(delta, Ordering::Relaxed);
                let cur = LIVE_BYTES.fetch_add(delta, Ordering::Relaxed) + delta;
                let mut peak = PEAK_BYTES.load(Ordering::Relaxed);
                while cur > peak {
                    match PEAK_BYTES.compare_exchange_weak(
                        peak,
                        cur,
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                    ) {
                        Ok(_) => break,
                        Err(actual) => peak = actual,
                    }
                }
            } else {
                LIVE_BYTES.fetch_sub(old_sz - new_sz, Ordering::Relaxed);
            }
        }
        new_ptr
    }
}

fn reset_alloc_peaks() -> (u64, u64, u64) {
    let cur = LIVE_BYTES.load(Ordering::SeqCst);
    PEAK_BYTES.store(cur, Ordering::SeqCst);
    let allocs = ALLOC_COUNT.load(Ordering::SeqCst);
    let total = TOTAL_ALLOC_BYTES.load(Ordering::SeqCst);
    (cur, allocs, total)
}

fn stats(mut samples: Vec<f64>) -> (f64, f64, f64, f64) {
    samples.sort_by(f64::total_cmp);
    let n = samples.len();
    let min = samples[0];
    let median = samples[n / 2];
    let p95 = samples[((n as f64) * 0.95).ceil().min(n as f64) as usize - 1];
    let max = samples[n - 1];
    (min, median, p95, max)
}

#[test]
#[ignore]
fn bench_p4_3a_tracker_120_frame_span_memory() {
    let clip = std::env::var("PERF4_CLIP")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/scenes-320x180-30fps.mp4")
        });
    assert!(clip.is_file(), "clip not found: {}", clip.display());

    let cfg = PointTrackConfig::default();
    let (base_live, base_allocs, base_total) = reset_alloc_peaks();
    let t0 = Instant::now();
    let curve = track_point_video(
        &clip,
        0,
        119,
        0,
        [120.0, 80.0],
        TrackDirection::Forward,
        &cfg,
    )
    .expect("track_point_video 120 frames");
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let peak_live = PEAK_BYTES.load(Ordering::SeqCst);
    let peak_delta_mb = peak_live.saturating_sub(base_live) as f64 / (1024.0 * 1024.0);
    let total_alloc_mb = TOTAL_ALLOC_BYTES
        .load(Ordering::SeqCst)
        .saturating_sub(base_total) as f64
        / (1024.0 * 1024.0);
    let alloc_delta = ALLOC_COUNT
        .load(Ordering::SeqCst)
        .saturating_sub(base_allocs);

    println!(
        "P4.3a tracker_video frames={} elapsed={elapsed_ms:.1}ms peak_heap_delta={peak_delta_mb:.2}MB total_alloc={total_alloc_mb:.2}MB allocs={alloc_delta}",
        curve.samples.len()
    );
}

#[test]
#[ignore]
fn bench_p4_3b_wasm_plugin_staging_conversion() {
    let gpu = Gpu::new(false).expect("GPU");
    println!("adapter: {}", gpu.adapter_name);
    const RUNS: usize = 7;

    for (label, size) in [("1080p", (1920u32, 1080u32)), ("4K", (3840u32, 2160u32))] {
        let mut rgba = Vec::with_capacity((size.0 * size.1 * 4) as usize);
        let mut s = 0x1234_5678_9abc_def1u64;
        for _ in 0..(size.0 * size.1) {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            let [r, g, b, ..] = s.to_le_bytes();
            rgba.extend_from_slice(&[r, g, b, 255]);
        }

        // Source texture WITH COPY_SRC + TEXTURE_BINDING (like a cached/effected picture)
        let format = wgpu::TextureFormat::Rgba16Float;
        let working = WorkingFormat::Float16;
        let pool = TexturePool::default();
        let compositor = Compositor::with_pool(&gpu.device, format, working, pool.clone());
        let effects = Effects::new(&gpu.device, format, working).expect("effects");
        let passes = PersistentScenePasses::new(format, working, pool.clone());

        // Pre-populate a canvas-size Rgba16Float texture with COPY_SRC via compositor
        let src_pic_u8 = Picture::upload(&gpu.device, &gpu.queue, &rgba, size);
        let src_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("perf4 plugin input"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let placement = editor_gpu::compositing::LayerPlacement {
                to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                media: [0.0, 0.0, size.0 as f32, size.1 as f32],
                viewport: [0.0, 0.0, size.0 as f32, size.1 as f32],
                opacity: 1.0,
                blend_mode: 0,
                rounded: None,
                mip_level: 0,
                feather: [0.0; 4],
                masks: Default::default(),
            };
            compositor.encode_placed(
                &gpu.device,
                &mut enc,
                &src_tex,
                (&placement, &src_pic_u8, None),
            );
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
        }
        let src_pic = Picture::from_view(src_tex.create_view(&Default::default()));
        let pictures: HashMap<String, Picture> = [("m1".into(), src_pic)].into_iter().collect();

        let doc = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "perf4-wasm",
            "name": "Perf4 WASM",
            "metadata": { "width": size.0, "height": size.1, "fps": 30, "backgroundColor": "#000000" },
            "timeline": {
                "tracks": [{
                    "id": "t1", "name": "V1", "kind": "video", "order": 0,
                    "visible": true, "muted": false, "solo": false, "volume": 0, "items": []
                }],
                "items": [{
                    "id": "img1", "type": "image", "mediaId": "m1", "trackId": "t1",
                    "from": 0, "durationInFrames": 30,
                    "transform": { "x": 0, "y": 0, "width": size.0, "height": size.1, "rotation": 0, "opacity": 1 },
                    "effects": [{
                        "id": "w1",
                        "enabled": true,
                        "effect": {
                            "type": "gpu-effect",
                            "gpuEffectType": format!("wasm.{BUILTIN_WASM_TINT_GAIN_ID}"),
                            "params": { "gain": 1.25 }
                        }
                    }]
                }],
                "transitions": [], "keyframes": [], "compositions": []
            }
        });
        let project = Project::parse(&doc.to_string()).expect("project");
        let effect_kit = effects.kit();
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format,
            project: &project,
            pictures: &|id| pictures.get(id).map(|p| (p, size)),
            place: &place,
            text: None,
            lottie: None,
            transitions: None,
            effects: Some(&effect_kit),
            pin: None,
            video: None,
            media_paths: None,
            node_cache: None,
            svg_cache: None,
            color: None,
        };

        // Warmup (compiles WASM module)
        {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let _ = drawer
                .layers_with_passes(
                    &mut enc,
                    0,
                    size,
                    false,
                    Scene3dViewOptions::default(),
                    Some(&passes),
                )
                .expect("warmup wasm");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
        }

        let mut times = Vec::with_capacity(RUNS);
        for f in 0..RUNS {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let t0 = Instant::now();
            let _ = drawer
                .layers_with_passes(
                    &mut enc,
                    f as i64,
                    size,
                    false,
                    Scene3dViewOptions::default(),
                    Some(&passes),
                )
                .expect("wasm frame");
            gpu.queue.submit([enc.finish()]);
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("poll");
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let (min, med, p95, max) = stats(times);
        println!(
            "P4.3b {label:<5} wasm_f16_stage n={RUNS} min={min:7.2}ms med={med:7.2}ms p95={p95:7.2}ms max={max:7.2}ms"
        );
    }
}
