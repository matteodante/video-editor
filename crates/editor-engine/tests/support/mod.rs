//! What the engine's text tests share: font books closed over the fonts in `crates/editor-text/tests/fonts/` (no
//! system font, so a result is the same on every machine), text laid out and painted as a text layer draws it, the
//! paint rendered by the GPU text painter and read back, and golden images compared as `visual_golden.rs` compares
//! them. Each test binary uses part of it.
#![allow(dead_code)]

use editor_core::compose::TextFrame;
use editor_core::text::{Font, HAlign, Span, TextStyle, VAlign, layout};
use editor_engine::fonts::BundledFontBook;
use editor_engine::text::{Drawn, Faces, FontBook, face_for, paint};
use editor_gpu::device::Gpu;
use editor_gpu::text::TextPainter;
use editor_types::compose::{LayerPlacement, MaskSet};
use editor_types::text::{TextDraw, TextPaint, TextShape};
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

pub const INTER: &str = "inter-latin-400.ttf";
pub const INTER_BOLD: &str = "inter-latin-700.ttf";
pub const INTER_VARIABLE: &str = "inter-variable-latin.ttf";
pub const ARABIC: &str = "noto-sans-arabic-400.ttf";
pub const CJK: &str = "noto-sans-cjk-400.ttf";
pub const EMOJI: &str = "noto-color-emoji-colrv1.ttf";
pub const SBIX: &str = "test-bitmap-sbix.ttf";
pub const CBDT: &str = "test-bitmap-cbdt.ttf";

pub fn fixture_font(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../editor-text/tests/fonts")
        .join(name)
}

/// A book of exactly these fixture fonts, as if they were the system's.
pub fn closed_book(names: &[&str]) -> BundledFontBook {
    let files: Vec<PathBuf> = names.iter().map(|n| fixture_font(n)).collect();
    for file in &files {
        assert!(file.is_file(), "missing fixture font {}", file.display());
    }
    BundledFontBook::from_files(None, &files)
}

/// The fontsource packages the desktop app bundles, as installed in the tree.
pub fn fontsource_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../desktop/node_modules/@fontsource");
    assert!(
        root.join("inter").join("files").is_dir(),
        "no fontsource packages at {}",
        root.display()
    );
    root
}

pub fn font(family: &str, size: f64, weight: u16) -> Font {
    Font {
        family: family.into(),
        size,
        weight,
        italic: false,
    }
}

/// One span of `text` in `font`, left and top aligned.
pub fn style(text: &str, font: Font, color: [u8; 3]) -> TextStyle {
    TextStyle {
        text: text.into(),
        font_size: font.size,
        font_family: font.family.clone(),
        font_weight: font.weight,
        color,
        letter_spacing: 0.0,
        line_height: 1.25,
        align: HAlign::Left,
        vertical: VAlign::Top,
        padding: 0.0,
        background: None,
        background_radius: 0.0,
        underline: false,
        stroke: None,
        shadow: None,
        spans: vec![Span {
            text: text.into(),
            font,
            letter_spacing: 0.0,
            color,
            underline: false,
            own_size: false,
        }],
        inline: false,
        preset: false,
        preset_id: None,
        motion: None,
        animators: Vec::new(),
        path: None,
        text_role: None,
        caption_source: None,
    }
}

/// `style` laid out in a box of `box_size` at `origin`, at `relative_frame` of a 90-frame clip.
pub fn frame(
    style: &TextStyle,
    box_size: (f64, f64),
    origin: (f64, f64),
    relative_frame: f64,
    faces: &dyn Fn(&Font) -> Option<Drawn>,
) -> TextFrame {
    let measurer = Faces { by_font: faces };
    TextFrame {
        layout: layout(style, box_size.0, box_size.1, &measurer),
        origin,
        opacity: 1.0,
        placement: LayerPlacement {
            to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            media: [0.0, 0.0, box_size.0 as f32, box_size.1 as f32],
            viewport: [0.0, 0.0, box_size.0 as f32, box_size.1 as f32],
            opacity: 1.0,
            blend_mode: 0,
            rounded: None,
            mip_level: 0,
            feather: [0.0; 4],
            masks: MaskSet::default(),
        },
        turn: None,
        box_size,
        relative_frame,
        duration_in_frames: 90.0,
        fps: 30.0,
    }
}

/// `style` laid out and painted with `book`'s faces, as a text layer draws it.
pub fn paint_with(
    book: &dyn FontBook,
    style: &TextStyle,
    box_size: (f64, f64),
    origin: (f64, f64),
    relative_frame: f64,
) -> (TextFrame, TextPaint) {
    let faces = |f: &Font| face_for(book, f).ok();
    let laid = frame(style, box_size, origin, relative_frame, &faces);
    let painted = paint(&laid, style, &faces).expect("paint");
    (laid, painted)
}

/// `paints` drawn in order over an opaque `background` by the GPU text painter (8-bit RGBA), read back.
pub fn render(paints: &[TextPaint], (width, height): (u32, u32), background: [u8; 3]) -> Vec<u8> {
    let gpu = Gpu::new(true).expect("GPU");
    let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);
    let [r, g, b] = background.map(|v| f32::from(v) / 255.0);
    let mut draws = vec![TextDraw {
        shape: TextShape::Rect {
            rect: [0.0, 0.0, width as f32, height as f32],
            radius: 0.0,
        },
        color: [r, g, b, 1.0],
        shadow: None,
    }];
    for p in paints {
        draws.extend(p.draws.iter().cloned());
    }
    let picture = painter
        .paint(
            &gpu.device,
            &gpu.queue,
            &TextPaint { draws },
            (width, height),
        )
        .expect("paint on the GPU");
    let row = (width * 4).div_ceil(256) * 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("text golden readback"),
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: picture.level(0).texture(),
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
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
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let data = slice.get_mapped_range().expect("range").to_vec();
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let at = (y * row) as usize;
        rgba.extend_from_slice(&data[at..at + (width * 4) as usize]);
    }
    rgba
}

pub fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

fn goldens_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

fn save_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create golden dir");
    }
    let file = File::create(path).expect("create png");
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(rgba).expect("png data");
}

fn load_rgba_png(path: &Path) -> (u32, u32, Vec<u8>) {
    let file = File::open(path).unwrap_or_else(|e| panic!("open golden {}: {e}", path.display()));
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::ALPHA);
    let mut reader = decoder.read_info().expect("read png info");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("buffer size")];
    let info = reader.next_frame(&mut buf).expect("decode png frame");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn luma(px: &[u8]) -> f64 {
    0.2126 * f64::from(px[0]) + 0.7152 * f64::from(px[1]) + 0.0722 * f64::from(px[2])
}

/// Block-wise 8x8 luminance SSIM, mean absolute RGBA channel delta (0..255) and max channel delta.
fn compare_rgba(width: u32, height: u32, actual: &[u8], expected: &[u8]) -> (f64, f64, u8) {
    assert_eq!(actual.len(), expected.len());
    let mut abs_sum = 0u64;
    let mut max_delta = 0u8;
    for (&a, &b) in actual.iter().zip(expected.iter()) {
        let d = a.abs_diff(b);
        abs_sum += u64::from(d);
        max_delta = max_delta.max(d);
    }
    let mean_abs_delta = abs_sum as f64 / actual.len() as f64;

    const C1: f64 = (0.01 * 255.0) * (0.01 * 255.0);
    const C2: f64 = (0.03 * 255.0) * (0.03 * 255.0);
    let w = width as usize;
    let h = height as usize;
    let (bx_count, by_count) = (w / 8, h / 8);
    let blocks = (bx_count * by_count).max(1) as f64;
    let mut ssim_sum = 0.0;
    for by in 0..by_count {
        for bx in 0..bx_count {
            let (mut sum_a, mut sum_b, mut sum_aa, mut sum_bb, mut sum_ab) =
                (0.0, 0.0, 0.0, 0.0, 0.0);
            for dy in 0..8 {
                for dx in 0..8 {
                    let off = ((by * 8 + dy) * w + (bx * 8 + dx)) * 4;
                    let la = luma(&actual[off..off + 4]);
                    let lb = luma(&expected[off..off + 4]);
                    sum_a += la;
                    sum_b += lb;
                    sum_aa += la * la;
                    sum_bb += lb * lb;
                    sum_ab += la * lb;
                }
            }
            let n = 64.0;
            let (mu_a, mu_b) = (sum_a / n, sum_b / n);
            let var_a = (sum_aa / n - mu_a * mu_a).max(0.0);
            let var_b = (sum_bb / n - mu_b * mu_b).max(0.0);
            let cov = sum_ab / n - mu_a * mu_b;
            let num = (2.0 * mu_a * mu_b + C1) * (2.0 * cov + C2);
            let den = (mu_a * mu_a + mu_b * mu_b + C1) * (var_a + var_b + C2);
            ssim_sum += num / den.max(1e-9);
        }
    }
    (ssim_sum / blocks, mean_abs_delta, max_delta)
}

fn assert_non_uniform_image(name: &str, rgba: &[u8]) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for px in rgba.as_chunks::<4>().0 {
        let y = luma(px);
        lo = lo.min(y);
        hi = hi.max(y);
    }
    assert!(
        hi - lo >= 20.0,
        "golden scene `{name}` rendered almost uniform (luma range {lo:.1}..{hi:.1})"
    );
}

/// Compares `actual` with `tests/goldens/<name>.png` (or writes it under `UPDATE_GOLDENS=1`); on a mismatch writes
/// the actual image and an amplified difference to the temp folder.
pub fn assert_golden(name: &str, w: u32, h: u32, actual: &[u8], min_ssim: f64, max_mean_abs: f64) {
    assert_non_uniform_image(name, actual);
    let golden_path = goldens_dir().join(format!("{name}.png"));
    if std::env::var("UPDATE_GOLDENS").as_deref() == Ok("1") {
        save_rgba_png(&golden_path, w, h, actual);
        return;
    }
    let (gw, gh, expected) = load_rgba_png(&golden_path);
    assert_eq!((gw, gh), (w, h), "golden `{name}` dimension mismatch");
    let (ssim, mean_abs_delta, max_delta) = compare_rgba(w, h, actual, &expected);
    if ssim < min_ssim || mean_abs_delta > max_mean_abs {
        let actual_path = std::env::temp_dir().join(format!("golden-diff-{name}-actual.png"));
        let diff_path = std::env::temp_dir().join(format!("golden-diff-{name}-diff.png"));
        save_rgba_png(&actual_path, w, h, actual);
        let diff: Vec<u8> = actual
            .as_chunks::<4>()
            .0
            .iter()
            .zip(expected.as_chunks::<4>().0.iter())
            .flat_map(|(a, b)| {
                [
                    a[0].abs_diff(b[0]).saturating_mul(8),
                    a[1].abs_diff(b[1]).saturating_mul(8),
                    a[2].abs_diff(b[2]).saturating_mul(8),
                    255,
                ]
            })
            .collect();
        save_rgba_png(&diff_path, w, h, &diff);
        panic!(
            "visual golden `{name}` diverged: ssim={ssim:.5} (min {min_ssim:.5}), mean_abs_delta={mean_abs_delta:.3} (max {max_mean_abs:.3}), max_delta={max_delta}. Wrote actual={} diff={}",
            actual_path.display(),
            diff_path.display()
        );
    }
}
