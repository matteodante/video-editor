use super::*;
use crate::device::Gpu;
use editor_types::compose::{MaskCoverage, MaskShape};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn bounds_depths_and_caches_static_pictures_with_gaussian_shadows() {
    let gpu = Gpu::new(true).expect("GPU");
    let errors = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&errors);
    gpu.device.on_uncaptured_error(Arc::new(move |e| {
        eprintln!("wgpu error: {e}");
        count.fetch_add(1, Ordering::Relaxed);
    }));
    let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
    let paint = TextPaint {
        draws: vec![
            TextDraw {
                shape: TextShape::Rect {
                    rect: [12.0, 12.0, 48.0, 32.0],
                    radius: 6.0,
                },
                color: [0.0, 0.0, 0.0, 0.6],
                shadow: Some(Shadow {
                    blur: 6.0,
                    offset: [1.5, -2.25],
                }),
            },
            TextDraw {
                shape: TextShape::Rect {
                    rect: [12.0, 12.0, 48.0, 32.0],
                    radius: 6.0,
                },
                color: [1.0, 0.5, 0.25, 1.0],
                shadow: None,
            },
        ],
    };

    for i in 0..15u32 {
        let w = 100 + i * 70;
        let h = 100 + i * 70;
        let _ = painter
            .paint(&gpu.device, &gpu.queue, &paint, (w, h))
            .expect("paint");
    }
    assert!(
        painter.depths.len() <= MAX_DEPTHS,
        "depth buffers should be bounded to {MAX_DEPTHS}, got {}",
        painter.depths.len()
    );

    // Freeing one texture frees its pooled bytes; evicting a cached entry before the caller's
    // encoder submits must never alias with a later render of the same dimensions.
    let before_entries = painter.cache.len();
    let before_bytes = painter.cache_bytes;
    let _ = painter
        .paint(&gpu.device, &gpu.queue, &paint, (100, 100))
        .expect("cached hit");
    assert_eq!(painter.cache.len(), before_entries);
    assert_eq!(painter.cache_bytes, before_bytes);
    painter.clear_cache();
    assert_eq!(painter.cache.len(), 0);
    assert_eq!(painter.cache_bytes, 0);

    let rect_only = MaskSet {
        count: 1,
        masks: {
            let mut m = [MaskShape::default(); editor_types::compose::MAX_MASKS];
            m[0] = MaskShape {
                coverage: MaskCoverage::Rect,
                rect: [10.0, 10.0, 90.0, 90.0],
                ..Default::default()
            };
            m
        },
        segments: Vec::new(),
    };
    assert!(
        painter
            .rasterize_masks(&gpu.device, &gpu.queue, &rect_only, (128, 128))
            .expect("analytic")
            .is_none()
    );
    let star_mask = MaskSet {
        count: 1,
        masks: {
            let mut m = [MaskShape::default(); editor_types::compose::MAX_MASKS];
            m[0] = MaskShape {
                coverage: MaskCoverage::FillOutline,
                rect: [20.0, 20.0, 100.0, 100.0],
                outline: [0, 3],
                invert: false,
                opacity: 0.85,
                feather: 3.0,
                ..Default::default()
            };
            m
        },
        segments: vec![
            [60.0, 20.0, 100.0, 100.0],
            [100.0, 100.0, 20.0, 100.0],
            [20.0, 100.0, 60.0, 20.0],
        ],
    };
    let star_pic = painter
        .rasterize_masks(&gpu.device, &gpu.queue, &star_mask, (128, 128))
        .expect("polygon feathered mask")
        .expect("some pic");
    let read_r = |pic: &Picture, x: u32, y: u32| read_coverage(&gpu, pic, x, y);
    let outside_r = read_r(&star_pic, 0, 0);
    let inside_r = read_r(&star_pic, 60, 70);
    assert!(
        outside_r < 0.05 && inside_r > 0.7,
        "expected star mask outside~0 and inside~0.85, got outside={outside_r}, inside={inside_r}"
    );

    let inv_mask = MaskSet {
        count: 1,
        masks: {
            let mut m = [MaskShape {
                coverage: MaskCoverage::Outline,
                rect: [20.0, 20.0, 100.0, 100.0],
                outline: [0, 3],
                invert: true,
                opacity: 0.9,
                feather: 3.0,
                ..Default::default()
            }; editor_types::compose::MAX_MASKS];
            m[1..].fill(MaskShape::default());
            m
        },
        segments: star_mask.segments.clone(),
    };
    let inv_pic = painter
        .rasterize_masks(&gpu.device, &gpu.queue, &inv_mask, (128, 128))
        .expect("inverted feathered mask")
        .expect("some pic");
    let inv_out = read_r(&inv_pic, 0, 0);
    let inv_in = read_r(&inv_pic, 60, 70);
    assert!(
        inv_out > 0.7 && inv_in < 0.1,
        "expected inverted star mask outside~0.9 and inside<0.1, got outside={inv_out}, inside={inv_in}"
    );
    assert_eq!(painter.cache.len(), 2);
    assert!(
        painter
            .rasterize_masks(&gpu.device, &gpu.queue, &star_mask, (128, 128))
            .expect("cached mask hit")
            .is_some()
    );
    assert_eq!(painter.cache.len(), 2);
    painter.clear_cache();
    assert_eq!(errors.load(Ordering::Relaxed), 0);
}

/// One texel of a mask coverage picture (`R16Float`, as the mask raster draws it).
fn read_coverage(gpu: &Gpu, pic: &Picture, x: u32, y: u32) -> f32 {
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("coverage readback"),
        size: 256,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: pic.level(0).texture(),
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(1),
            },
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    let s = buf.slice(..4);
    s.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let bytes = s.get_mapped_range().expect("range").to_vec();
    assert_eq!(
        pic.level(0).texture().format(),
        wgpu::TextureFormat::R16Float
    );
    let h = u16::from_le_bytes([bytes[0], bytes[1]]);
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let frac = f32::from(h & 0x3ff);
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

fn read_rgba8(gpu: &Gpu, pic: &Picture, x: u32, y: u32) -> [u8; 4] {
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("rgba8 readback"),
        size: 256,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: pic.level(0).texture(),
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(1),
            },
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    let s = buf.slice(..4);
    s.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let bytes = s.get_mapped_range().expect("range").to_vec();
    [bytes[0], bytes[1], bytes[2], bytes[3]]
}

#[test]
fn text2_shadow_batch_no_double_blend_on_overlapping_uniform_alpha() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);
    let shadow = Shadow {
        blur: 0.0,
        offset: [0.0, 0.0],
    };
    let rect = TextShape::Rect {
        rect: [16.0, 16.0, 32.0, 32.0],
        radius: 0.0,
    };
    // Two overlapping shadow shapes with uniform alpha 0.5 (e.g. stroke shadow + fill shadow)
    let paint = TextPaint {
        draws: vec![
            TextDraw {
                shape: rect.clone(),
                color: [0.0, 0.0, 0.0, 0.5],
                shadow: Some(shadow),
            },
            TextDraw {
                shape: rect,
                color: [0.0, 0.0, 0.0, 0.5],
                shadow: Some(shadow),
            },
        ],
    };
    let pic = painter
        .paint(&gpu.device, &gpu.queue, &paint, (64, 64))
        .expect("paint");
    let rgba = read_rgba8(&gpu, &pic, 32, 32);
    let alpha = f32::from(rgba[3]) / 255.0;
    assert!(
        (alpha - 0.5).abs() < 0.04,
        "overlapping uniform-alpha shadows must not double-blend (~0.5, not ~0.75), got {alpha} ({rgba:?})"
    );

    // Bold shadow (fill + stroke inside fill_shape) with non-uniform batch alpha must not double-blend
    let square = vec![
        PathVerb::Move([16.0, 16.0]),
        PathVerb::Line([48.0, 16.0]),
        PathVerb::Line([48.0, 48.0]),
        PathVerb::Line([16.0, 48.0]),
        PathVerb::Close,
    ];
    let other = vec![
        PathVerb::Move([2.0, 2.0]),
        PathVerb::Line([8.0, 2.0]),
        PathVerb::Line([8.0, 8.0]),
        PathVerb::Line([2.0, 8.0]),
        PathVerb::Close,
    ];
    let bold_paint = TextPaint {
        draws: vec![
            TextDraw {
                shape: TextShape::Bold {
                    path: square,
                    width: 4.0,
                },
                color: [0.0, 0.0, 0.0, 0.5],
                shadow: Some(shadow),
            },
            TextDraw {
                shape: TextShape::Fill(other),
                color: [0.0, 0.0, 0.0, 0.8],
                shadow: Some(shadow),
            },
        ],
    };
    let bold_pic = painter
        .paint(&gpu.device, &gpu.queue, &bold_paint, (64, 64))
        .expect("bold shadow paint");
    let edge_rgba = read_rgba8(&gpu, &bold_pic, 16, 32);
    let edge_alpha = f32::from(edge_rgba[3]) / 255.0;
    assert!(
        (edge_alpha - 0.5).abs() < 0.05,
        "Bold shadow stroke+fill overlap must not double-blend (~0.5), got {edge_alpha} ({edge_rgba:?})"
    );
}

#[test]
fn xform5_feathered_mask_reaching_canvas_borders_stays_opaque() {
    let gpu = Gpu::new(true).expect("GPU");
    let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba16Float);
    // Half-canvas rect [0, 0, 64, 128] touching left, top, and bottom borders with feather=10
    let left_half = MaskSet {
        count: 1,
        masks: {
            let mut m = [MaskShape::default(); editor_types::compose::MAX_MASKS];
            m[0] = MaskShape {
                coverage: MaskCoverage::FillRect,
                rect: [0.0, 0.0, 64.0, 128.0],
                outline: [0, 0],
                invert: false,
                opacity: 1.0,
                feather: 10.0,
                ..Default::default()
            };
            m
        },
        segments: Vec::new(),
    };
    let pic = painter
        .rasterize_masks(&gpu.device, &gpu.queue, &left_half, (128, 128))
        .expect("left half feathered mask")
        .expect("some pic");
    let corner = read_coverage(&gpu, &pic, 0, 0);
    let left_mid = read_coverage(&gpu, &pic, 0, 64);
    let seam = read_coverage(&gpu, &pic, 64, 64);
    let right_mid = read_coverage(&gpu, &pic, 127, 64);
    assert!(
        corner > 0.98 && left_mid > 0.98,
        "mask reaching canvas borders must stay ~1.0 (not fade inward), got corner={corner}, left_mid={left_mid}"
    );
    assert!(
        (0.35..=0.65).contains(&seam) && right_mid < 0.02,
        "interior seam should feather (~0.5) and right border ~0.0, got seam={seam}, right_mid={right_mid}"
    );

    // Non-64-aligned canvas (100x100) with oversized mask extending past all 4 borders
    let full_100 = MaskSet {
        count: 1,
        masks: {
            let mut m = [MaskShape::default(); editor_types::compose::MAX_MASKS];
            m[0] = MaskShape {
                coverage: MaskCoverage::FillRect,
                rect: [-40.0, -40.0, 140.0, 140.0],
                outline: [0, 0],
                invert: false,
                opacity: 1.0,
                feather: 10.0,
                ..Default::default()
            };
            m
        },
        segments: Vec::new(),
    };
    let pic100 = painter
        .rasterize_masks(&gpu.device, &gpu.queue, &full_100, (100, 100))
        .expect("oversized feathered mask")
        .expect("some pic");
    for (x, y) in [(0, 0), (99, 0), (0, 99), (99, 99), (50, 50)] {
        let v = read_coverage(&gpu, &pic100, x, y);
        assert!(
            v > 0.98,
            "oversized feathered mask on 100x100 canvas must stay ~1.0 at ({x}, {y}), got {v}"
        );
    }
}
