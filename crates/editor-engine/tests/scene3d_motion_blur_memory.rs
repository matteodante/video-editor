//! Finding 1 regression tests: bounded GPU memory during 3D sub-frame motion blur,
//! batched GPU submission with deferred `TextPainter` recycling, non-multiplying nested 3D
//! compositions, and explicit GPU memory-limit refusal.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

mod support;

use editor_core::compose::text_style_at;
use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::color_kit::OutputTarget;
use editor_engine::render_graph::{
    PersistentScenePasses, Scene3dAssetCache, Scene3dViewOptions, execute_scene_3d_with_cache,
};
use editor_engine::scene::{FrameDrawer, TextKit, place, place_text};
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::pool::TexturePool;
use editor_gpu::scene3d::Scene3dRenderer;
use editor_gpu::text::TextPainter;
use editor_gpu::working::WorkingFormat;
use editor_types::text::TextPaint;
use serde_json::json;
use std::cell::RefCell;

fn make_4k_four_lights_project(samples: u32) -> Project {
    let lights = [
        ("l0", [-600.0, -500.0, -900.0]),
        ("l1", [600.0, -450.0, -850.0]),
        ("l2", [-500.0, 450.0, -800.0]),
        ("l3", [550.0, 400.0, -950.0]),
    ]
    .into_iter()
    .map(|(id, pos)| {
        json!({
            "id": id, "name": id, "trackId": "t0", "from": 0, "durationInFrames": 10,
            "kind": "directional", "color": [1.0, 0.96, 0.92], "intensity": 0.6,
            "position": pos, "target": [0.0, 0.0, 0.0],
            "castsShadows": true, "shadowDarkness": 0.7, "shadowDiffusion": 2.0,
            "shadowResolution": 4096, "shadowLightSize": 18.0, "shadowFitCamera": true
        })
    })
    .collect::<Vec<_>>();

    Project::parse(
        &json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "mb-4k-4lights",
            "name": "mb-4k-4lights",
            "metadata": { "width": 3840, "height": 2160, "fps": 60, "backgroundColor": "#10141c" },
            "media": {},
            "timeline": {
                "tracks": [
                    { "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                    { "id": "t1", "name": "V2", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
                ],
                "items": [
                    {
                        "id": "floor", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 10,
                        "shapeType": "rectangle", "fillColor": "#808898",
                        "transform": { "x": 0, "y": 0, "width": 2400.0, "height": 1400.0 },
                        "transform3d": { "is3d": true, "position": [0, 0, 220], "scale": [100, 100, 100] },
                        "extrusion": { "depth": 12.0, "bevelStyle": "none" }
                    },
                    {
                        "id": "caster", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 10,
                        "shapeType": "rectangle", "fillColor": "#e06040",
                        "transform": { "x": -120, "y": 0, "width": 500.0, "height": 300.0 },
                        "transform3d": { "is3d": true, "position": [-120, 0, -40], "rotation": [12, 22, 0], "scale": [100, 100, 100] },
                        "extrusion": { "depth": 40.0, "bevelStyle": "none" }
                    }
                ],
                "lights": lights,
                "scene3d": {
                    "linearShading": true,
                    "motionBlur": {
                        "shutterDegrees": 180.0,
                        "shutterPhase": -90.0,
                        "samples": samples,
                        "previewSamples": samples,
                        "accumulateDof": false
                    }
                },
                "keyframes": [{
                    "itemId": "caster",
                    "lanes": [{
                        "property": "x",
                        "keyframes": [
                            { "id": "k0", "frame": 0, "value": -200.0, "easing": "linear" },
                            { "id": "k1", "frame": 5, "value": 200.0, "easing": "linear" }
                        ]
                    }]
                }],
                "transitions": [], "compositions": []
            }
        })
        .to_string(),
    )
    .unwrap()
}

fn readback_rgba8(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<u8> {
    let (w, h) = (texture.width(), texture.height());
    let row = (w * 4).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mb mem readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let sl = buf.slice(..);
    sl.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = sl.get_mapped_range().unwrap();
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        let src = y * row as usize;
        let dst = y * (w as usize) * 4;
        out[dst..dst + (w as usize) * 4].copy_from_slice(&mapped[src..src + (w as usize) * 4]);
    }
    out
}

#[test]
fn motion_blur_4k_4x4096_reuses_targets_without_pool_thrash() {
    let gpu = Gpu::new(false).expect("GPU");
    let format = wgpu::TextureFormat::Rgba16Float;

    let run_samples = |samples: u32| -> usize {
        let project = make_4k_four_lights_project(samples);
        // Tight export-like pool budget (256 MiB < 414 MiB single-sample working set):
        // returning targets to the pool between samples would evict and reallocate every sample.
        let pool = TexturePool::with_budget_bytes(256 * 1024 * 1024);
        let compositor =
            Compositor::with_pool(&gpu.device, format, WorkingFormat::Float16, pool.clone());
        let renderer =
            Scene3dRenderer::new(&gpu.device, format, WorkingFormat::Float16, pool.clone());
        let mut cache = Scene3dAssetCache::default();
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
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let (placed, _) = execute_scene_3d_with_cache(
            &drawer,
            &renderer,
            &mut cache,
            &mut enc,
            2,
            (3840, 2160),
            true,
            Scene3dViewOptions::default(),
        )
        .expect("4K 4x4096 render must succeed");
        gpu.queue.submit([enc.finish()]);
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let made = pool.made();
        drop(placed);
        drop(cache);
        assert_eq!(
            pool.live_bytes(),
            0,
            "pool must have zero leaked live bytes"
        );
        made
    };

    let made_8 = run_samples(8);
    let made_16 = run_samples(16);
    assert!(
        made_8 <= 12,
        "4K 4x4096 at 8 samples must hold targets across the loop without pool thrash, made={made_8}"
    );
    assert_eq!(
        made_16, made_8,
        "doubling samples from 8 to 16 must allocate zero additional GPU textures (made_8={made_8}, made_16={made_16})"
    );
}

#[test]
fn nested_3d_comp_inside_sampling_parent_does_not_multiply_samples_and_still_blurs() {
    let make_project = |child_mb: bool| {
        let child_scene3d = if child_mb {
            json!({
                "motionBlur": {
                    "shutterDegrees": 180.0,
                    "shutterPhase": -90.0,
                    "samples": 8,
                    "previewSamples": 8
                }
            })
        } else {
            json!({})
        };
        Project::parse(
            &json!({
                "schemaVersion": SCHEMA_VERSION,
                "id": "nested-mb",
                "name": "nested-mb",
                "metadata": { "width": 240, "height": 120, "fps": 30, "backgroundColor": "#000000" },
                "media": {},
                "timeline": {
                    "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }],
                    "items": [{
                        "id": "pc", "type": "composition", "trackId": "t0", "compositionId": "child3d",
                        "from": 0, "durationInFrames": 10,
                        "compositionWidth": 240, "compositionHeight": 120,
                        "collapseTransformations": false,
                        "transform": { "x": 0, "y": 0, "width": 240, "height": 120 },
                        "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
                    }],
                    "scene3d": {
                        "motionBlur": {
                            "shutterDegrees": 180.0,
                            "shutterPhase": -90.0,
                            "samples": 8,
                            "previewSamples": 8
                        }
                    },
                    "transitions": [], "keyframes": [],
                    "compositions": [{
                        "id": "child3d", "name": "child3d", "width": 240, "height": 120, "fps": 30, "durationInFrames": 10,
                        "tracks": [{ "id": "ct0", "name": "CV1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }],
                        "items": [{
                            "id": "bar", "type": "shape", "trackId": "ct0", "from": 0, "durationInFrames": 10,
                            "shapeType": "rectangle", "fillColor": "#ffffff",
                            "transform": { "x": -60, "y": 0, "width": 20, "height": 60 },
                            "transform3d": { "is3d": true, "position": [-60, 0, 0], "scale": [100, 100, 100] }
                        }],
                        "scene3d": child_scene3d,
                        "keyframes": [{
                            "itemId": "bar",
                            "lanes": [{
                                "property": "x",
                                "keyframes": [
                                    { "id": "ck0", "frame": 0, "value": -80.0, "easing": "linear" },
                                    { "id": "ck1", "frame": 4, "value": 80.0, "easing": "linear" }
                                ]
                            }]
                        }],
                        "transitions": []
                    }]
                }
            })
            .to_string(),
        )
        .unwrap()
    };

    let gpu = Gpu::new(true).expect("GPU");
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let book = support::closed_book(&[support::INTER_BOLD]);
    let no_retouch = |_: &mut TextPaint| {};

    let render = |proj: &Project| -> (Vec<u8>, usize, u64) {
        let pool = TexturePool::with_budget_bytes(128 * 1024 * 1024);
        let compositor =
            Compositor::with_pool(&gpu.device, format, WorkingFormat::Float16, pool.clone());
        let passes = PersistentScenePasses::new(format, WorkingFormat::Float16, pool.clone());
        let painter = RefCell::new(TextPainter::new(&gpu.device, format));
        let text_kit = TextKit {
            fonts: &book,
            painter: &painter,
            queue: &gpu.queue,
            place: &place_text,
            animate: &text_style_at,
            retouch: &no_retouch,
        };
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nested mb target"),
            size: wgpu::Extent3d {
                width: 240,
                height: 120,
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
            project: proj,
            pictures: &empty,
            place: &place,
            text: Some(&text_kit),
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
        let (placed, _) = drawer
            .layers_with_passes(
                &mut enc,
                2,
                (240, 120),
                true,
                Scene3dViewOptions::default(),
                Some(&passes),
            )
            .unwrap();
        let resolved = drawer.resolve(&placed).unwrap();
        drawer
            .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
            .unwrap();
        gpu.queue.submit([enc.finish()]);
        painter.borrow_mut().after_submit();
        let checkouts = pool.made() + pool.reused();
        let samples = passes.scene3d_samples_executed();
        let rgba = readback_rgba8(&gpu, &target);
        (rgba, checkouts, samples)
    };

    let (px_ref, checkouts_ref, samples_ref) = render(&make_project(false));
    let (px_both, checkouts_both, samples_both) = render(&make_project(true));

    // The nested 3D comp must NOT multiply 8 x 8 samples when parent is already sampling.
    assert_eq!(
        samples_both, 16,
        "expected 8 parent + 8 nested samples (16 total, never 8 + 64 = 72), got {samples_both} (ref={samples_ref})"
    );
    assert!(
        checkouts_both <= checkouts_ref + 4,
        "nested 3D motion blur multiplied samples instead of deferring to sampling parent: both={checkouts_both}, ref={checkouts_ref}"
    );
    // And the nested bar must still move smoothly inside the parent's shutter (matching parent-only blur).
    let mut mid_gray_cols = 0usize;
    for x in 0..240usize {
        let r = px_both[(60 * 240 + x) * 4];
        if r > 20 && r < 235 {
            mid_gray_cols += 1;
        }
    }
    assert!(
        mid_gray_cols >= 8,
        "nested moving shape must remain motion-blurred across parent shutter, mid_gray_cols={mid_gray_cols}"
    );
    let max_diff = px_both
        .iter()
        .zip(px_ref.iter())
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 2,
        "nested 3D comp inside sampling parent must match parent-only shutter integration, max_diff={max_diff}"
    );
}

#[test]
fn batched_motion_blur_submits_recycle_text_outputs_without_overwrite() {
    let proj = Project::parse(
        &json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "batched-text-mb",
            "name": "batched-text-mb",
            "metadata": { "width": 240, "height": 120, "fps": 30, "backgroundColor": "#000000" },
            "media": {},
            "timeline": {
                "tracks": [{ "id": "t0", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }],
                "items": [{
                    "id": "dyn", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 10,
                    "shapeType": "rectangle", "fillColor": "#44ccff", "cornerRadius": 2.0,
                    "transform": { "x": 0, "y": 0, "width": 120.0, "height": 60.0 },
                    "transform3d": { "is3d": true, "position": [0, 0, 0], "scale": [100, 100, 100] }
                }],
                "scene3d": {
                    "motionBlur": {
                        "shutterDegrees": 180.0,
                        "shutterPhase": -90.0,
                        "samples": 48,
                        "previewSamples": 48
                    }
                },
                "keyframes": [{
                    "itemId": "dyn",
                    "lanes": [
                        {
                            "property": "cornerRadius",
                            "keyframes": [
                                { "id": "r0", "frame": 0, "value": 2.0, "easing": "linear" },
                                { "id": "r1", "frame": 4, "value": 24.0, "easing": "linear" }
                            ]
                        },
                        {
                            "property": "cropLeft",
                            "keyframes": [
                                { "id": "c0", "frame": 0, "value": 0.0, "easing": "linear" },
                                { "id": "c1", "frame": 4, "value": 0.02, "easing": "linear" }
                            ]
                        }
                    ]
                }],
                "transitions": [], "compositions": []
            }
        })
        .to_string(),
    )
    .unwrap();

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
    let book = support::closed_book(&[support::INTER_BOLD]);
    let painter = RefCell::new(TextPainter::new(&gpu.device, format));
    let no_retouch = |_: &mut TextPaint| {};
    let text_kit = TextKit {
        fonts: &book,
        painter: &painter,
        queue: &gpu.queue,
        place: &place_text,
        animate: &text_style_at,
        retouch: &no_retouch,
    };
    let empty = |_: &str| None;
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &proj,
        pictures: &empty,
        place: &place,
        text: Some(&text_kit),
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
        &mut cache,
        &mut enc,
        2,
        (240, 120),
        true,
        Scene3dViewOptions::default(),
    )
    .unwrap();
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("batched text mb target"),
        size: wgpu::Extent3d {
            width: 240,
            height: 120,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let resolved = drawer.resolve(&placed).unwrap();
    drawer
        .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
        .unwrap();
    // Before caller's final submit, mid-loop batch submits must already have recycled
    // retired TextPainter output textures safely across batches (since width varies by ~1px,
    // use same-size animated shape or check mid-loop after_submit).
    let reused_mid_frame = painter.borrow().output_pool().reused();
    gpu.queue.submit([enc.finish()]);
    painter.borrow_mut().after_submit();
    let rgba = readback_rgba8(&gpu, &target);
    let center = &rgba[(60 * 240 + 120) * 4..(60 * 240 + 120) * 4 + 4];
    assert!(
        center[2] > 200 && center[1] > 150,
        "center of blurred cyan shape must stay bright cyan, got {center:?}"
    );
    assert!(
        reused_mid_frame > 0,
        "48-sample motion blur must submit in batches and recycle TextPainter outputs mid-frame, reused={reused_mid_frame}"
    );
}

#[test]
fn motion_blur_refuses_request_exceeding_gpu_memory_limit_without_allocating() {
    let gpu = Gpu::new(false).expect("GPU");
    let format = wgpu::TextureFormat::Rgba16Float;
    let project = make_4k_four_lights_project(64);
    let pool = TexturePool::with_budget_bytes(256 * 1024 * 1024);
    let compositor =
        Compositor::with_pool(&gpu.device, format, WorkingFormat::Float16, pool.clone());
    // 4K + 4x4096 + 32f accum needs ~541 MiB (> 512 MiB explicit ceiling): must fail upfront
    // before allocating a single GPU texture, and must never silently lower quality.
    let renderer = Scene3dRenderer::new(&gpu.device, format, WorkingFormat::Float16, pool.clone())
        .with_memory_limit_bytes(512 * 1024 * 1024);
    let mut cache = Scene3dAssetCache::default();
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
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let err = execute_scene_3d_with_cache(
        &drawer,
        &renderer,
        &mut cache,
        &mut enc,
        2,
        (3840, 2160),
        true,
        Scene3dViewOptions::default(),
    )
    .err()
    .expect("request exceeding GPU working-set limit must return an explicit error");
    assert!(
        err.contains("working-set limit") && err.contains("MiB"),
        "error message must clearly explain the memory limit refusal, got: {err}"
    );
    assert_eq!(
        pool.made(),
        0,
        "refused 3D render must allocate zero GPU textures before failing"
    );
    assert_eq!(pool.live_bytes(), 0);
}
