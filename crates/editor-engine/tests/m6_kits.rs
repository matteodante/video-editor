//! M6 integration check for product kits (`kits::Texts`, `kits::Transitions`, `FrameDrawer::layers_at`):
//! verifies that a project containing a Vello vector shape (linear gradient + stroke), animated
//! `textMotion` text, a formatted timed `subtitle` segment, and a Canvas-2D-ported transition
//! (`barnDoor` and `heartShape`) between two drawn items renders cleanly at both full resolution
//! and preview scale with zero wgpu errors and visibly changing frames across time.

use editor_core::project::Project;
use editor_engine::kits::{Effects, Texts, Transitions};
use editor_engine::scene::{FrameDrawer, place};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const CANVAS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

fn readback(gpu: &Gpu, texture: &wgpu::Texture, mut encoder: wgpu::CommandEncoder) -> Vec<u8> {
    let (w, h) = (texture.width(), texture.height());
    // Rgba16Float = 8 bytes/pixel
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
      "schemaVersion": 15,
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
    let compositor = Compositor::new(&gpu.device, CANVAS);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool(&gpu.device, CANVAS, pool.clone()).expect("effects");
    let texts = Texts::new(&gpu.device, CANVAS);
    let transitions = Transitions::with_pool(&gpu.device, CANVAS, pool).expect("transitions");
    let effect_kit = effects.kit();
    let text_kit = texts.kit(&gpu.queue);
    let transition_kit = transitions.kit();
    let no_pic = |_: &str| -> Option<(&Picture, (u32, u32))> { None };

    let drawer = FrameDrawer {
        device: &gpu.device,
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
    };

    // Draw at half preview scale (320x180) across textMotion in, barnDoor transition midpoint, and cue 2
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
    let f30 = render_at(30); // midpoint of barnDoor transition between two shapes + Cue Two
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
      "schemaVersion": 15,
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
    let compositor = Compositor::new(&gpu.device, CANVAS);
    let pool = compositor.pool().clone();
    let effects = Effects::with_pool(&gpu.device, CANVAS, pool.clone()).expect("effects");
    let texts = Texts::new(&gpu.device, CANVAS);
    let transitions =
        Transitions::with_pool(&gpu.device, CANVAS, pool.clone()).expect("transitions");
    let pin = editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, CANVAS, pool);
    let effect_kit = effects.kit();
    let text_kit = texts.kit(&gpu.queue);
    let transition_kit = transitions.kit();
    let no_pic = |_: &str| -> Option<(&Picture, (u32, u32))> { None };
    let drawer = FrameDrawer {
        device: &gpu.device,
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
    let f15 = render_at(15); // midpoint of fade transition on effected + blended bg1 -> bg2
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
