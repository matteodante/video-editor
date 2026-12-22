#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::Project;
use editor_engine::kits::{Effects, Texts, Transitions};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::working::WorkingFormat;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const CANVAS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

fn readback(gpu: &Gpu, texture: &wgpu::Texture, mut encoder: wgpu::CommandEncoder) -> Vec<u8> {
    let (w, h) = (texture.width(), texture.height());
    let row = (w * 8).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("m6 readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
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
    gpu.queue.submit([encoder.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let raw = slice.get_mapped_range().expect("mapped").to_vec();
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w * 4 {
            let at = (y * row + x * 2) as usize;
            let bits = u16::from_le_bytes([raw[at], raw[at + 1]]);
            let sign = if bits & 0x8000 != 0 { -1.0f32 } else { 1.0 };
            let exp = i32::from((bits >> 10) & 0x1f);
            let frac = f32::from(bits & 0x3ff);
            let v = sign
                * match exp {
                    0 => frac * 2f32.powi(-24),
                    31 => f32::INFINITY,
                    e => (1.0 + frac / 1024.0) * 2f32.powi(e - 15),
                };
            out.push((v.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    out
}

#[test]
fn product_kits_draw_text_motion_captions_vello_shapes_and_mask_transitions_at_preview_scale() {
    let json = r##"{
      "schemaVersion": "2.1",
      "metadata": { "width": 640, "height": 360, "fps": 30, "backgroundColor": "#101820" },
      "timeline": {
        "tracks": [
          { "id": "t0", "kind": "video", "order": 0, "items": [] },
          { "id": "t1", "kind": "video", "order": 1, "items": [] },
          { "id": "t2", "kind": "video", "order": 2, "items": [] },
          { "id": "t3", "kind": "video", "order": 3, "items": [] }
        ],
        "items": [
          {
            "id": "sub",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 60,
            "type": "subtitle",
            "cues": [
              { "id": "c1", "startSeconds": 0.0, "endSeconds": 0.8, "text": "{\\an2}Cue <b>One</b>" },
              { "id": "c2", "startSeconds": 0.8, "endSeconds": 2.0, "text": "<font color=\"#ff3366\"><i>Cue Two</i></font>" }
            ],
            "fontSize": 36,
            "fontFamily": "Inter",
            "color": "#ffffff",
            "backgroundColor": "#111827",
            "backgroundRadius": 8,
            "transform": { "x": 0, "y": 110, "width": 480, "height": 80, "rotation": 0, "opacity": 1 }
          },
          {
            "id": "txt",
            "trackId": "t1",
            "from": 0,
            "durationInFrames": 60,
            "type": "text",
            "text": "DRONE V2",
            "fontSize": 48,
            "fontFamily": "Montserrat",
            "fontWeight": "bold",
            "color": "#ffffff",
            "textMotion": {
              "in": { "presetId": "fade-up", "durationFrames": 12, "staggerFrames": 3, "intensity": 1, "order": "forward", "easing": "ease-out", "seed": 0 }
            },
            "transform": { "x": 0, "y": -100, "width": 440, "height": 90, "rotation": 0, "opacity": 1 }
          },
          {
            "id": "shp",
            "trackId": "t2",
            "from": 0,
            "durationInFrames": 60,
            "type": "shape",
            "shapeType": "star",
            "isMask": false,
            "fillType": "linear",
            "fillColor": "#ef4444",
            "gradientStartColor": "#f97316",
            "gradientEndColor": "#3b82f6",
            "gradientAngle": 35,
            "strokeColor": "#ffffff",
            "strokeWidth": 4,
            "strokeEnabled": true,
            "transform": { "x": -180, "y": 0, "width": 120, "height": 120, "rotation": 10, "opacity": 1 }
          },
          {
            "id": "bg1",
            "trackId": "t3",
            "from": 0,
            "durationInFrames": 30,
            "type": "shape",
            "shapeType": "rectangle",
            "isMask": false,
            "fillColor": "#1d4ed8",
            "fillEnabled": true,
            "transform": { "x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1 }
          },
          {
            "id": "bg2",
            "trackId": "t3",
            "from": 30,
            "durationInFrames": 30,
            "type": "shape",
            "shapeType": "rectangle",
            "isMask": false,
            "fillColor": "#15803d",
            "fillEnabled": true,
            "transform": { "x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1 }
          }
        ],
        "transitions": [
          {
            "id": "tr0",
            "type": "crossfade",
            "presentation": "barnDoor",
            "timing": "ease-in-out",
            "leftClipId": "bg1",
            "rightClipId": "bg2",
            "trackId": "t3",
            "durationInFrames": 12,
            "alignment": 0.5
          }
        ],
        "keyframes": [],
        "compositions": []
      }
    }"##;

    let project = Project::parse(json).expect("parse M6 project");
    let gpu = Gpu::new(true).expect("GPU");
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
    let effect_kit = effects.kit();
    let text_kit = texts.kit(&gpu.queue);
    let transition_kit = transitions.kit();
    let no_pic = |_: &str| -> Option<(&Picture, (u32, u32))> { None };

    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format: CANVAS,
        project: &project,
        pictures: &no_pic,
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
    };

    let size = (320u32, 180u32);
    let render_at = |frame: i64| -> Vec<u8> {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let placed = drawer
            .layers_at(&mut encoder, frame, size)
            .expect("draw frame");
        let resolved = drawer.resolve(&placed).expect("resolve");
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("m6 target"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CANVAS,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        compositor.encode_layers(
            &gpu.device,
            &mut encoder,
            &target,
            project.background,
            &resolved,
        );
        drop(resolved);
        readback(&gpu, &target, encoder)
    };

    let f2 = render_at(2);
    let f10 = render_at(10);
    let f30 = render_at(30);
    let f45 = render_at(45);

    assert_eq!(errors.load(Ordering::Relaxed), 0, "zero wgpu errors");
    let diff = |a: &[u8], b: &[u8]| -> f64 {
        let changed = a
            .chunks(4)
            .zip(b.chunks(4))
            .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > 4))
            .count();
        changed as f64 / (a.len() / 4) as f64
    };
    assert!(diff(&f2, &f10) > 0.005, "textMotion should animate pixels");
    assert!(
        diff(&f10, &f30) > 0.25,
        "barnDoor transition + cue switch should visibly change frame"
    );
    assert!(
        diff(&f30, &f45) > 0.25,
        "post-transition frame should finish revealing incoming clip (diff30_45={:.4}, f10={:?}, f30={:?}, f45={:?})",
        diff(&f30, &f45),
        &f10[0..4],
        &f30[0..4],
        &f45[0..4]
    );
}

#[test]
fn unlocked_gpu_combinations_render_cleanly() {
    let json = r##"{
      "schemaVersion": "2.1",
      "metadata": { "width": 640, "height": 360, "fps": 30, "backgroundColor": "#101820" },
      "timeline": {
        "tracks": [
          { "id": "t0", "kind": "video", "order": 0, "items": [] },
          { "id": "t1", "kind": "video", "order": 1, "items": [] },
          { "id": "t2", "kind": "video", "order": 2, "items": [] },
          { "id": "t3", "kind": "video", "order": 3, "items": [] }
        ],
        "items": [
          {
            "id": "txt-rot",
            "trackId": "t0",
            "from": 0,
            "durationInFrames": 30,
            "type": "text",
            "text": "ROTATED",
            "fontSize": 36,
            "fontFamily": "Inter",
            "color": "#ffffff",
            "backgroundColor": "#1e293b",
            "backgroundRadius": 12,
            "effects": [
              { "id": "fx-txt", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-invert", "params": {} } }
            ],
            "cornerPin": { "topLeft": [12, 8], "topRight": [-10, 4], "bottomRight": [6, -8], "bottomLeft": [-4, 10] },
            "transform": { "x": 120, "y": -60, "width": 260, "height": 80, "rotation": 15, "opacity": 1 }
          },
          {
            "id": "shp-blend",
            "trackId": "t1",
            "from": 0,
            "durationInFrames": 30,
            "type": "shape",
            "shapeType": "rectangle",
            "isMask": false,
            "fillColor": "#f59e0b",
            "fillEnabled": true,
            "blendMode": "multiply",
            "effects": [
              { "id": "fx-shp", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-invert", "params": {} } }
            ],
            "cornerPin": { "topLeft": [8, 12], "topRight": [-12, 0], "bottomRight": [0, -10], "bottomLeft": [-6, 6] },
            "transform": { "x": -120, "y": 40, "width": 160, "height": 120, "rotation": 0, "opacity": 1 }
          },
          {
            "id": "sub-inst",
            "trackId": "t2",
            "from": 0,
            "durationInFrames": 30,
            "type": "composition",
            "compositionId": "sub1",
            "compositionWidth": 320,
            "compositionHeight": 180,
            "transform": { "x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1 }
          },
          {
            "id": "mask-star",
            "trackId": "t2",
            "from": 0,
            "durationInFrames": 30,
            "type": "shape",
            "shapeType": "star",
            "isMask": true,
            "maskType": "alpha",
            "maskInvert": true,
            "maskOpacity": 90,
            "maskFeather": 4,
            "points": 5,
            "innerRadius": 0.45,
            "transform": { "x": 160, "y": 40, "width": 140, "height": 140, "rotation": 12, "opacity": 1 }
          },
          {
            "id": "bg1",
            "trackId": "t3",
            "from": 0,
            "durationInFrames": 15,
            "type": "shape",
            "shapeType": "rectangle",
            "isMask": false,
            "fillColor": "#1d4ed8",
            "fillEnabled": true,
            "blendMode": "screen",
            "effects": [
              { "id": "fx-bg1", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-invert", "params": {} } }
            ],
            "transform": { "x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1 }
          },
          {
            "id": "bg2",
            "trackId": "t3",
            "from": 15,
            "durationInFrames": 15,
            "type": "shape",
            "shapeType": "rectangle",
            "isMask": false,
            "fillColor": "#15803d",
            "fillEnabled": true,
            "transform": { "x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1 }
          }
        ],
        "transitions": [
          {
            "id": "tr0",
            "type": "crossfade",
            "presentation": "fade",
            "timing": "linear",
            "leftClipId": "bg1",
            "rightClipId": "bg2",
            "trackId": "t3",
            "durationInFrames": 10,
            "alignment": 0.5
          }
        ],
        "keyframes": [],
        "compositions": [
          {
            "id": "sub1",
            "durationInFrames": 30,
            "width": 320,
            "height": 180,
            "fps": 30,
            "tracks": [
              { "id": "st0", "kind": "video", "order": 0, "items": [] },
              { "id": "st1", "kind": "video", "order": 1, "items": [] }
            ],
            "items": [
              {
                "id": "sub-top",
                "trackId": "st0",
                "from": 0,
                "durationInFrames": 30,
                "type": "shape",
                "shapeType": "circle",
                "isMask": false,
                "fillColor": "#ef4444",
                "fillEnabled": true,
                "blendMode": "multiply",
                "transform": { "x": 0, "y": 0, "width": 120, "height": 120, "rotation": 0, "opacity": 1 }
              },
              {
                "id": "sub-bot",
                "trackId": "st1",
                "from": 0,
                "durationInFrames": 30,
                "type": "shape",
                "shapeType": "rectangle",
                "isMask": false,
                "fillColor": "#f8fafc",
                "fillEnabled": true,
                "transform": { "x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1 }
              }
            ],
            "transitions": [],
            "keyframes": []
          }
        ]
      }
    }"##;

    let project = Project::parse(json).expect("parse unlocked combinations project");
    let gpu = Gpu::new(true).expect("GPU");
    let errors = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&errors);
    gpu.device.on_uncaptured_error(Arc::new(move |e| {
        eprintln!("wgpu error: {e}");
        count.fetch_add(1, Ordering::Relaxed);
    }));
    let compositor = Compositor::new(&gpu.device, CANVAS, WorkingFormat::Float16);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool(&gpu.device, CANVAS, WorkingFormat::Float16, pool.clone())
        .expect("effects");
    let texts = Texts::new(&gpu.device, CANVAS);
    let transitions =
        Transitions::with_pool(&gpu.device, CANVAS, WorkingFormat::Float16, pool.clone())
            .expect("transitions");
    let pin = editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, CANVAS, pool);
    let effect_kit = effects.kit();
    let text_kit = texts.kit(&gpu.queue);
    let transition_kit = transitions.kit();
    let no_pic = |_: &str| -> Option<(&Picture, (u32, u32))> { None };
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format: CANVAS,
        project: &project,
        pictures: &no_pic,
        place: &place,
        text: Some(&text_kit),
        lottie: None,
        transitions: Some(&transition_kit),
        effects: Some(&effect_kit),
        pin: Some(&pin),
        video: None,
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };

    let size = (320u32, 180u32);
    let render_at = |frame: i64| -> Vec<u8> {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let placed = drawer
            .layers_at(&mut encoder, frame, size)
            .expect("draw frame");
        let resolved = drawer.resolve(&placed).expect("resolve");
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("m65 unlocked target"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: CANVAS,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        compositor.encode_layers(
            &gpu.device,
            &mut encoder,
            &target,
            project.background,
            &resolved,
        );
        drop(resolved);
        readback(&gpu, &target, encoder)
    };

    let f5 = render_at(5);
    let f15 = render_at(15);
    let f25 = render_at(25);
    assert_eq!(errors.load(Ordering::Relaxed), 0, "zero wgpu errors");
    let changed = f5
        .chunks(4)
        .zip(f15.chunks(4))
        .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > 4))
        .count();
    let changed_end = f15
        .chunks(4)
        .zip(f25.chunks(4))
        .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > 4))
        .count();
    assert!(
        changed > 100 && changed_end > 100,
        "transition should visibly update: changed={changed}, changed_end={changed_end}, f5={:?}, f15={:?}, f25={:?}",
        &f5[0..4],
        &f15[0..4],
        &f25[0..4]
    );
}

fn render_project_frame(json: &str, frame: i64, size: (u32, u32)) -> (Vec<u8>, usize) {
    let project = Project::parse(json).expect("parse project");
    let gpu = Gpu::new(true).expect("GPU");
    let errors = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&errors);
    gpu.device.on_uncaptured_error(Arc::new(move |e| {
        eprintln!("wgpu error: {e}");
        count.fetch_add(1, Ordering::Relaxed);
    }));
    let compositor = Compositor::new(&gpu.device, CANVAS, WorkingFormat::Float16);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool(&gpu.device, CANVAS, WorkingFormat::Float16, pool.clone())
        .expect("effects");
    let texts = Texts::new(&gpu.device, CANVAS);
    let transitions =
        Transitions::with_pool(&gpu.device, CANVAS, WorkingFormat::Float16, pool.clone())
            .expect("transitions");
    let pin = editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, CANVAS, pool);
    let effect_kit = effects.kit();
    let text_kit = texts.kit(&gpu.queue);
    let transition_kit = transitions.kit();
    let no_pic = |_: &str| -> Option<(&Picture, (u32, u32))> { None };
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format: CANVAS,
        project: &project,
        pictures: &no_pic,
        place: &place,
        text: Some(&text_kit),
        lottie: None,
        transitions: Some(&transition_kit),
        effects: Some(&effect_kit),
        pin: Some(&pin),
        video: None,
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: None,
    };
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let placed = drawer
        .layers_at(&mut encoder, frame, size)
        .expect("draw frame");
    let resolved = drawer.resolve(&placed).expect("resolve");
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test target"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: CANVAS,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    compositor.encode_layers(
        &gpu.device,
        &mut encoder,
        &target,
        project.background,
        &resolved,
    );
    drop(resolved);
    let pixels = readback(&gpu, &target, encoder);
    (pixels, errors.load(Ordering::Relaxed))
}

#[test]
fn xform4_comp5_effected_masked_layer_is_not_double_masked() {
    let json = r##"{
      "schemaVersion": "2.1",
      "metadata": { "width": 64, "height": 64, "fps": 30, "backgroundColor": "#000000" },
      "timeline": {
        "tracks": [
          { "id": "tm", "kind": "video", "order": 0, "items": [] },
          { "id": "tv", "kind": "video", "order": 1, "items": [] }
        ],
        "items": [
          {
            "id": "mask", "trackId": "tm", "from": 0, "durationInFrames": 10,
            "type": "shape", "shapeType": "rectangle", "isMask": true,
            "maskType": "alpha", "maskOpacity": 50, "maskFeather": 0,
            "transform": { "x": 0, "y": 0, "width": 64, "height": 64 }
          },
          {
            "id": "red", "trackId": "tv", "from": 0, "durationInFrames": 10,
            "type": "shape", "shapeType": "rectangle", "isMask": false,
            "fillColor": "#ff0000", "fillEnabled": true,
            "effects": [{ "id": "fx", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-brightness", "params": { "amount": 0.0 } } }],
            "transform": { "x": 0, "y": 0, "width": 64, "height": 64 }
          }
        ],
        "transitions": [], "keyframes": [], "compositions": []
      }
    }"##;
    let (px, errs) = render_project_frame(json, 0, (64, 64));
    assert_eq!(errs, 0);
    let center = ((32 * 64 + 32) * 4) as usize;
    let r = px[center];
    assert!(
        (i32::from(r) - 128).abs() <= 4,
        "50% alpha mask on effected layer must yield R~128 (not double-masked m^2~64), got R={r}"
    );
}

#[test]
fn comp6_adjustment_layers_run_bottom_to_top_on_composite() {
    // Non-commuting adjustment stack over 0.25 gray (#404040):
    // Track 2 (bottom): shape #404040 (~0.251)
    // Track 1 (lower adj): gpu-brightness +0.25 -> ~0.501
    // Track 0 (upper adj): gpu-invert -> 1.0 - 0.501 = ~0.499 (~127)
    // Buggy top-to-bottom order produced brightness(invert(0.251)) = 0.749 + 0.25 = 0.999 (~255).
    let json = r##"{
      "schemaVersion": "2.1",
      "metadata": { "width": 64, "height": 64, "fps": 30, "backgroundColor": "#000000" },
      "timeline": {
        "tracks": [
          { "id": "t-top", "kind": "video", "order": 0, "items": [] },
          { "id": "t-upper-adj", "kind": "video", "order": 1, "items": [] },
          { "id": "t-lower-adj", "kind": "video", "order": 2, "items": [] },
          { "id": "t-base", "kind": "video", "order": 3, "items": [] }
        ],
        "items": [
          {
            "id": "top-unaffected", "trackId": "t-top", "from": 0, "durationInFrames": 10,
            "type": "shape", "shapeType": "rectangle", "isMask": false,
            "fillColor": "#00ff00", "fillEnabled": true,
            "transform": { "x": -24, "y": -24, "width": 16, "height": 16 }
          },
          {
            "id": "adj-upper", "trackId": "t-upper-adj", "from": 0, "durationInFrames": 10,
            "type": "adjustment",
            "effects": [{ "id": "e1", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-invert", "params": {} } }]
          },
          {
            "id": "adj-lower", "trackId": "t-lower-adj", "from": 0, "durationInFrames": 10,
            "type": "adjustment",
            "effects": [{ "id": "e2", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-brightness", "params": { "amount": 0.25 } } }]
          },
          {
            "id": "base", "trackId": "t-base", "from": 0, "durationInFrames": 10,
            "type": "shape", "shapeType": "rectangle", "isMask": false,
            "fillColor": "#404040", "fillEnabled": true,
            "transform": { "x": 0, "y": 0, "width": 64, "height": 64 }
          }
        ],
        "transitions": [], "keyframes": [], "compositions": []
      }
    }"##;
    let (px, errs) = render_project_frame(json, 0, (64, 64));
    assert_eq!(errs, 0);
    let center = ((40 * 64 + 40) * 4) as usize;
    assert!(
        (i32::from(px[center]) - 127).abs() <= 6,
        "bottom-to-top adjustment stack must produce ~127 (got {:?})",
        &px[center..center + 4]
    );
    // Top-left pixel (8,8) is covered by top-unaffected green (#00ff00), unaffected by adjustments below it
    let tl = ((8 * 64 + 8) * 4) as usize;
    assert!(
        px[tl] < 10 && px[tl + 1] > 245 && px[tl + 2] < 10,
        "layer above adjustments must stay pure green, got {:?}",
        &px[tl..tl + 4]
    );
}

#[test]
fn xform7_rotated_corner_pinned_off_canvas_quad_is_not_clipped_before_turn() {
    // 100x200 red shape centered at (0, 0) on a 200x100 canvas, rotated 90 degrees!
    // Unrotated, its top/bottom extend 50px ABOVE and BELOW the 100px-tall canvas (y in [-50, 150]).
    // After 90-degree rotation, it becomes 200x100 and fills the ENTIRE 200x100 canvas!
    // Before the fix, warping unrotated to [0..200, 0..100] clipped y<0 and y>100, leaving
    // x in [0..50] and [150..200] black after rotation!
    let json = r##"{
      "schemaVersion": "2.1",
      "metadata": { "width": 200, "height": 100, "fps": 30, "backgroundColor": "#000000" },
      "timeline": {
        "tracks": [{ "id": "t0", "kind": "video", "order": 0, "items": [] }],
        "items": [
          {
            "id": "bar", "trackId": "t0", "from": 0, "durationInFrames": 10,
            "type": "shape", "shapeType": "rectangle", "isMask": false,
            "fillColor": "#ff0000", "fillEnabled": true,
            "cornerPin": { "topLeft": [1, 0], "topRight": [0, 0], "bottomRight": [0, 0], "bottomLeft": [0, 0] },
            "transform": { "x": 0, "y": 0, "width": 100, "height": 200, "rotation": 90 }
          }
        ],
        "transitions": [], "keyframes": [], "compositions": []
      }
    }"##;
    let (px, errs) = render_project_frame(json, 0, (200, 100));
    assert_eq!(errs, 0);
    // Sample at (15, 50) and (185, 50): both came from y < 0 or y > 100 pre-rotation!
    for x in [15usize, 185usize] {
        let idx = (50 * 200 + x) * 4;
        assert!(
            px[idx] > 240 && px[idx + 1] < 10 && px[idx + 2] < 10,
            "rotated corner-pinned pixel at ({x}, 50) must be red (not clipped pre-rotation), got {:?}",
            &px[idx..idx + 4]
        );
    }
}

#[test]
fn play2_preview_half_res_matches_full_res_for_blur_dither_ascii_and_pixel_sort_hq() {
    // Sharp vertical split: left half white, right half black, blurred with radius 24.
    let blur_json = r##"{
      "schemaVersion": "2.1",
      "metadata": { "width": 320, "height": 180, "fps": 30, "backgroundColor": "#000000" },
      "timeline": {
        "tracks": [{ "id": "t0", "kind": "video", "order": 0, "items": [] }],
        "items": [
          {
            "id": "left-white", "trackId": "t0", "from": 0, "durationInFrames": 10,
            "type": "shape", "shapeType": "rectangle", "isMask": false,
            "fillColor": "#ffffff", "fillEnabled": true,
            "effects": [{ "id": "b", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-gaussian-blur", "params": { "radius": 24, "samples": 8 } } }],
            "transform": { "x": -80, "y": 0, "width": 160, "height": 180 }
          }
        ],
        "transitions": [], "keyframes": [], "compositions": []
      }
    }"##;
    let (full_px, errs_f) = render_project_frame(blur_json, 0, (320, 180));
    let (half_px, errs_h) = render_project_frame(blur_json, 0, (160, 90));
    assert_eq!((errs_f, errs_h), (0, 0));
    // Sample 16 logical pixels right of the seam (u = 176/320 = 0.55 -> x=176 at full, x=88 at half)
    let full_sample = full_px[(90 * 320 + 176) * 4];
    let half_sample = half_px[(45 * 160 + 88) * 4];
    assert!(
        full_sample.abs_diff(half_sample) <= 12,
        "1/2-res preview blur must match full-res blur at matching UV: full={full_sample}, half={half_sample}"
    );

    // Also verify texel-coordinate shaders (dither, ascii, pixel-sort-hq) at half-res stay in bounds with 0 wgpu errors
    for (fx_type, params) in [
        ("gpu-dither", r#"{"cellSize": 8}"#),
        ("gpu-ascii", r#"{"fontSize": 12}"#),
        ("gpu-pixel-sort-hq", r#"{}"#),
    ] {
        let fx_json = format!(
            r##"{{
              "schemaVersion": "2.1",
              "metadata": {{ "width": 320, "height": 180, "fps": 30, "backgroundColor": "#000000" }},
              "timeline": {{
                "tracks": [{{ "id": "t0", "kind": "video", "order": 0, "items": [] }}],
                "items": [{{
                  "id": "r", "trackId": "t0", "from": 0, "durationInFrames": 10,
                  "type": "shape", "shapeType": "rectangle", "isMask": false,
                  "fillColor": "#cc6633", "fillEnabled": true,
                  "effects": [{{ "id": "fx", "enabled": true, "effect": {{ "type": "gpu-effect", "gpuEffectType": "{fx_type}", "params": {params} }} }}],
                  "transform": {{ "x": 0, "y": 0, "width": 320, "height": 180 }}
                }}],
                "transitions": [], "keyframes": [], "compositions": []
              }}
            }}"##
        );
        let (px, errs) = render_project_frame(&fx_json, 0, (160, 90));
        assert_eq!(errs, 0, "{fx_type} at half-res must produce 0 wgpu errors");
        // Rightmost pixel (155, 45) must not be transparent/black from out-of-bounds texel clamping
        let right = (45 * 160 + 155) * 4;
        assert!(
            px[right + 3] > 200,
            "{fx_type} at half-res must render valid pixels across full width, got {:?}",
            &px[right..right + 4]
        );
    }
}

/// A 64x64 project on black: `items` on tracks `t0` (top) .. `t3`, and `compositions`.
fn matte_project(items: &str, compositions: &str) -> String {
    format!(
        r##"{{"schemaVersion": "2.1",
          "metadata": {{"width": 64, "height": 64, "fps": 30, "backgroundColor": "#000000"}},
          "timeline": {{"tracks": [
              {{"id": "t0", "kind": "video", "order": 0, "items": []}},
              {{"id": "t1", "kind": "video", "order": 1, "items": []}},
              {{"id": "t2", "kind": "video", "order": 2, "items": []}},
              {{"id": "t3", "kind": "video", "order": 3, "items": []}}],
            "items": [{items}], "transitions": [], "keyframes": [], "compositions": [{compositions}]}}}}"##
    )
}

/// A white rectangle `width` x 64 at `x` (from the centre) on `track`, with `extra` fields.
fn white(id: &str, track: &str, x: i32, width: u32, extra: &str) -> String {
    format!(
        r##"{{"id": "{id}", "trackId": "{track}", "from": 0, "durationInFrames": 10, "type": "shape",
            "shapeType": "rectangle", "fillColor": "#ffffff"{extra},
            "transform": {{"x": {x}, "y": 0, "width": {width}, "height": 64, "rotation": 0, "opacity": 1}}}}"##
    )
}

fn red_at(px: &[u8], x: usize, y: usize) -> u8 {
    px[(y * 64 + x) * 4]
}

#[test]
fn track_mattes_show_a_layer_through_a_gradient_layers_alpha_or_luma() {
    // The matte: a grey-to-white gradient over the left half at half opacity, on a track below the layer it cuts.
    let gradient = r##"{"id": "grad", "trackId": "t1", "from": 0, "durationInFrames": 10, "type": "shape",
        "shapeType": "rectangle", "fillType": "linear", "gradientStartColor": "#404040",
        "gradientEndColor": "#ffffff", "gradientAngle": 90,
        "transform": {"x": -16, "y": 0, "width": 32, "height": 64, "rotation": 0, "opacity": 0.5}}"##;
    let (reference, errs) = render_project_frame(&matte_project(gradient, ""), 0, (64, 64));
    assert_eq!(errs, 0);
    let inside = |x: usize, y: usize| red_at(&reference, x, y) > 0;
    assert!(inside(4, 32) && inside(28, 32) && !inside(36, 32) && !inside(60, 32));
    for (mode, expect) in [
        (
            "alpha",
            (|_: u8, inside: bool| if inside { 128 } else { 0 }) as fn(u8, bool) -> i32,
        ),
        ("alphaInverted", |_, inside| if inside { 127 } else { 255 }),
        ("luma", |g, _| i32::from(g)),
        ("lumaInverted", |g, _| 255 - i32::from(g)),
    ] {
        let fill = white(
            "fill",
            "t0",
            0,
            64,
            &format!(r#", "trackMatte": {{"layerId": "grad", "mode": "{mode}"}}"#),
        );
        let (px, errs) = render_project_frame(
            &matte_project(&format!("{fill}, {gradient}"), ""),
            0,
            (64, 64),
        );
        assert_eq!(errs, 0);
        for y in [2, 32, 61] {
            for x in [1, 8, 20, 30, 33, 45, 62] {
                let got = i32::from(red_at(&px, x, y));
                let want = expect(red_at(&reference, x, y), inside(x, y));
                assert!(
                    (got - want).abs() <= 2,
                    "{mode} at ({x}, {y}): {got}, expected {want}"
                );
            }
        }
    }
}

#[test]
fn a_track_matte_cuts_the_layer_before_its_styles_and_reads_a_matted_precomp() {
    // An outside stroke traces the matted shape (the left half), not the whole canvas the layer covers.
    let stroked = white(
        "fill",
        "t0",
        0,
        64,
        r##", "trackMatte": {"layerId": "half", "mode": "alpha"},
            "layerStyles": [{"id": "s", "kind": "stroke", "color": "#ff0000", "size": 3, "position": "outside"}]"##,
    );
    let half = white("half", "t1", -16, 32, "");
    let (px, errs) = render_project_frame(
        &matte_project(&format!("{stroked}, {half}"), ""),
        0,
        (64, 64),
    );
    assert_eq!(errs, 0);
    let at = |x: usize| &px[(32 * 64 + x) * 4..(32 * 64 + x) * 4 + 3];
    assert_eq!(at(16), [255, 255, 255], "inside the matte");
    // Red at the stroke's default opacity, 0.75.
    assert!(
        (i32::from(at(33)[0]) - 191).abs() <= 2 && at(33)[1] == 0,
        "the stroke outside the matted edge: {:?}",
        at(33)
    );
    assert_eq!(at(48), [0, 0, 0], "outside the matte and the stroke");

    // A precomp as the matte, holding its own luma matte: white through a mid-grey left half, so the precomp is
    // white at alpha ~0.5 on the left. The root layer, through its inverted alpha, shows ~0.5 left and whole right;
    // neither matte layer draws.
    let inner = format!(
        r##"{{"id": "pc", "name": "pc", "width": 64, "height": 64, "fps": 30, "durationInFrames": 10,
            "tracks": [{{"id": "i0", "kind": "video", "order": 0, "items": []}},
                       {{"id": "i1", "kind": "video", "order": 1, "items": []}}],
            "items": [{}, {}], "transitions": [], "keyframes": []}}"##,
        white(
            "w",
            "i0",
            0,
            64,
            r#", "trackMatte": {"layerId": "g", "mode": "luma"}"#
        ),
        white("g", "i1", -16, 32, "").replace("#ffffff", "#808080"),
    );
    let precomp = r#"{"id": "pcl", "trackId": "t1", "from": 0, "durationInFrames": 10, "type": "composition",
        "compositionId": "pc", "compositionWidth": 64, "compositionHeight": 64, "transform": {"x": 0, "y": 0, "width": 64, "height": 64, "rotation": 0, "opacity": 1}}"#;
    let fill = white(
        "fill",
        "t0",
        0,
        64,
        r#", "trackMatte": {"layerId": "pcl", "mode": "alphaInverted"}"#,
    );
    let (px, errs) = render_project_frame(
        &matte_project(&format!("{fill}, {precomp}"), &inner),
        0,
        (64, 64),
    );
    assert_eq!(errs, 0);
    for (x, want) in [(8, 127), (24, 127), (40, 255), (56, 255)] {
        let got = i32::from(red_at(&px, x, 32));
        assert!((got - want).abs() <= 2, "({x}, 32): {got}, expected {want}");
    }
}

#[test]
fn a_matte_layer_with_styles_mattes_through_its_styles_too() {
    // The matte layer (the left half) strokes its outside edge; the white layer shows through the half and, at the
    // stroke's opacity (0.75), through the stroke. The matte layer itself, stroke included, does not draw.
    let fill = white(
        "fill",
        "t0",
        0,
        64,
        r#", "trackMatte": {"layerId": "half", "mode": "alpha"}"#,
    );
    let half = white(
        "half",
        "t1",
        -16,
        32,
        r##", "layerStyles": [{"id": "s", "kind": "stroke", "color": "#ff0000", "size": 3, "position": "outside"}]"##,
    );
    let (px, errs) =
        render_project_frame(&matte_project(&format!("{fill}, {half}"), ""), 0, (64, 64));
    assert_eq!(errs, 0);
    let at = |x: usize| &px[(32 * 64 + x) * 4..(32 * 64 + x) * 4 + 3];
    assert_eq!(at(16), [255, 255, 255], "inside the matte");
    assert!(
        at(33).iter().all(|&c| (i32::from(c) - 191).abs() <= 2),
        "through the matte's stroke, white at its opacity: {:?}",
        at(33)
    );
    assert_eq!(at(48), [0, 0, 0], "outside the matte and its stroke");
}

#[test]
fn stacked_mask_modes_cut_a_layer_by_their_boolean() {
    // Mask A covers x < 48 on the top track, mask B x >= 16 under it; the white layer is under both.
    let mask = |id: &str, track: &str, x: i32, mode: &str| {
        white(
            id,
            track,
            x,
            48,
            &format!(r#", "isMask": true, "maskType": "alpha", "maskMode": "{mode}""#),
        )
    };
    for (mode, visible) in [
        ("add", [true, true, true, true]),
        ("subtract", [true, false, false, false]),
        ("intersect", [false, true, true, false]),
        ("difference", [true, false, false, true]),
    ] {
        let items = format!(
            "{}, {}, {}",
            mask("a", "t0", -8, "add"),
            mask("b", "t1", 8, mode),
            white("fill", "t2", 0, 64, "")
        );
        let (px, errs) = render_project_frame(&matte_project(&items, ""), 0, (64, 64));
        assert_eq!(errs, 0);
        for (x, shown) in [8usize, 24, 40, 56].into_iter().zip(visible) {
            assert_eq!(
                red_at(&px, x, 32),
                if shown { 255 } else { 0 },
                "{mode} at x {x}"
            );
        }
    }
}

#[test]
fn a_styled_layer_strokes_the_shape_its_boolean_masks_leave() {
    // Mask A covers x < 48, mask B x >= 16; an outside stroke traces what the stack leaves of the white layer, both
    // when the stack only multiplies (cut inline) and when it does not (rasterized).
    let mask = |id: &str, track: &str, x: i32, mode: &str| {
        white(
            id,
            track,
            x,
            48,
            &format!(r#", "isMask": true, "maskType": "alpha", "maskMode": "{mode}""#),
        )
    };
    let stroke = r##", "layerStyles": [{"id": "s", "kind": "stroke", "color": "#ff0000", "size": 3, "position": "outside"}]"##;
    // (x, expected): white inside what is left, stroke red (at its default opacity, 0.75) just outside it, black
    // beyond.
    for (mode, expect) in [
        (
            "intersect",
            [
                (8, [0, 0, 0]),
                (14, [191, 0, 0]),
                (32, [255, 255, 255]),
                (49, [191, 0, 0]),
                (56, [0, 0, 0]),
            ],
        ),
        (
            "difference",
            [
                (8, [255, 255, 255]),
                (17, [191, 0, 0]),
                (32, [0, 0, 0]),
                (46, [191, 0, 0]),
                (56, [255, 255, 255]),
            ],
        ),
    ] {
        let items = format!(
            "{}, {}, {}",
            mask("a", "t0", -8, "add"),
            mask("b", "t1", 8, mode),
            white("fill", "t2", 0, 64, stroke)
        );
        let (px, errs) = render_project_frame(&matte_project(&items, ""), 0, (64, 64));
        assert_eq!(errs, 0);
        for (x, want) in expect {
            let at = &px[(32 * 64 + x) * 4..(32 * 64 + x) * 4 + 3];
            assert!(
                at.iter()
                    .zip(want)
                    .all(|(&g, w)| (i32::from(g) - w).abs() <= 2),
                "{mode} at x {x}: {at:?}, expected {want:?}"
            );
        }
    }
}

#[test]
fn a_transition_side_shows_through_its_track_matte() {
    // The outgoing white layer shows only through the left half; mid-fade, the right half holds the incoming layer
    // alone, so it is dimmer than the left, where both are white.
    let timed = |item: String, from: i64| {
        item.replace(
            r#""from": 0, "durationInFrames": 10"#,
            &format!(r#""from": {from}, "durationInFrames": 10"#),
        )
    };
    let items = format!(
        "{}, {}, {}",
        white(
            "out",
            "t1",
            0,
            64,
            r#", "trackMatte": {"layerId": "half", "mode": "alpha"}"#
        ),
        timed(white("in", "t1", 0, 64, ""), 10),
        white("half", "t2", -16, 32, "")
            .replace(r#""durationInFrames": 10"#, r#""durationInFrames": 20"#),
    );
    let json = matte_project(&items, "").replace(
        r#""transitions": []"#,
        r#""transitions": [{"id": "tr", "type": "crossfade", "presentation": "fade", "timing": "linear",
            "leftClipId": "out", "rightClipId": "in", "trackId": "t1", "durationInFrames": 6, "alignment": 0.5}]"#,
    );
    let (px, errs) = render_project_frame(&json, 10, (64, 64));
    assert_eq!(errs, 0);
    let (left, right) = (red_at(&px, 16, 32), red_at(&px, 48, 32));
    assert!(
        right > 5 && i32::from(right) < i32::from(left) - 20,
        "left (both sides) {left}, right (the incoming side alone) {right}"
    );
}

#[test]
fn hdr_pq_clip_with_cube_look_applies_look_after_color_managed_input_transform() {
    use editor_color::{Config, ConfigSource, STUDIO_CONFIG};
    use editor_core::project::ColorManagement;
    use editor_engine::color_kit::{ColorKit, OutputTarget, PQ_DISPLAY, Signal};
    use editor_engine::scene::VideoKit;
    use editor_engine::video::VideoFrame;
    use wgpu::util::DeviceExt;

    let gpu = Gpu::new(true).expect("GPU");
    let color = ColorManagement::aces();
    let kit = ColorKit::new(&gpu.device, &color).expect("color kit");

    // 3x3x3 .cube look that applies a non-linear curve on [0, 1] display codes:
    // 0.0 -> 0.0, 0.5 -> 0.25, 1.0 -> 1.0 (piecewise linear per channel).
    let mut cube = String::from("LUT_3D_SIZE 3\n");
    let vals = [0.0f32, 0.5, 1.0];
    let map = |v: f32| v * v;
    for &b in &vals {
        for &g in &vals {
            for &r in &vals {
                cube.push_str(&format!("{:.6} {:.6} {:.6}\n", map(r), map(g), map(b)));
            }
        }
    }
    let cube_escaped = serde_json::to_string(&cube).expect("escape cube");
    let json = format!(
        r##"{{
          "schemaVersion": "2.1",
          "metadata": {{
            "width": 32,
            "height": 32,
            "fps": 30,
            "workingFormat": "float32",
            "backgroundColor": "#000000",
            "colorManagement": {{
              "config": "{}",
              "workingSpace": "{}",
              "display": "{}",
              "view": "{}",
              "hdrView": "{}"
            }}
          }},
          "timeline": {{
            "tracks": [{{"id": "t1", "name": "V1", "kind": "video", "order": 0, "items": []}}],
            "items": [{{
              "id": "v1",
              "type": "video",
              "trackId": "t1",
              "mediaId": "m-hdr",
              "from": 0,
              "durationInFrames": 30,
              "sourceStart": 0,
              "sourceEnd": 30,
              "sourceFps": 30,
              "transform": {{"x": 0, "y": 0, "width": 32, "height": 32, "rotation": 0, "opacity": 1}},
              "look": {{"id": "gamma2", "cube": {cube_escaped}, "intensity": 1.0}}
            }}],
            "transitions": [],
            "keyframes": [],
            "compositions": []
          }}
        }}"##,
        color.config, color.working_space, color.display, color.view, color.hdr_view
    );
    let project = Project::parse(&json).expect("project");

    // 100-nit BT.2020 PQ reference white (~0.508078 code).
    let pq_100 = 0.508_078_4f32;
    let texels: Vec<f32> = (0..32 * 32)
        .flat_map(|_| [pq_100, pq_100, pq_100, 1.0])
        .collect();
    let bytes: Vec<u8> = texels.iter().flat_map(|v| v.to_le_bytes()).collect();
    let pq_tex = gpu.device.create_texture_with_data(
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some("pq-100-nit"),
            size: wgpu::Extent3d {
                width: 32,
                height: 32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &bytes,
    );
    let pq_pic = std::rc::Rc::new(Picture::from_view(pq_tex.create_view(&Default::default())));
    let frames = move |_enc: &mut wgpu::CommandEncoder, _layer: &str, _media: &str, _sec: f64| {
        Ok(Some(VideoFrame {
            picture: std::rc::Rc::clone(&pq_pic),
            texture: None,
            size: (32, 32),
            offline: false,
            signal: Signal::Pq,
        }))
    };
    let video_kit = VideoKit {
        frames: &frames,
        frame_from_path: None,
        original_path: None,
        resolved_path: None,
        stages: None,
        queue: Some(&gpu.queue),
        retime: None,
        require_providers: false,
    };

    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float32);
    let effects = Effects::new(
        &gpu.device,
        format,
        editor_core::project::WorkingFormat::Float32,
    )
    .expect("effects");
    let fx_kit = effects.kit();
    let pictures = |_id: &str| -> Option<(&Picture, (u32, u32))> { None };
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &pictures,
        place: &place,
        text: None,
        lottie: None,
        transitions: None,
        effects: Some(&fx_kit),
        pin: None,
        video: Some(&video_kit),
        media_paths: None,
        node_cache: None,
        svg_cache: None,
        color: Some(&kit),
    };

    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("hdr look output"),
        size: wgpu::Extent3d {
            width: 32,
            height: 32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let placed = drawer.layers(&mut encoder, 0).expect("layers");
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut encoder, &target, &resolved, OutputTarget::Sdr)
        .expect("composite");
    let got_px = readback(&gpu, &target, encoder);
    let got = got_px[(16 * 32 + 16) * 4];

    // CPU reference: compare post-input-transform SDR-domain look vs buggy raw-PQ look.
    let cfg = Config::load(&ConfigSource::parse(STUDIO_CONFIG).unwrap()).unwrap();
    let pq_to_work = cfg.processor(PQ_DISPLAY, &color.working_space).unwrap();
    let work_to_sdr = cfg
        .display_view(&color.working_space, &color.display, &color.view)
        .unwrap();
    let sdr_to_work = cfg
        .processor("sRGB - Display", &color.working_space)
        .unwrap();
    let apply_cube_1d = |v: f32| {
        if v <= 0.5 {
            0.5 * v
        } else {
            0.25 + 1.5 * (v - 0.5)
        }
    };

    // Expected order: PQ -> working -> SDR view -> .cube -> working -> SDR view
    let mut expected = [[pq_100; 3]];
    pq_to_work.apply(&mut expected).unwrap();
    work_to_sdr.apply(&mut expected).unwrap();
    expected[0] = expected[0].map(apply_cube_1d);
    sdr_to_work.apply(&mut expected).unwrap();
    work_to_sdr.apply(&mut expected).unwrap();
    let expected_u8 = (expected[0][0].clamp(0.0, 1.0) * 255.0).round() as i32;

    // Buggy order: .cube on raw PQ -> PQ -> working -> SDR view
    let mut buggy = [[apply_cube_1d(pq_100); 3]];
    pq_to_work.apply(&mut buggy).unwrap();
    work_to_sdr.apply(&mut buggy).unwrap();
    let buggy_u8 = (buggy[0][0].clamp(0.0, 1.0) * 255.0).round() as i32;

    assert!(
        (i32::from(got) - expected_u8).abs() <= 4,
        "HDR clip look must run after input transform in SDR domain: got {got}, expected ~{expected_u8} (buggy raw-PQ would be ~{buggy_u8})"
    );
    assert!(
        (i32::from(got) - buggy_u8).abs() > 60,
        "output {got} is too close to buggy raw-PQ order {buggy_u8}"
    );
}

#[test]
fn color_managed_still_keeps_mip_chain_and_reuses_compositor_cache() {
    use editor_core::project::ColorManagement;
    use editor_engine::color_kit::{ColorKit, OutputTarget};
    use editor_engine::scene::Source;

    let gpu = Gpu::new(true).expect("GPU");
    let color = ColorManagement::aces();
    let kit = ColorKit::new(&gpu.device, &color).expect("color kit");

    // 64x64 high-contrast checkerboard scaled down to 8x8 on a 64x64 canvas.
    let (sw, sh) = (64u32, 64u32);
    let mut rgba = Vec::with_capacity((sw * sh * 4) as usize);
    for y in 0..sh {
        for x in 0..sw {
            let v = if (x + y) % 2 == 0 { 255u8 } else { 0u8 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let still = Picture::upload(&gpu.device, &gpu.queue, &rgba, (sw, sh));

    let json = format!(
        r##"{{
          "schemaVersion": "2.1",
          "metadata": {{
            "width": 64,
            "height": 64,
            "fps": 30,
            "workingFormat": "float32",
            "backgroundColor": "#000000",
            "colorManagement": {{
              "config": "{}",
              "workingSpace": "{}",
              "display": "{}",
              "view": "{}",
              "hdrView": "{}"
            }}
          }},
          "timeline": {{
            "tracks": [{{"id": "t1", "name": "V1", "kind": "video", "order": 0, "items": []}}],
            "items": [{{
              "id": "img1",
              "type": "image",
              "trackId": "t1",
              "mediaId": "checker",
              "from": 0,
              "durationInFrames": 30,
              "transform": {{"x": 0, "y": 0, "width": 8, "height": 8, "rotation": 0, "opacity": 1}}
            }}],
            "transitions": [],
            "keyframes": [],
            "compositions": []
          }}
        }}"##,
        color.config, color.working_space, color.display, color.view, color.hdr_view
    );
    let project = Project::parse(&json).expect("project");

    let format = wgpu::TextureFormat::Rgba16Float;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float32);
    let pictures = |id: &str| (id == "checker").then_some((&still, (sw, sh)));
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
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
        svg_cache: None,
        color: Some(&kit),
    };

    assert_eq!(compositor.converted_still_cache_len(), 0);
    let mut encoder0 = gpu.device.create_command_encoder(&Default::default());
    let placed0 = drawer.layers(&mut encoder0, 0).expect("frame 0");
    assert_eq!(placed0.len(), 1);
    let (pic0_id, pic0_mips) = match &placed0[0].source {
        Source::Drawn(p) => (p.id(), p.mip_level_count()),
        _ => panic!("expected Source::Drawn for colour-managed still"),
    };
    assert!(
        pic0_mips > 1,
        "colour-managed converted still must keep mip chain, got {pic0_mips}"
    );
    assert_eq!(pic0_mips, 7);
    assert_eq!(compositor.converted_still_cache_len(), 1);

    // Composite frame 0 to verify downsampled mip level averages the checkerboard without aliasing.
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("still mip output"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let resolved0 = drawer.resolve(&placed0).expect("resolve 0");
    drawer
        .composite_frame(&mut encoder0, &target, &resolved0, OutputTarget::Sdr)
        .expect("composite 0");
    let px = readback(&gpu, &target, encoder0);
    let center = px[(32 * 64 + 32) * 4];
    let neighbor = px[(32 * 64 + 33) * 4];
    assert!(
        center > 80 && center < 230 && center.abs_diff(neighbor) <= 2,
        "scaled-down colour-managed still should sample averaged mip grey uniformly, got center={center}, neighbor={neighbor}"
    );

    // Frame 1 must reuse the exact cached converted still (same Picture id, no new cache entry).
    let mut encoder1 = gpu.device.create_command_encoder(&Default::default());
    let placed1 = drawer.layers(&mut encoder1, 1).expect("frame 1");
    gpu.queue.submit([encoder1.finish()]);
    let (pic1_id, pic1_mips) = match &placed1[0].source {
        Source::Drawn(p) => (p.id(), p.mip_level_count()),
        _ => panic!("expected Source::Drawn on frame 1"),
    };
    assert_eq!(pic1_id, pic0_id, "converted still cache must be reused");
    assert_eq!(pic1_mips, pic0_mips);
    assert_eq!(compositor.converted_still_cache_len(), 1);
}
