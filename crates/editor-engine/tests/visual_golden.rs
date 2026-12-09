#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use editor_core::project::SCHEMA_VERSION;
use editor_engine::api::EngineApi;
use editor_gpu::device::Gpu;
use serde_json::json;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

const W: u32 = 256;
const H: u32 = 144;

fn goldens_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

fn fixture_video_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/testsrc2-256x144-30fps.mp4")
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

/// Computes block-wise 8x8 luminance SSIM, mean absolute RGBA channel delta (0..255), and max channel delta.
fn compare_rgba(width: u32, height: u32, actual: &[u8], expected: &[u8]) -> (f64, f64, u8) {
    assert_eq!(actual.len(), expected.len());
    let mut abs_sum = 0u64;
    let mut max_delta = 0u8;
    for (&a, &b) in actual.iter().zip(expected.iter()) {
        let d = a.abs_diff(b);
        abs_sum += u64::from(d);
        if d > max_delta {
            max_delta = d;
        }
    }
    let mean_abs_delta = abs_sum as f64 / actual.len() as f64;

    const C1: f64 = (0.01 * 255.0) * (0.01 * 255.0);
    const C2: f64 = (0.03 * 255.0) * (0.03 * 255.0);
    let w = width as usize;
    let h = height as usize;
    let bx_count = w / 8;
    let by_count = h / 8;
    let mut ssim_sum = 0.0;
    let blocks = (bx_count * by_count).max(1) as f64;

    for by in 0..by_count {
        for bx in 0..bx_count {
            let mut sum_a = 0.0;
            let mut sum_b = 0.0;
            let mut sum_aa = 0.0;
            let mut sum_bb = 0.0;
            let mut sum_ab = 0.0;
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
            let mu_a = sum_a / n;
            let mu_b = sum_b / n;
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
    let mut min_l = f64::INFINITY;
    let mut max_l = f64::NEG_INFINITY;
    for px in rgba.as_chunks::<4>().0 {
        let y = luma(px);
        if y < min_l {
            min_l = y;
        }
        if y > max_l {
            max_l = y;
        }
    }
    assert!(
        max_l - min_l >= 20.0,
        "golden scene `{name}` rendered almost uniform (luma range {min_l:.1}..{max_l:.1})"
    );
}

fn verify_golden(
    name: &str,
    project_json: String,
    media: HashMap<String, PathBuf>,
    frame: i64,
    min_ssim: f64,
    max_mean_abs: f64,
) {
    let gpu = Gpu::new(true).expect("GPU");
    let api = EngineApi::open(&project_json, media).expect("open golden project");
    let (w, h, actual) = api
        .render_frame_rgba(&gpu, frame, false)
        .expect("render golden frame");
    assert_eq!((w, h), (W, H));
    assert_non_uniform_image(name, &actual);

    let golden_path = goldens_dir().join(format!("{name}.png"));
    if std::env::var("UPDATE_GOLDENS").as_deref() == Ok("1") {
        save_rgba_png(&golden_path, w, h, &actual);
        return;
    }

    let (gw, gh, expected) = load_rgba_png(&golden_path);
    assert_eq!((gw, gh), (w, h), "golden `{name}` dimension mismatch");

    let (ssim, mean_abs_delta, max_delta) = compare_rgba(w, h, &actual, &expected);
    if ssim < min_ssim || mean_abs_delta > max_mean_abs {
        let actual_path = std::env::temp_dir().join(format!("golden-diff-{name}-actual.png"));
        let diff_path = std::env::temp_dir().join(format!("golden-diff-{name}-diff.png"));
        save_rgba_png(&actual_path, w, h, &actual);
        let mut diff = Vec::with_capacity(actual.len());
        for (a, b) in actual
            .as_chunks::<4>()
            .0
            .iter()
            .zip(expected.as_chunks::<4>().0.iter())
        {
            diff.push(a[0].abs_diff(b[0]).saturating_mul(8));
            diff.push(a[1].abs_diff(b[1]).saturating_mul(8));
            diff.push(a[2].abs_diff(b[2]).saturating_mul(8));
            diff.push(255);
        }
        save_rgba_png(&diff_path, w, h, &diff);
        panic!(
            "visual golden `{name}` diverged: ssim={ssim:.5} (min {min_ssim:.5}), mean_abs_delta={mean_abs_delta:.3} (max {max_mean_abs:.3}), max_delta={max_delta}. Wrote actual={} diff={}",
            actual_path.display(),
            diff_path.display()
        );
    }
}

#[test]
fn golden_solid_and_shapes() {
    let project = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "golden-shapes",
        "name": "Golden Shapes",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#101824" },
        "timeline": {
            "tracks": [
                { "id": "t3", "name": "V3", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                { "id": "t2", "name": "V2", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                { "id": "t1", "name": "V1", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "rect", "type": "shape", "trackId": "t1",
                    "from": 0, "durationInFrames": 30,
                    "shapeType": "rectangle", "fillColor": "#d94f3a",
                    "cornerRadius": 10,
                    "transform": { "x": -24, "y": 8, "width": 120, "height": 76, "rotation": 15, "opacity": 0.9 }
                },
                {
                    "id": "circle", "type": "shape", "trackId": "t2",
                    "from": 0, "durationInFrames": 30,
                    "shapeType": "circle", "fillColor": "#33aaff",
                    "blendMode": "screen",
                    "transform": { "x": 36, "y": -6, "width": 84, "height": 84, "rotation": 0, "opacity": 0.85 }
                },
                {
                    "id": "star", "type": "shape", "trackId": "t3",
                    "from": 0, "durationInFrames": 30,
                    "shapeType": "star", "fillColor": "#eedd55", "points": 5, "innerRadius": 0.45,
                    "transform": { "x": 8, "y": 4, "width": 64, "height": 64, "rotation": -12, "opacity": 1.0 }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    })
    .to_string();

    verify_golden("solid_and_shapes", project, HashMap::new(), 5, 0.995, 3.0);
}

#[test]
fn golden_video_transform_grade() {
    let clip = fixture_video_path();
    let project = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "golden-video",
        "name": "Golden Video Grade",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#0c1016" },
        "media": { "m0": clip.to_string_lossy() },
        "timeline": {
            "tracks": [
                { "id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "vid", "type": "video", "trackId": "t1",
                    "from": 0, "durationInFrames": 60,
                    "mediaId": "m0", "sourceWidth": 256, "sourceHeight": 144, "sourceFps": 30,
                    "sourceStart": 0, "sourceDuration": 60, "speed": 1,
                    "transform": { "x": 4, "y": -2, "width": 204, "height": 115, "rotation": 6, "opacity": 1.0 },
                    "effects": [
                        { "id": "fx-c", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-contrast", "params": { "amount": 1.25 } } },
                        { "id": "fx-v", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-vignette", "params": { "amount": 0.45, "size": 0.55, "softness": 0.35, "roundness": 1.0 } } }
                    ]
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    })
    .to_string();

    let mut media = HashMap::new();
    media.insert("m0".to_owned(), clip);
    verify_golden("video_transform_grade", project, media, 10, 0.995, 3.0);
}

#[test]
fn golden_adjustment_and_blur() {
    let project = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "golden-adj",
        "name": "Golden Adjustment & Blur",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#141a24" },
        "timeline": {
            "tracks": [
                { "id": "t3", "name": "V3", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                { "id": "t2", "name": "V2", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                { "id": "t1", "name": "V1", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "bg-shape", "type": "shape", "trackId": "t1",
                    "from": 0, "durationInFrames": 30,
                    "shapeType": "rectangle", "fillColor": "#286699",
                    "transform": { "x": -18, "y": 10, "width": 160, "height": 96, "rotation": -8, "opacity": 1.0 },
                    "effects": [
                        { "id": "fx-blur", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-gaussian-blur", "params": { "radius": 8.0, "samples": 16 } } }
                    ]
                },
                {
                    "id": "mid-circle", "type": "shape", "trackId": "t2",
                    "from": 0, "durationInFrames": 30,
                    "shapeType": "circle", "fillColor": "#e06c48",
                    "transform": { "x": 38, "y": -8, "width": 72, "height": 72, "rotation": 0, "opacity": 0.95 }
                },
                {
                    "id": "adj", "type": "adjustment", "trackId": "t3",
                    "from": 0, "durationInFrames": 30,
                    "effects": [
                        { "id": "fx-ac", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-contrast", "params": { "amount": 1.22 } } },
                        { "id": "fx-as", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-saturation", "params": { "amount": 1.35 } } }
                    ]
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    })
    .to_string();

    verify_golden(
        "adjustment_and_blur",
        project,
        HashMap::new(),
        5,
        0.990,
        3.0,
    );
}

#[test]
fn golden_subcomp_text_overlay() {
    let subcomp = json!({
        "id": "sub-golden",
        "name": "Sub",
        "fps": 30,
        "width": W,
        "height": H,
        "durationInFrames": 30,
        "transitions": [],
        "keyframes": [],
        "tracks": [
            { "id": "st2", "name": "S2", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
            { "id": "st1", "name": "S1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
        ],
        "items": [
            {
                "id": "sub-plate", "type": "shape", "trackId": "st1",
                "from": 0, "durationInFrames": 30,
                "shapeType": "rectangle", "fillColor": "#1f4e78", "cornerRadius": 12,
                "transform": { "x": 0, "y": 0, "width": 200, "height": 90, "rotation": 0, "opacity": 1.0 }
            },
            {
                "id": "sub-badge", "type": "shape", "trackId": "st2",
                "from": 0, "durationInFrames": 30,
                "shapeType": "circle", "fillColor": "#f2a93b",
                "transform": { "x": -62, "y": 0, "width": 44, "height": 44, "rotation": 0, "opacity": 1.0 }
            }
        ]
    });

    let project = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "golden-subcomp-text",
        "name": "Golden Subcomp & Text",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#0f1118" },
        "timeline": {
            "tracks": [
                { "id": "t2", "name": "V2", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] },
                { "id": "t1", "name": "V1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }
            ],
            "items": [
                {
                    "id": "comp-layer", "type": "composition", "trackId": "t1",
                    "compositionId": "sub-golden", "from": 0, "durationInFrames": 30,
                    "compositionWidth": W, "compositionHeight": H, "sourceStart": 0, "speed": 1,
                    "transform": { "x": 0, "y": 0, "width": 220, "height": 124, "rotation": -4, "opacity": 1.0 }
                },
                {
                    "id": "title", "type": "text", "trackId": "t2",
                    "from": 0, "durationInFrames": 30,
                    "text": "V2 GOLDEN", "color": "#f8fafc", "fontFamily": "Inter", "fontSize": 22,
                    "transform": { "x": 16, "y": 0, "width": 170, "height": 42, "rotation": 0, "opacity": 1.0 }
                }
            ],
            "transitions": [],
            "keyframes": [],
            "compositions": [subcomp]
        }
    })
    .to_string();

    verify_golden(
        "subcomp_text_overlay",
        project,
        HashMap::new(),
        5,
        0.990,
        3.0,
    );
}
