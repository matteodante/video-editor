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
    let gpu = Gpu::shared(true).expect("GPU");
    let api = EngineApi::open(&project_json, media).expect("open golden project");
    let (w, h, actual) = api
        .render_frame_rgba(&gpu, frame, false)
        .expect("render golden frame");
    assert_eq!((w, h), (W, H));
    assert_golden(name, w, h, &actual, min_ssim, max_mean_abs);
}

/// Compares `actual` with `tests/goldens/<name>.png` (or rewrites it under `UPDATE_GOLDENS=1`).
fn assert_golden(name: &str, w: u32, h: u32, actual: &[u8], min_ssim: f64, max_mean_abs: f64) {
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

// ---- Layer styles, cross-layer effects, Precomp Time Remapping and Continuous Rasterization ----

fn track(id: &str, order: u32, visible: bool) -> serde_json::Value {
    json!({ "id": id, "name": id, "kind": "video", "order": order, "visible": visible,
        "muted": false, "solo": false, "volume": 0, "items": [] })
}

fn render_frames(project: &str, media: HashMap<String, PathBuf>, frames: &[i64]) -> Vec<Vec<u8>> {
    let gpu = Gpu::shared(true).expect("GPU");
    let api = EngineApi::open(project, media).expect("open golden project");
    frames
        .iter()
        .map(|&frame| {
            let (w, h, px) = api
                .render_frame_rgba(&gpu, frame, false)
                .expect("render golden frame");
            assert_eq!((w, h), (W, H));
            px
        })
        .collect()
}

fn px(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let o = ((y * W + x) * 4) as usize;
    [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]]
}

/// One blue card for each of `styles`, centred at `centers` (offsets from the canvas centre), on a mid-grey background.
fn layer_styles_six_project(styles: &[serde_json::Value], centers: &[(i32, i32)]) -> String {
    let items: Vec<_> = styles
        .iter()
        .zip(centers)
        .enumerate()
        .map(|(i, (style, (x, y)))| {
            json!({ "id": format!("card{i}"), "type": "shape", "trackId": "t1", "from": 0,
                "durationInFrames": 30, "shapeType": "rectangle", "fillColor": "#3366cc",
                "transform": { "x": x, "y": y, "width": 52, "height": 36, "rotation": 0, "opacity": 1 },
                "layerStyles": [style] })
        })
        .collect();
    json!({
        "schemaVersion": SCHEMA_VERSION, "id": "golden-styles", "name": "Golden Layer Styles",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#707070" },
        "timeline": { "tracks": [track("t1", 0, true)], "items": items, "transitions": [],
            "keyframes": [], "compositions": [] }
    })
    .to_string()
}

/// The six layer styles, one per card, on a mid-grey background.
#[test]
fn golden_layer_styles_six() {
    let styles = [
        json!({ "id": "s", "kind": "dropShadow", "color": "#000000", "opacity": 0.85, "angle": 120,
            "distance": 7, "spread": 0, "size": 4 }),
        json!({ "id": "s", "kind": "innerShadow", "color": "#000000", "opacity": 0.85, "angle": 120,
            "distance": 6, "choke": 0, "size": 4 }),
        json!({ "id": "s", "kind": "outerGlow", "color": "#ffff60", "opacity": 1.0, "spread": 30,
            "size": 9 }),
        json!({ "id": "s", "kind": "innerGlow", "color": "#ffff60", "opacity": 1.0, "choke": 20,
            "size": 8 }),
        json!({ "id": "s", "kind": "bevel", "color": "#ffffff", "secondaryColor": "#000000",
            "opacity": 1.0, "angle": 120, "altitude": 30, "depth": 200, "size": 7, "soften": 0 }),
        json!({ "id": "s", "kind": "stroke", "color": "#ff2020", "opacity": 1.0, "size": 3,
            "position": "outside" }),
    ];
    let centers = [
        (-80, -34),
        (0, -34),
        (80, -34),
        (-80, 34),
        (0, 34),
        (80, 34),
    ];
    let project = layer_styles_six_project(&styles, &centers);
    let frame = render_frames(&project, HashMap::new(), &[5]).remove(0);
    let bg = luma(&px(&frame, 4, 4));
    // Card centres on the canvas, with their half sizes.
    let card = |i: usize| (128 + centers[i].0, 72 + centers[i].1);
    let lum = |x: i32, y: i32| luma(&px(&frame, x as u32, y as u32));
    let yellow = |p: [u8; 4]| f64::from(p[0]) + f64::from(p[1]) - 2.0 * f64::from(p[2]);
    // Drop Shadow: light from the upper left, so the shadow shows past the lower right edge only.
    let (cx, cy) = card(0);
    assert!(lum(cx + 28, cy + 21) < bg - 30.0, "drop shadow below right");
    assert!(
        (lum(cx - 28, cy - 21) - bg).abs() < 3.0,
        "no shadow above left"
    );
    // Inner Shadow: darkens inside the upper left edges, not the lower right ones.
    let (cx, cy) = card(1);
    assert!(
        lum(cx - 24, cy - 16) < lum(cx + 24, cy + 16) - 15.0,
        "inner shadow upper left"
    );
    // Outer Glow: yellow just outside the card; Inner Glow: yellow just inside it.
    let (cx, cy) = card(2);
    assert!(yellow(px(&frame, (cx + 28) as u32, cy as u32)) > yellow(px(&frame, 4, 4)) + 60.0);
    let (cx, cy) = card(3);
    assert!(
        yellow(px(&frame, (cx + 24) as u32, cy as u32))
            > yellow(px(&frame, cx as u32, cy as u32)) + 60.0
    );
    // Bevel: lit along the upper left inner edge, shaded along the lower right one.
    let (cx, cy) = card(4);
    assert!(
        lum(cx - 24, cy - 16) > lum(cx, cy) + 20.0,
        "bevel highlight"
    );
    assert!(lum(cx + 24, cy + 16) < lum(cx, cy) - 20.0, "bevel shadow");
    // Stroke: red just outside the edge, the card's blue inside.
    let (cx, cy) = card(5);
    let ring = px(&frame, (cx + 27) as u32, cy as u32);
    assert!(
        ring[0] > 200 && ring[1] < 80 && ring[2] < 80,
        "outside stroke {ring:?}"
    );
    assert_golden("layer_styles_six", W, H, &frame, 0.990, 3.0);
}

/// The six layer styles through the render graph's node cache, which stores each styled layer drawn (the compositor
/// draws them from their styles otherwise): stored on the first frame and read back from the disk on the second, the
/// same picture as without the cache.
#[test]
fn golden_layer_styles_six_through_the_node_cache() {
    let styles = [
        "dropShadow",
        "innerShadow",
        "outerGlow",
        "innerGlow",
        "bevel",
        "stroke",
    ]
    .map(|kind| json!({ "id": "s", "kind": kind, "color": "#ffff60", "opacity": 1.0, "size": 6 }));
    let centers = [
        (-80, -34),
        (0, -34),
        (80, -34),
        (-80, 34),
        (0, 34),
        (80, 34),
    ];
    let project = layer_styles_six_project(&styles, &centers);
    let uncached = render_frames(&project, HashMap::new(), &[5]).remove(0);
    let dir = std::env::temp_dir().join(format!("golden-styles-cache-{}", std::process::id()));
    let gpu = Gpu::shared(true).expect("GPU");
    let api = EngineApi::open(&project, HashMap::new())
        .expect("open golden project")
        .with_disk_cache(editor_engine::disk_cache::DiskCacheConfig::with_dir(
            &dir,
            1 << 28,
        ));
    let (_, _, stored, first) = api
        .render_frame_rgba_with_diagnostics(&gpu, 5, false)
        .expect("render, storing the styled layers");
    let (_, _, read, second) = api
        .render_frame_rgba_with_diagnostics(&gpu, 5, false)
        .expect("render, reading them back");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(first.vram_bytes > 0, "nothing was stored: {first:?}");
    assert!(second.ssd_hits > 0, "nothing was read back: {second:?}");
    for (name, frame) in [("stored", &stored), ("read back", &read)] {
        let worst = frame
            .iter()
            .zip(&uncached)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert_eq!(
            worst, 0,
            "the {name} frame differs from the uncached one by {worst} codes"
        );
    }
    assert!(
        uncached.chunks(4).any(|p| p[0] > 200 && p[2] < 140),
        "no yellow style drawn"
    );
}

/// Styled layers away from the top of the frame: a transition's two clips, a layer in a nested composition, a layer
/// with a cross-layer Displacement Map reading a styled layer on a hidden track, all under an adjustment layer.
fn styled_everywhere_project(styled: bool) -> String {
    let style = |kind: &str| {
        if styled {
            json!([{ "id": "s", "kind": kind, "color": "#ffff60", "opacity": 1.0, "size": 4, "distance": 4 }])
        } else {
            json!([])
        }
    };
    let shape = |id: &str,
                 track: &str,
                 (from, frames): (i64, i64),
                 (x, y, w, h): (i32, i32, i32, i32),
                 fill: &str| {
        json!({ "id": id, "type": "shape", "trackId": track, "from": from, "durationInFrames": frames,
            "shapeType": "rectangle", "fillColor": fill,
            "transform": { "x": x, "y": y, "width": w, "height": h, "rotation": 0, "opacity": 1 } })
    };
    let mut left = shape("left", "tr", (0, 15), (-70, 34, 60, 34), "#3366cc");
    left["layerStyles"] = style("dropShadow");
    let mut right = shape("right", "tr", (15, 15), (-70, 34, 60, 34), "#cc3366");
    right["layerStyles"] = style("outerGlow");
    let mut reader = shape("reader", "disp", (0, 30), (-64, -30, 70, 44), "#ffffff");
    reader["layerStyles"] = style("innerGlow");
    reader["effects"] = json!([{ "id": "dm", "enabled": true, "effect": { "type": "gpu-effect",
        "gpuEffectType": "gpu-displacement-map",
        "params": { "layer": "source", "horizontalSource": "luminance", "verticalSource": "luminance",
            "maxHorizontal": 10, "maxVertical": 10 } } }]);
    let mut source = shape("source", "hidden", (0, 30), (-64, -30, 40, 30), "#808080");
    source["layerStyles"] = style("stroke");
    let mut inner = shape("inner-card", "it", (0, 30), (0, 0, 50, 30), "#33cc66");
    inner["layerStyles"] = style("bevel");
    let adjust = json!({ "id": "adj", "type": "adjustment", "trackId": "adj", "from": 0, "durationInFrames": 30,
        "effects": [{ "id": "fx", "enabled": true, "effect": { "type": "gpu-effect", "gpuEffectType": "gpu-contrast",
            "params": { "amount": 1.2 } } }] });
    json!({
        "schemaVersion": SCHEMA_VERSION, "id": "golden-styled-everywhere", "name": "Styled everywhere",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#707070" },
        "timeline": {
            "tracks": [track("adj", 0, true), track("disp", 1, true), track("nest", 2, true), track("tr", 3, true),
                track("hidden", 4, false)],
            "items": [adjust, reader, source, left, right,
                { "id": "inst", "type": "composition", "trackId": "nest", "from": 0, "durationInFrames": 30,
                  "compositionId": "inner", "compositionWidth": 100, "compositionHeight": 60,
                  "transform": { "x": 64, "y": -30, "width": 100, "height": 60, "rotation": 0, "opacity": 1 } }],
            "transitions": [{ "id": "tr0", "type": "crossfade", "presentation": "fade", "timing": "linear",
                "leftClipId": "left", "rightClipId": "right", "trackId": "tr", "durationInFrames": 10,
                "alignment": 0.5 }],
            "keyframes": [],
            "compositions": [{ "id": "inner", "name": "Inner", "width": 100, "height": 60, "fps": 30,
                "durationInFrames": 30, "tracks": [track("it", 0, true)], "items": [inner] }]
        }
    })
    .to_string()
}

/// The compositor draws a styled layer from its styles wherever the frame composites it (in a nested composition, a
/// transition, a cross-layer source and under an adjustment layer); the node cache stores it drawn. Both give the
/// same frame, and each of those styles shows in it.
#[test]
fn styled_layers_draw_alike_through_the_node_cache_in_nested_comps_transitions_and_cross_layer_sources()
 {
    let frame = 15;
    let project = styled_everywhere_project(true);
    let uncached = render_frames(&project, HashMap::new(), &[frame]).remove(0);
    let plain =
        render_frames(&styled_everywhere_project(false), HashMap::new(), &[frame]).remove(0);
    let dir = std::env::temp_dir().join(format!("golden-styled-everywhere-{}", std::process::id()));
    let gpu = Gpu::shared(true).expect("GPU");
    let api = EngineApi::open(&project, HashMap::new())
        .expect("open the project")
        .with_disk_cache(editor_engine::disk_cache::DiskCacheConfig::with_dir(
            &dir,
            1 << 28,
        ));
    let (_, _, stored, first) = api
        .render_frame_rgba_with_diagnostics(&gpu, frame, false)
        .expect("render, storing the styled layers");
    let (_, _, read, second) = api
        .render_frame_rgba_with_diagnostics(&gpu, frame, false)
        .expect("render, reading them back");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        first.vram_bytes > 0 && second.ssd_hits > 0,
        "{first:?} {second:?}"
    );
    for (name, frame) in [("stored", &stored), ("read back", &read)] {
        let worst = frame
            .iter()
            .zip(&uncached)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert_eq!(
            worst, 0,
            "the {name} frame differs from the uncached one by {worst} codes"
        );
    }
    // Where each styled layer is drawn (canvas pixels: the canvas is the composition's size), the styles change it.
    let changed = |x0: u32, y0: u32, x1: u32, y1: u32| {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let (a, b) = (px(&uncached, x, y), px(&plain, x, y));
                a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 8)
            })
            .count()
    };
    let at = |x: i32, y: i32| ((128 + x) as u32, (72 + y) as u32);
    let (tx, ty) = at(-70, 34);
    assert!(
        changed(tx - 40, ty - 25, tx + 40, ty + 25) > 50,
        "the transition's styles"
    );
    let (nx, ny) = at(64, -30);
    assert!(
        changed(nx - 25, ny - 15, nx + 25, ny + 15) > 50,
        "the nested layer's bevel"
    );
    let (rx, ry) = at(-64, -30);
    assert!(
        changed(rx - 35, ry - 22, rx + 35, ry + 22) > 50,
        "the reader's inner glow and its styled source"
    );
}

/// A fading styled layer (`opacity < 1`) produces bit-identical pixels through the node cache (both on store and on
/// disk readback) and uncached export, because the cache stores the pre-style canvas and cache hits run the exact same
/// deferred compositor pass with `layer_opacity`.
#[test]
fn fading_styled_layer_through_the_node_cache_matches_export_bit_for_bit() {
    let project = json!({
        "schemaVersion": SCHEMA_VERSION,
        "id": "golden-fading-styled-cache",
        "name": "Fading styled cache",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#606468" },
        "timeline": {
            "tracks": [track("t1", 0, true)],
            "items": [{
                "id": "card",
                "type": "shape",
                "trackId": "t1",
                "from": 0,
                "durationInFrames": 30,
                "shapeType": "rectangle",
                "fillColor": "#3377cc",
                "transform": { "x": 0, "y": 0, "width": 80, "height": 50, "rotation": 0, "opacity": 0.6 },
                "layerStyles": [
                    { "id": "ds", "kind": "dropShadow", "color": "#000000", "opacity": 0.8, "angle": 120,
                      "distance": 6, "spread": 0, "size": 4 },
                    { "id": "st", "kind": "stroke", "color": "#ffdd40", "opacity": 1.0, "size": 3,
                      "position": "outside" }
                ]
            }],
            "transitions": [],
            "keyframes": [],
            "compositions": []
        }
    })
    .to_string();
    let uncached = render_frames(&project, HashMap::new(), &[5]).remove(0);
    let dir = std::env::temp_dir().join(format!("golden-fading-styled-{}", std::process::id()));
    let gpu = Gpu::shared(true).expect("GPU");
    let api = EngineApi::open(&project, HashMap::new())
        .expect("open project")
        .with_disk_cache(editor_engine::disk_cache::DiskCacheConfig::with_dir(
            &dir,
            1 << 28,
        ));
    let (_, _, stored, first) = api
        .render_frame_rgba_with_diagnostics(&gpu, 5, false)
        .expect("render stored");
    let (_, _, read, second) = api
        .render_frame_rgba_with_diagnostics(&gpu, 5, false)
        .expect("render read back");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(first.vram_bytes > 0, "nothing stored: {first:?}");
    assert!(second.ssd_hits > 0, "nothing read back: {second:?}");
    for (name, frame) in [("stored", &stored), ("read back", &read)] {
        let worst = frame
            .iter()
            .zip(&uncached)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert_eq!(
            worst, 0,
            "the {name} fading styled frame differs from uncached export by {worst} codes"
        );
    }
}

/// A white disc on a hidden track displaces the left edge of a white bar by its luminance.
#[test]
fn golden_cross_layer_displacement_map() {
    let dir = std::env::temp_dir().join(format!("golden-displace-{}", std::process::id()));
    let map_png = dir.join("map.png");
    let (mw, mh) = (64u32, 64u32);
    let disc: Vec<u8> = (0..mw * mh)
        .flat_map(|i| {
            let (x, y) = ((i % mw) as f64 - 31.5, (i / mw) as f64 - 31.5);
            let a = if x.hypot(y) < 28.0 { 255 } else { 0 };
            [a, a, a, a]
        })
        .collect();
    save_rgba_png(&map_png, mw, mh, &disc);
    let project = json!({
        "schemaVersion": SCHEMA_VERSION, "id": "golden-displace", "name": "Golden Displacement",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#101418" },
        "timeline": {
            "tracks": [track("map", 0, false), track("t1", 1, true)],
            "items": [
                { "id": "bar", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 30,
                  "shapeType": "rectangle", "fillColor": "#f0f0f0",
                  "transform": { "x": 40, "y": 0, "width": 160, "height": 120, "rotation": 0, "opacity": 1 },
                  "effects": [{ "id": "fx", "enabled": true, "effect": { "type": "gpu-effect",
                      "gpuEffectType": "gpu-displacement-map",
                      "params": { "layer": "disc", "horizontalSource": "luminance",
                          "verticalSource": "off", "maxHorizontal": 14, "maxVertical": 0 } } }] },
                { "id": "disc", "type": "image", "mediaId": "disc-png", "trackId": "map", "from": 0,
                  "durationInFrames": 30,
                  "transform": { "x": -40, "y": 0, "width": 64, "height": 64, "rotation": 0, "opacity": 1 } }
            ],
            "transitions": [], "keyframes": [], "compositions": []
        }
    })
    .to_string();
    let media = HashMap::from([("disc-png".to_owned(), map_png)]);
    let frame = render_frames(&project, media, &[3]).remove(0);
    let _ = std::fs::remove_dir_all(&dir);
    // The bar's left edge is at x = 128 + 40 - 80 = 88. Inside the disc (centred at x = 88), white shifts the bar
    // 14 px left; above the disc the edge stays, and the hidden disc itself is not drawn.
    let lum = |x: u32, y: u32| luma(&px(&frame, x, y));
    assert!(
        lum(80, 72) > 200.0,
        "displaced into the disc: {}",
        lum(80, 72)
    );
    assert!(lum(80, 20) < 40.0, "no disc above: the edge stays at 88");
    assert!(
        lum(60, 72) < 40.0,
        "the hidden map draws nothing of its own"
    );
    assert_golden("cross_layer_displacement_map", W, H, &frame, 0.990, 3.0);
}

/// A picture that fills the canvas exactly is used as it is, with no placement pass, for a layer with styles and a
/// Displacement Map and for the layer the map reads; it draws what the placement pass draws (a 360 degree turn
/// forces that pass and changes nothing else).
#[test]
fn canvas_size_pictures_draw_the_same_without_their_placement_pass() {
    let dir = std::env::temp_dir().join(format!("golden-covering-{}", std::process::id()));
    let noise = |seed: u64| -> Vec<u8> {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        (0..W * H)
            .flat_map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let [r, g, b, a, ..] = state.to_le_bytes();
                [r, g, b, a.max(128)]
            })
            .collect()
    };
    let (clip_png, map_png) = (dir.join("clip.png"), dir.join("map.png"));
    save_rgba_png(&clip_png, W, H, &noise(1));
    save_rgba_png(&map_png, W, H, &noise(2));
    let render = |rotation: f64| {
        let transform =
            json!({ "x": 0, "y": 0, "width": W, "height": H, "rotation": rotation, "opacity": 1 });
        let project = json!({
            "schemaVersion": SCHEMA_VERSION, "id": "golden-covering", "name": "Golden Covering",
            "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#101418" },
            "timeline": {
                "tracks": [track("map", 0, false), track("t1", 1, true)],
                "items": [
                    { "id": "clip", "type": "image", "mediaId": "clip-png", "trackId": "t1", "from": 0,
                      "durationInFrames": 30, "transform": transform,
                      "layerStyles": [{ "id": "ds", "kind": "dropShadow" }, { "id": "og", "kind": "outerGlow" }],
                      "effects": [{ "id": "fx", "enabled": true, "effect": { "type": "gpu-effect",
                          "gpuEffectType": "gpu-displacement-map",
                          "params": { "layer": "map", "horizontalSource": "luminance",
                              "verticalSource": "luminance", "maxHorizontal": 6, "maxVertical": 6 } } }] },
                    { "id": "map", "type": "image", "mediaId": "map-png", "trackId": "map", "from": 0,
                      "durationInFrames": 30, "transform": transform }
                ],
                "transitions": [], "keyframes": [], "compositions": []
            }
        })
        .to_string();
        let media = HashMap::from([
            ("clip-png".to_owned(), clip_png.clone()),
            ("map-png".to_owned(), map_png.clone()),
        ]);
        render_frames(&project, media, &[3]).remove(0)
    };
    let (direct, placed) = (render(0.0), render(360.0));
    let _ = std::fs::remove_dir_all(&dir);
    let worst = direct
        .iter()
        .zip(&placed)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    assert!(
        worst <= 1,
        "the direct picture differs from the placed one by {worst} codes"
    );
}

/// A nested clock (a marker sweeping across 30 frames) under keyframed Time Remapping: slow, frozen, reversed, held
/// past the composition's end.
#[test]
fn golden_precomp_time_remap_boundary_frames() {
    let clock = json!({
        "id": "clock", "name": "Clock", "fps": 30, "width": W, "height": H, "durationInFrames": 30,
        "transitions": [], "tracks": [track("ct", 0, true)],
        "items": [{ "id": "marker", "type": "shape", "trackId": "ct", "from": 0, "durationInFrames": 30,
            "shapeType": "rectangle", "fillColor": "#ffffff",
            "transform": { "x": 0, "y": 0, "width": 8, "height": 60, "rotation": 0, "opacity": 1 } }],
        "keyframes": [{ "itemId": "marker", "lanes": [{ "property": "x", "keyframes": [
            { "id": "a", "frame": 0, "value": -116, "easing": "linear" },
            { "id": "b", "frame": 29, "value": 116, "easing": "linear" }] }] }]
    });
    let remap = [(0, 0.0), (30, 0.5), (45, 0.5), (60, 0.0), (80, 2.0)];
    let project = json!({
        "schemaVersion": SCHEMA_VERSION, "id": "golden-remap", "name": "Golden Time Remap",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#000000" },
        "timeline": {
            "tracks": [track("t1", 0, true)],
            "items": [{ "id": "nest", "type": "composition", "trackId": "t1", "compositionId": "clock",
                "from": 0, "durationInFrames": 90, "compositionWidth": W, "compositionHeight": H,
                "sourceStart": 0, "speed": 1,
                "transform": { "x": 0, "y": 0, "width": W, "height": H, "rotation": 0, "opacity": 1 } }],
            "transitions": [],
            "keyframes": [{ "itemId": "nest", "lanes": [{ "property": "timeRemap", "keyframes":
                remap.iter().enumerate().map(|(i, (f, v))| json!({ "id": format!("r{i}"), "frame": f,
                    "value": v, "easing": "linear" })).collect::<Vec<_>>() }] }],
            "compositions": [clock]
        }
    })
    .to_string();
    // Outer frame -> nested frame: the first key, half speed into the hold, the hold, reversing, the key back at 0,
    // past the end (1.0 s = frame 30 of 30 holds the last, 29), the last key (2.0 s) and held after it.
    let cases = [
        (0, 0),
        (30, 15),
        (40, 15),
        (52, 8),
        (60, 0),
        (70, 29),
        (80, 29),
        (89, 29),
    ];
    let frames: Vec<i64> = cases.iter().map(|c| c.0).collect();
    let rendered = render_frames(&project, HashMap::new(), &frames);
    let marker_x = |rgba: &[u8]| {
        let row: Vec<u32> = (0..W).filter(|&x| luma(&px(rgba, x, 72)) > 128.0).collect();
        assert!(!row.is_empty(), "the marker is drawn");
        f64::from(row[0] + row[row.len() - 1]) / 2.0
    };
    for ((outer, nested), rgba) in cases.iter().zip(&rendered) {
        let want = 128.0 - 116.0 + 232.0 * f64::from(*nested) / 29.0 - 0.5;
        let got = marker_x(rgba);
        assert!(
            (got - want).abs() <= 1.0,
            "outer {outer}: nested {nested} puts the marker at {want}, got {got}"
        );
    }
    assert_eq!(rendered[1], rendered[2], "a hold repeats the frame exactly");
    assert_eq!(
        rendered[5], rendered[7],
        "past the end the last frame holds exactly"
    );
    // One contact sheet of the first six boundary frames, each a 24-row band through the marker.
    let band = (24 * W * 4) as usize;
    let start = ((72 - 12) * W * 4) as usize;
    let sheet: Vec<u8> = rendered
        .iter()
        .take(6)
        .flat_map(|rgba| rgba[start..start + band].iter().copied())
        .collect();
    assert_golden(
        "precomp_time_remap_boundary_frames",
        W,
        H,
        &sheet,
        0.990,
        3.0,
    );
}

/// A 64x36 title composition shown at 400 %: its disc and text are rasterized at the size they are seen at.
#[test]
fn golden_continuous_rasterization_400_percent() {
    let title = json!({
        "id": "title", "name": "Title", "fps": 30, "width": 64, "height": 36, "durationInFrames": 30,
        "transitions": [], "keyframes": [], "tracks": [track("tt2", 0, true), track("tt1", 1, true)],
        "items": [
            { "id": "disc", "type": "shape", "trackId": "tt1", "from": 0, "durationInFrames": 30,
              "shapeType": "circle", "fillColor": "#ffffff",
              "transform": { "x": -14, "y": 0, "width": 28, "height": 28, "rotation": 0, "opacity": 1 } },
            { "id": "word", "type": "text", "trackId": "tt2", "from": 0, "durationInFrames": 30,
              "text": "Ag", "color": "#ffcc33", "fontFamily": "Inter", "fontSize": 14,
              "transform": { "x": 16, "y": 0, "width": 30, "height": 20, "rotation": 0, "opacity": 1 } }
        ]
    });
    let project = json!({
        "schemaVersion": SCHEMA_VERSION, "id": "golden-raster", "name": "Golden Continuous Raster",
        "metadata": { "width": W, "height": H, "fps": 30, "backgroundColor": "#000000" },
        "timeline": {
            "tracks": [track("t1", 0, true)],
            "items": [{ "id": "nest", "type": "composition", "trackId": "t1", "compositionId": "title",
                "from": 0, "durationInFrames": 30, "compositionWidth": 64, "compositionHeight": 36,
                "sourceStart": 0, "speed": 1,
                "transform": { "x": 0, "y": 0, "width": 256, "height": 144, "rotation": 0, "opacity": 1 } }],
            "transitions": [], "keyframes": [], "compositions": [title]
        }
    })
    .to_string();
    let frame = render_frames(&project, HashMap::new(), &[0]).remove(0);
    // The disc's left edge, along its middle row: the pixels part way between black and white. Drawn at 64x36 and
    // magnified 4x, the ramp would span about 4 px; rasterized at 256x144 it spans at most 2.
    let row: Vec<f64> = (0..W / 2)
        .map(|x| luma(&px(&frame, x, 72)) / 255.0)
        .collect();
    let ramp = row.iter().filter(|&&v| v > 0.1 && v < 0.9).count();
    assert!(row.iter().any(|&v| v > 0.95), "the disc is drawn");
    assert!(ramp <= 2, "the disc's edge ramps over {ramp} px at 400 %");
    assert_golden(
        "continuous_rasterization_400_percent",
        W,
        H,
        &frame,
        0.990,
        3.0,
    );
}
