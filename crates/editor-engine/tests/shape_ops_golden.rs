#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::project::MaskShapeKind;
use editor_core::shape::{ShapeStyle, shape_paint_stack};
use editor_core::shape_ops::{
    MergePathsMode, MergePathsModifier, RepeaterComposite, RepeaterModifier, ShapeModifier,
};
use editor_core::transforms::ResolvedTransform;
use editor_gpu::device::Gpu;
use editor_gpu::text::TextPainter;
use editor_types::text::{StrokeCap, StrokeJoin};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

fn readback_rgba8(gpu: &Gpu, texture: &wgpu::Texture, width: u32, height: u32) -> Vec<u8> {
    let bytes_per_pixel = 4u32;
    let unpadded = width * bytes_per_pixel;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let buf_size = u64::from(padded) * u64::from(height);
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("shape_ops_golden readback"),
        size: buf_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = readback.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().unwrap().unwrap();
    let mapped = slice.get_mapped_range().expect("mapped readback");
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height as usize {
        let start = row * padded as usize;
        out.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    readback.unmap();
    out
}

fn base_badge_style(shape: MaskShapeKind) -> ShapeStyle {
    ShapeStyle {
        shape,
        corner_radius: 0.0,
        aspect_locked: true,
        path_closed: true,
        fill_enabled: true,
        fill_color: Some([255, 255, 255]),
        fill_gradient: None,
        stroke_enabled: false,
        stroke_color: None,
        stroke_width: 0.0,
        stroke_cap: StrokeCap::Round,
        stroke_join: StrokeJoin::Round,
        stroke_miter_limit: 4.0,
        trim_start: 0.0,
        trim_end: 100.0,
        trim_offset: 0.0,
        taper_start_width: 100.0,
        taper_end_width: 100.0,
        taper_start_length: 0.0,
        taper_end_length: 0.0,
        live_path_vertices: None,
    }
}

fn base_transform(w: f64, h: f64) -> ResolvedTransform {
    ResolvedTransform {
        x: 0.0,
        y: 0.0,
        width: w,
        height: h,
        rotation: 0.0,
        opacity: 1.0,
        corner_radius: 0.0,
        anchor_x: w / 2.0,
        anchor_y: h / 2.0,
        flip_horizontal: false,
        flip_vertical: false,
    }
}

fn pixel_at(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let off = ((y * width + x) * 4) as usize;
    [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
}

#[test]
fn gpu_golden_merge_paths_subtract_cutout_parity() {
    let gpu = Gpu::new(true).expect("GPU device");
    let errors = Arc::new(AtomicUsize::new(0));
    let err_count = Arc::clone(&errors);
    gpu.device.on_uncaptured_error(Arc::new(move |e| {
        eprintln!("wgpu error: {e}");
        err_count.fetch_add(1, Ordering::Relaxed);
    }));

    let (w, h) = (512u32, 512u32);
    let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);

    // 200x200 solid white square minus centered 100x100 square cutout -> exact 30,000 lit pixels.
    let style = base_badge_style(MaskShapeKind::Rectangle);
    let cutout = MaskShapeKind::Rectangle;
    let tr = base_transform(200.0, 200.0);
    let mods = vec![ShapeModifier::MergePaths(MergePathsModifier {
        enabled: true,
        mode: MergePathsMode::Subtract,
    })];
    let paint = shape_paint_stack(
        &style,
        &[(&cutout, 0.0, 0.0, 100.0, 100.0)],
        &mods,
        &tr,
        (f64::from(w), f64::from(h)),
        1.0,
        1.0,
        false,
        false,
        0.0,
    );
    assert_eq!(paint.draws.len(), 1);

    let picture = painter
        .paint(&gpu.device, &gpu.queue, &paint, (w, h))
        .expect("GPU paint boolean subtraction");
    let rgba = readback_rgba8(&gpu, picture.texture().expect("picture texture"), w, h);
    assert_eq!(errors.load(Ordering::Relaxed), 0);

    // Center (inside subtracted hole) must be completely transparent.
    let center = pixel_at(&rgba, w, 256, 256);
    assert_eq!(
        center[3], 0,
        "subtracted center must be transparent: {center:?}"
    );

    // Ring (inside outer square, outside inner cutout) must be opaque white.
    let ring = pixel_at(&rgba, w, 256, 180);
    assert!(
        ring[0] >= 250 && ring[3] >= 250,
        "ring must be solid white: {ring:?}"
    );

    // Outside the outer square must be transparent.
    let outside = pixel_at(&rgba, w, 40, 40);
    assert_eq!(outside[3], 0, "outside must be transparent: {outside:?}");

    // Total lit area must match 200*200 - 100*100 = 30,000 pixels within 2%.
    let lit_pixels = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] >= 128)
        .count();
    let expected = 30_000usize;
    let rel_err = (lit_pixels as f64 - expected as f64).abs() / expected as f64;
    assert!(
        rel_err < 0.02,
        "lit_pixels={lit_pixels}, expected={expected}, rel_err={rel_err:.4}"
    );
}

#[test]
fn gpu_golden_64_copy_repeater_and_boolean_subtraction() {
    let gpu = Gpu::new(true).expect("GPU device");
    let errors = Arc::new(AtomicUsize::new(0));
    let err_count = Arc::clone(&errors);
    gpu.device.on_uncaptured_error(Arc::new(move |e| {
        eprintln!("wgpu error: {e}");
        err_count.fetch_add(1, Ordering::Relaxed);
    }));

    let (w, h) = (512u32, 512u32);
    let style = base_badge_style(MaskShapeKind::Star {
        points: 5.0,
        inner_radius: 0.45,
    });
    let cutout = MaskShapeKind::Circle;
    let tr = base_transform(360.0, 360.0);
    let mods = vec![
        ShapeModifier::MergePaths(MergePathsModifier {
            enabled: true,
            mode: MergePathsMode::Subtract,
        }),
        ShapeModifier::Repeater(RepeaterModifier {
            enabled: true,
            copies: 64.0,
            offset: 0.0,
            anchor: [0.0, 0.0],
            position: [0.0, 0.0],
            scale: [99.4, 99.4],
            rotation: 5.625,
            start_opacity: 100.0,
            end_opacity: 20.0,
            composite: RepeaterComposite::Above,
        }),
    ];
    let paint = shape_paint_stack(
        &style,
        &[(&cutout, 0.0, 0.0, 120.0, 120.0)],
        &mods,
        &tr,
        (f64::from(w), f64::from(h)),
        1.0,
        1.0,
        false,
        false,
        0.0,
    );
    assert_eq!(paint.draws.len(), 64);

    let mut painter_a = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);
    let pic_a = painter_a
        .paint(&gpu.device, &gpu.queue, &paint, (w, h))
        .expect("GPU paint 64-copy repeater");
    let rgba_a = readback_rgba8(&gpu, pic_a.texture().expect("picture texture"), w, h);

    // Determinism check against a fresh TextPainter.
    let mut painter_b = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);
    let pic_b = painter_b
        .paint(&gpu.device, &gpu.queue, &paint, (w, h))
        .expect("GPU repaint 64-copy repeater");
    let rgba_b = readback_rgba8(&gpu, pic_b.texture().expect("picture texture"), w, h);

    assert_eq!(errors.load(Ordering::Relaxed), 0);
    assert_eq!(
        rgba_a, rgba_b,
        "64-copy repeater GPU render must be deterministic"
    );

    // Center cutout (radius ~60 px shrunk to ~41 px on smallest copy) must remain transparent!
    let center = pixel_at(&rgba_a, w, 256, 256);
    assert_eq!(
        center[3], 0,
        "concentric cutout in 64-copy badge must stay transparent: {center:?}"
    );

    // Annulus around radius 110 px must be brightly lit in all 4 quadrants.
    for &(qx, qy) in &[(366, 256), (146, 256), (256, 366), (256, 146)] {
        let px = pixel_at(&rgba_a, w, qx, qy);
        assert!(
            px[3] >= 200,
            "quadrant ({qx},{qy}) of 64-copy badge should be lit, got {px:?}"
        );
    }
}

#[test]
#[ignore = "needs --release and an uncontended GPU"]
fn perf_4k_64_copy_repeater_boolean_merge_gpu() {
    const WIDTH: u32 = 3840;
    const HEIGHT: u32 = 2160;
    const BUDGET_MS: f64 = 4.0;
    const WARMUP: usize = 4;
    const BATCH: usize = 4;
    const ROUNDS: usize = 10;

    let gpu = Gpu::new(false).expect("GPU device (no validation)");
    let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);

    let style = base_badge_style(MaskShapeKind::Star {
        points: 6.0,
        inner_radius: 0.48,
    });
    let cutout = MaskShapeKind::Circle;
    // Realistic 4K animated radial 64-copy geometric badge: 64 boolean-subtracted star petals
    // orbiting a 680 px radius ring on a 3840x2160 canvas.
    let tr = base_transform(240.0, 240.0);

    let total_frames = WARMUP + BATCH * ROUNDS;
    let mut cpu_times_ms = Vec::with_capacity(total_frames);
    let mut paints = Vec::with_capacity(total_frames);
    for frame in 0..total_frames {
        let t0 = Instant::now();
        let mods = vec![
            ShapeModifier::MergePaths(MergePathsModifier {
                enabled: true,
                mode: MergePathsMode::Subtract,
            }),
            ShapeModifier::Repeater(RepeaterModifier {
                enabled: true,
                copies: 64.0,
                offset: 0.0,
                anchor: [0.0, 680.0],
                position: [0.0, 0.0],
                scale: [99.8, 99.8],
                rotation: 5.625 + (frame as f64) * 0.15,
                start_opacity: 100.0,
                end_opacity: 25.0,
                composite: RepeaterComposite::Above,
            }),
        ];
        let paint = shape_paint_stack(
            &style,
            &[(&cutout, 0.0, 0.0, 84.0, 84.0)],
            &mods,
            &tr,
            (f64::from(WIDTH), f64::from(HEIGHT)),
            1.0,
            1.0,
            false,
            false,
            frame as f64 / 60.0,
        );
        cpu_times_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        paints.push(paint);
    }

    // Warm up pipelines and texture pools.
    for paint in &paints[..WARMUP] {
        let _ = painter
            .paint(&gpu.device, &gpu.queue, paint, (WIDTH, HEIGHT))
            .expect("warmup paint");
    }
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    painter.clear_cache();

    let mut gpu_times_ms = Vec::with_capacity(ROUNDS);
    for round in 0..ROUNDS {
        let base = WARMUP + round * BATCH;
        let t0 = Instant::now();
        for paint in &paints[base..base + BATCH] {
            let _ = painter
                .paint(&gpu.device, &gpu.queue, paint, (WIDTH, HEIGHT))
                .expect("4K paint");
        }
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        gpu_times_ms.push((t0.elapsed().as_secs_f64() * 1000.0) / BATCH as f64);
        painter.clear_cache();
    }

    cpu_times_ms.sort_by(f64::total_cmp);
    gpu_times_ms.sort_by(f64::total_cmp);
    let median_cpu = cpu_times_ms[cpu_times_ms.len() / 2];
    let median_gpu = gpu_times_ms[gpu_times_ms.len() / 2];
    let min_gpu = gpu_times_ms[0];
    let max_gpu = *gpu_times_ms.last().unwrap();

    eprintln!(
        "perf_4k_64_copy_repeater_boolean_merge_gpu: cpu_median={median_cpu:.3} ms, gpu_median={median_gpu:.3} ms (min={min_gpu:.3} ms, max={max_gpu:.3} ms, budget={BUDGET_MS:.1} ms)"
    );
    assert!(
        median_gpu <= BUDGET_MS,
        "4K 64-copy repeater + boolean Merge Paths GPU render time {median_gpu:.3} ms exceeded budget {BUDGET_MS:.1} ms"
    );
}
