#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

//! Regression tests for Finding 17:
//! Crop with `softness > 0` on a rotated 2D `shape` or `text` layer must feather
//! ONLY the cropped side(s), leaving uncropped edges identical to a hard crop.

mod support;

use editor_core::compose::text_style_at;
use editor_core::project::{Project, SCHEMA_VERSION};
use editor_engine::color_kit::OutputTarget;
use editor_engine::scene::{FrameDrawer, TextKit, place, place_text};
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::text::TextPainter;
use editor_gpu::working::WorkingFormat;
use editor_types::text::TextPaint;
use serde_json::json;
use std::cell::RefCell;
use support::{INTER_BOLD, closed_book};

const W: u32 = 320;
const H: u32 = 180;

fn render_2d(gpu: &Gpu, project: &Project) -> Vec<u8> {
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let compositor = Compositor::new(&gpu.device, format, WorkingFormat::Float16);
    let book = closed_book(&[INTER_BOLD]);
    let text_painter = RefCell::new(TextPainter::new(&gpu.device, format));
    let no_retouch = |_: &mut TextPaint| {};
    let text_kit = TextKit {
        queue: &gpu.queue,
        fonts: &book,
        painter: &text_painter,
        place: &place_text,
        retouch: &no_retouch,
        animate: &text_style_at,
    };
    let empty = |_: &str| None;
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project,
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
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("rotated-crop-target"),
        size: wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    let placed = drawer.layers(&mut enc, 0).expect("layers");
    let resolved = drawer.resolve(&placed).expect("resolve");
    drawer
        .composite_frame(&mut enc, &target, &resolved, OutputTarget::Sdr)
        .expect("composite");
    let row = (W * 4).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rotated-crop-readback"),
        size: u64::from(row * H),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(H),
            },
        },
        target.size(),
    );
    gpu.queue.submit([enc.finish()]);
    text_painter.borrow_mut().after_submit();
    let sl = buf.slice(..);
    sl.map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = sl.get_mapped_range().unwrap();
    let mut out = vec![0u8; (W * H * 4) as usize];
    for y in 0..H as usize {
        let src = &mapped[y * row as usize..y * row as usize + (W * 4) as usize];
        out[y * (W * 4) as usize..(y + 1) * (W * 4) as usize].copy_from_slice(src);
    }
    out
}

/// Rotates local point `(lx, ly)` around canvas center `(W/2, H/2)` by `deg` degrees clockwise.
fn rot_canvas(lx: f64, ly: f64, deg: f64) -> (u32, u32) {
    let rad = deg.to_radians();
    let cx = f64::from(W) * 0.5 + lx * rad.cos() - ly * rad.sin();
    let cy = f64::from(H) * 0.5 + lx * rad.sin() + ly * rad.cos();
    (cx.round() as u32, cy.round() as u32)
}

fn px(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

#[test]
fn rotated_2d_shape_crop_softness_only_feathers_cropped_side() {
    let gpu = Gpu::new(true).expect("GPU");
    let angle = 25.0_f64;

    let make = |softness: f64| -> Project {
        Project::parse(
            &json!({
                "schemaVersion": SCHEMA_VERSION,
                "id": "rot-shape",
                "name": "rot-shape",
                "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#000000" },
                "media": {},
                "timeline": {
                    "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                    "items": [{
                        "id": "s0", "type": "shape", "trackId": "t0",
                        "from": 0, "durationInFrames": 10,
                        "shapeType": "rectangle", "fillColor": "#ff0000",
                        "transform": { "x": 0, "y": 0, "width": 160, "height": 80, "rotation": angle },
                        "crop": { "left": 0.3, "softness": softness }
                    }],
                    "transitions": [], "keyframes": [], "compositions": []
                }
            })
            .to_string(),
        )
        .unwrap()
    };

    let hard = render_2d(&gpu, &make(0.0));
    let soft = render_2d(&gpu, &make(0.15));

    // Shape local bounds: x in [-80, +80], y in [-40, +40]; left crop at x = -80 + 48 = -32.
    // Uncropped edges: right (x = +78, y = 0), top (x = +35, y = -38), bottom (x = +35, y = +38).
    // With softness ONLY on the cropped left side, all three uncropped edges must remain
    // razor-sharp full red matching the hard-cropped render!
    for (edge, lx, ly) in [
        ("right", 78.0, 0.0),
        ("top", 35.0, -38.0),
        ("bottom", 35.0, 38.0),
    ] {
        let (x, y) = rot_canvas(lx, ly, angle);
        let h_px = px(&hard, x, y);
        let s_px = px(&soft, x, y);
        let diff = (0..3).map(|c| h_px[c].abs_diff(s_px[c])).max().unwrap_or(0);
        assert!(
            h_px[0] > 240 && diff <= 2,
            "rotated shape uncropped `{edge}` edge at ({x},{y}) must not be feathered by left crop softness (hard={h_px:?}, soft={s_px:?}, diff={diff})"
        );
    }

    // Confirm the cropped LEFT edge (around local x = -32..-44) genuinely has soft intermediate falloff.
    let mut feathered_samples = 0usize;
    for step in -46..=-24 {
        let (x, y) = rot_canvas(f64::from(step), 0.0, angle);
        let r = px(&soft, x, y)[0];
        if (25..=230).contains(&r) {
            feathered_samples += 1;
        }
    }
    assert!(
        feathered_samples >= 4,
        "rotated shape cropped left edge must have soft feather gradient (found {feathered_samples} mid-tone samples)"
    );
}

#[test]
fn rotated_2d_text_crop_softness_only_feathers_cropped_side() {
    let gpu = Gpu::new(true).expect("GPU");
    let angle = 25.0_f64;

    let make = |softness: f64| -> Project {
        Project::parse(
            &json!({
                "schemaVersion": SCHEMA_VERSION,
                "id": "rot-text",
                "name": "rot-text",
                "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#000000" },
                "media": {},
                "timeline": {
                    "tracks": [{ "id": "t0", "kind": "video", "order": 0, "visible": true, "items": [] }],
                    "items": [{
                        "id": "tx0", "type": "text", "trackId": "t0",
                        "from": 0, "durationInFrames": 10,
                        "text": "MMMMMM",
                        "fontFamily": "Inter", "fontWeight": 700, "fontSize": 48,
                        "color": "#ffffff",
                        "transform": { "x": 0, "y": 0, "width": 240, "height": 70, "rotation": angle },
                        "crop": { "left": 0.3, "softness": softness }
                    }],
                    "transitions": [], "keyframes": [], "compositions": []
                }
            })
            .to_string(),
        )
        .unwrap()
    };

    let hard = render_2d(&gpu, &make(0.0));
    let soft = render_2d(&gpu, &make(0.15));

    // Scan the uncropped right third of the rotated text box (local x in [50, 120], y in [-35, 35]):
    // well clear of the left crop edge (local x = -48), touching the uncropped right, top, and bottom edges.
    let mut max_uncropped_diff = 0u8;
    let mut bright_glyph_px = 0usize;
    for ly in -35..=35 {
        for lx in 50..=120 {
            let (x, y) = rot_canvas(f64::from(lx), f64::from(ly), angle);
            if x >= W || y >= H {
                continue;
            }
            let h_px = px(&hard, x, y);
            let s_px = px(&soft, x, y);
            if h_px[0] > 200 {
                bright_glyph_px += 1;
            }
            let d = (0..3).map(|c| h_px[c].abs_diff(s_px[c])).max().unwrap_or(0);
            max_uncropped_diff = max_uncropped_diff.max(d);
        }
    }
    assert!(
        bright_glyph_px >= 50,
        "sanity check: expected visible glyphs on right third of rotated text (got {bright_glyph_px})"
    );
    assert!(
        max_uncropped_diff <= 2,
        "rotated text uncropped right/top/bottom edges must match hard crop (max_diff={max_uncropped_diff})"
    );
}
