#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! End-to-end tests for stackable AE text animators (Range & Wiggly selectors), Text on Path,
//! half-scale vs full-scale parity, mixed-script animated text, and 4K 200-glyph GPU render perf.

mod support;

use editor_core::text::{HAlign, TextStyle};
use editor_core::text_animator::{
    AnimatorProperties, RangeSelector, RangeShape, RangeUnits, SelectorBasis, SelectorMode,
    TextAnimator, TextPath, TextSelector, WigglySelector,
};
use editor_gpu::device::Gpu;
use editor_gpu::text::TextPainter;
use editor_types::layer::PathVertex;
use editor_types::text::{PathVerb, TextPaint, TextShape};
use std::time::Instant;
use support::{ARABIC, CJK, EMOJI, INTER, closed_book, font, paint_with, render, style};

fn outline_bbox(verbs: &[PathVerb]) -> Option<(f32, f32, f32, f32)> {
    let mut lo_x = f32::INFINITY;
    let mut lo_y = f32::INFINITY;
    let mut hi_x = f32::NEG_INFINITY;
    let mut hi_y = f32::NEG_INFINITY;
    let mut push = |p: [f32; 2]| {
        lo_x = lo_x.min(p[0]);
        lo_y = lo_y.min(p[1]);
        hi_x = hi_x.max(p[0]);
        hi_y = hi_y.max(p[1]);
    };
    for v in verbs {
        match *v {
            PathVerb::Move(p) | PathVerb::Line(p) => push(p),
            PathVerb::Quad(a, b) => {
                push(a);
                push(b);
            }
            PathVerb::Cubic(a, b, c) => {
                push(a);
                push(b);
                push(c);
            }
            PathVerb::Close => {}
        }
    }
    lo_x.is_finite().then_some((lo_x, lo_y, hi_x, hi_y))
}

type BboxColor = ((f32, f32, f32, f32), [f32; 4]);

fn fill_bboxes(paint: &TextPaint) -> Vec<BboxColor> {
    let mut out = Vec::new();
    for d in &paint.draws {
        if d.shadow.is_some() {
            continue;
        }
        match &d.shape {
            TextShape::Fill(v) | TextShape::Bold { path: v, .. } => {
                if let Some(bb) = outline_bbox(v) {
                    out.push((bb, d.color));
                }
            }
            TextShape::Blur { draws, .. } => {
                for child in draws {
                    if let TextShape::Fill(v) | TextShape::Bold { path: v, .. } = &child.shape
                        && let Some(bb) = outline_bbox(v)
                    {
                        out.push((bb, d.color));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn downsample_2x(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let hw = w / 2;
    let hh = h / 2;
    let mut out = vec![0u8; (hw * hh * 4) as usize];
    for y in 0..hh {
        for x in 0..hw {
            let mut sum = [0u32; 4];
            for dy in 0..2 {
                for dx in 0..2 {
                    let off = (((y * 2 + dy) * w + (x * 2 + dx)) * 4) as usize;
                    for c in 0..4 {
                        sum[c] += u32::from(rgba[off + c]);
                    }
                }
            }
            let dst = ((y * hw + x) * 4) as usize;
            for c in 0..4 {
                out[dst + c] = ((sum[c] + 2) / 4) as u8;
            }
        }
    }
    out
}

fn mean_abs_delta(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let total: u64 = a
        .iter()
        .zip(b.iter())
        .map(|(&x, &y)| u64::from(x.abs_diff(y)))
        .sum();
    total as f64 / a.len() as f64
}

fn stacked_animators_style() -> TextStyle {
    let mut s = style("KINETIC", font("Inter", 64.0, 400), [240, 240, 240]);
    s.align = HAlign::Center;
    s.stroke = Some((2.0, [20, 20, 20]));
    // Animator 1: RampUp moves right-hand letters up, rotates, tints orange, adds tracking
    let a1 = TextAnimator {
        id: "anim-rise".into(),
        name: "Rise & Tint".into(),
        enabled: true,
        properties: AnimatorProperties {
            position: Some([0.0, -28.0]),
            scale: Some([120.0, 120.0]),
            rotation: Some(12.0),
            skew: Some(8.0),
            skew_axis: Some(0.0),
            tracking: Some(6.0),
            fill_color: Some([255, 140, 30]),
            stroke_color: Some([40, 10, 80]),
            opacity: None,
            blur: None,
        },
        selectors: vec![TextSelector::Range(RangeSelector {
            id: "r1".into(),
            mode: SelectorMode::Add,
            based_on: SelectorBasis::Characters,
            units: RangeUnits::Percent,
            start: 0.0,
            end: 100.0,
            offset: 0.0,
            shape: RangeShape::RampUp,
            smoothness: 100.0,
            ease_high: 30.0,
            ease_low: 20.0,
            randomize_order: false,
            random_seed: 0,
            amount: 100.0,
        })],
    };
    // Animator 2: Triangle blur + opacity dip in the middle of the word
    let a2 = TextAnimator {
        id: "anim-blur".into(),
        name: "Mid Blur".into(),
        enabled: true,
        properties: AnimatorProperties {
            opacity: Some(60.0),
            blur: Some(8.0),
            ..Default::default()
        },
        selectors: vec![TextSelector::Range(RangeSelector {
            id: "r2".into(),
            mode: SelectorMode::Add,
            based_on: SelectorBasis::Characters,
            units: RangeUnits::Percent,
            start: 20.0,
            end: 80.0,
            offset: 0.0,
            shape: RangeShape::Triangle,
            smoothness: 100.0,
            ease_high: 0.0,
            ease_low: 0.0,
            randomize_order: false,
            random_seed: 0,
            amount: 100.0,
        })],
    };
    s.animators = vec![a1, a2];
    s
}

#[test]
fn stacked_animators_transform_recolor_blur_and_render_on_gpu() {
    let book = closed_book(&[INTER]);
    let s = stacked_animators_style();
    let (_, painted) = paint_with(&book, &s, (600.0, 180.0), (20.0, 20.0), 15.0);

    // Must contain blurred groups from Animator 2's Triangle selector in the middle
    let blur_count = painted
        .draws
        .iter()
        .filter(|d| matches!(d.shape, TextShape::Blur { .. }))
        .count();
    assert!(
        blur_count >= 2,
        "expected blurred middle glyphs, got {blur_count}"
    );

    // Must contain 7 cluster fills progressing upward (decreasing Y) from RampUp position [0, -28]
    let boxes = fill_bboxes(&painted);
    assert_eq!(boxes.len(), 7);
    let first_y = boxes[0].0.1;
    let last_y = boxes[6].0.1;
    assert!(
        last_y < first_y - 12.0,
        "last glyph should rise above first glyph: first_y={first_y}, last_y={last_y}"
    );
    // Colour should shift toward orange [255, 140, 30] (low blue channel at end vs high at start)
    let first_b = boxes[0].1[2];
    let last_b = boxes[6].1[2];
    assert!(
        last_b < first_b - 0.3,
        "last glyph should tint orange (lower blue): first_b={first_b}, last_b={last_b}"
    );

    // Render through GPU TextPainter and verify non-empty output
    let rgba = render(&[painted], (640, 220), [18, 22, 30]);
    let lit = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 80 || px[1] > 80 || px[2] > 80)
        .count();
    assert!(
        lit > 1000,
        "GPU render must draw visible animated glyphs, lit={lit}"
    );
}

#[test]
fn wiggly_selector_animates_deterministically_across_frames() {
    let book = closed_book(&[INTER]);
    let mut s = style("WIGGLE", font("Inter", 48.0, 400), [255, 255, 255]);
    s.animators = vec![TextAnimator {
        id: "w1".into(),
        name: "Wiggle".into(),
        enabled: true,
        properties: AnimatorProperties {
            position: Some([20.0, 30.0]),
            rotation: Some(25.0),
            ..Default::default()
        },
        selectors: vec![TextSelector::Wiggly(WigglySelector {
            id: "ws1".into(),
            mode: SelectorMode::Add,
            based_on: SelectorBasis::Characters,
            max_amount: 100.0,
            min_amount: -100.0,
            wiggles_per_second: 3.0,
            correlation: 10.0,
            temporal_phase: 0.0,
            spatial_phase: 0.0,
            lock_dimensions: false,
            random_seed: 99,
        })],
    }];

    let (_, p0_a) = paint_with(&book, &s, (400.0, 140.0), (20.0, 20.0), 0.0);
    let (_, p0_b) = paint_with(&book, &s, (400.0, 140.0), (20.0, 20.0), 0.0);
    let (_, p15) = paint_with(&book, &s, (400.0, 140.0), (20.0, 20.0), 15.0);
    assert_eq!(p0_a, p0_b, "wiggly selector must be deterministic");
    assert_ne!(p0_a, p15, "wiggly selector must change over time");
}

#[test]
fn text_on_curved_path_places_and_rotates_glyphs_along_bezier() {
    let book = closed_book(&[INTER]);
    let mut s = style("ARC PATH", font("Inter", 44.0, 400), [255, 255, 255]);
    // Upward arch Bezier from (0.05, 0.8) curving up to peak around y=0.25 and back to (0.95, 0.8)
    s.path = Some(TextPath {
        vertices: vec![
            PathVertex {
                position: [0.05, 0.8],
                in_handle: [0.0, 0.0],
                out_handle: [0.25, -0.7],
            },
            PathVertex {
                position: [0.95, 0.8],
                in_handle: [-0.25, -0.7],
                out_handle: [0.0, 0.0],
            },
        ],
        closed: false,
        reversed: false,
        perpendicular: true,
        force_alignment: true,
        first_margin: 20.0,
        last_margin: 20.0,
    });

    let (_, painted) = paint_with(&book, &s, (600.0, 240.0), (20.0, 20.0), 0.0);
    let boxes = fill_bboxes(&painted);
    // "ARC PATH" has 7 non-space glyphs
    assert_eq!(boxes.len(), 7);
    let cy = |bb: (f32, f32, f32, f32)| 0.5 * (bb.1 + bb.3);
    let cx = |bb: (f32, f32, f32, f32)| 0.5 * (bb.0 + bb.2);
    // Middle glyphs should sit significantly higher (smaller Y) than start and end glyphs
    let start_y = cy(boxes[0].0);
    let mid_y = cy(boxes[3].0);
    let end_y = cy(boxes[6].0);
    assert!(
        mid_y < start_y - 30.0 && mid_y < end_y - 30.0,
        "arch midpoint must sit above endpoints: start={start_y}, mid={mid_y}, end={end_y}"
    );
    // Force alignment spreads from near left margin to near right margin
    assert!(cx(boxes[0].0) < 120.0);
    assert!(cx(boxes[6].0) > 500.0);

    // Reversed path flips left-to-right order
    let mut rev = s.clone();
    rev.path.as_mut().unwrap().reversed = true;
    let (_, painted_rev) = paint_with(&book, &rev, (600.0, 240.0), (20.0, 20.0), 0.0);
    let rev_boxes = fill_bboxes(&painted_rev);
    assert!(
        cx(rev_boxes[0].0) > cx(rev_boxes[6].0),
        "reversed path must place first glyph to the right of last glyph"
    );

    // Upright mode (perpendicular = false) produces different glyph outlines than perpendicular = true
    let mut upright = s.clone();
    upright.path.as_mut().unwrap().perpendicular = false;
    let (_, painted_up) = paint_with(&book, &upright, (600.0, 240.0), (20.0, 20.0), 0.0);
    assert_ne!(painted, painted_up);

    // Verify GPU render produces visible curved text
    let rgba = render(&[painted], (640, 280), [16, 20, 28]);
    let lit = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 100)
        .count();
    assert!(lit > 800, "expected curved text pixels on GPU, got {lit}");
}

#[test]
fn half_scale_matches_full_scale_for_stacked_animators_and_path() {
    let book = closed_book(&[INTER]);
    let mut full = stacked_animators_style();
    full.path = Some(TextPath {
        vertices: vec![
            PathVertex {
                position: [0.08, 0.72],
                in_handle: [0.0, 0.0],
                out_handle: [0.25, -0.45],
            },
            PathVertex {
                position: [0.92, 0.72],
                in_handle: [-0.25, -0.45],
                out_handle: [0.0, 0.0],
            },
        ],
        closed: false,
        reversed: false,
        perpendicular: true,
        force_alignment: false,
        first_margin: 16.0,
        last_margin: 16.0,
    });
    let half = full.scaled(0.5, 0.5);

    let (_, full_paint) = paint_with(&book, &full, (640.0, 240.0), (0.0, 0.0), 10.0);
    let (_, half_paint) = paint_with(&book, &half, (320.0, 120.0), (0.0, 0.0), 10.0);

    let full_rgba = render(&[full_paint], (640, 240), [20, 24, 32]);
    let half_rgba = render(&[half_paint], (320, 120), [20, 24, 32]);
    let down = downsample_2x(&full_rgba, 640, 240);

    let delta = mean_abs_delta(&half_rgba, &down);
    assert!(
        delta < 4.0,
        "half-scale animated text on path diverged from downsampled full-scale: mean_abs_delta={delta:.3}"
    );
}

#[test]
fn mixed_script_bidi_and_emoji_animate_with_selectors_and_path() {
    let book = closed_book(&[INTER, ARABIC, CJK, EMOJI]);
    let mut s = style(
        "Hello مرحبا 你好 \u{1F600}",
        font("Inter", 44.0, 400),
        [245, 245, 245],
    );
    s.animators = vec![TextAnimator {
        id: "multi".into(),
        name: "Multi-script".into(),
        enabled: true,
        properties: AnimatorProperties {
            position: Some([0.0, -16.0]),
            rotation: Some(8.0),
            fill_color: Some([120, 220, 255]),
            blur: Some(3.0),
            ..Default::default()
        },
        selectors: vec![TextSelector::Range(RangeSelector {
            shape: RangeShape::Smooth,
            start: 0.0,
            end: 100.0,
            ..Default::default()
        })],
    }];
    let (_, painted) = paint_with(&book, &s, (620.0, 140.0), (10.0, 20.0), 5.0);
    let has_color_emoji = painted.draws.iter().any(|d| match &d.shape {
        TextShape::Color(_) => true,
        TextShape::Blur { draws, .. } => {
            draws.iter().any(|c| matches!(c.shape, TextShape::Color(_)))
        }
        _ => false,
    });
    assert!(
        has_color_emoji,
        "animated mixed-script text must preserve colour emoji"
    );
    let rgba = render(&[painted], (640, 180), [24, 28, 36]);
    let lit = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[0] > 80 || px[2] > 100)
        .count();
    assert!(
        lit > 500,
        "expected rendered mixed-script animated pixels, got {lit}"
    );
}

/// 4K 200-glyph animated multi-script GPU render perf benchmark (target <= 4.5 ms GPU per frame).
/// Run in release mode:
/// `cargo test -p editor-engine --release --test text_animators perf_4k_200_glyph_animated_multiscript -- --ignored --nocapture`
#[test]
#[ignore]
fn perf_4k_200_glyph_animated_multiscript() {
    let book = closed_book(&[INTER, ARABIC, CJK, EMOJI]);
    // Build a 200-grapheme multi-script string (4 lines of 50 graphemes each)
    let unit = "Hello مرحبا 你好 \u{1F600} Wave ";
    let mut lines = Vec::new();
    for _ in 0..4 {
        let mut line = String::new();
        while line.chars().count() < 50 {
            line.push_str(unit);
        }
        let clipped: String = line.chars().take(50).collect();
        lines.push(clipped);
    }
    let text = lines.join("\n");
    let mut s = style(&text, font("Inter", 64.0, 400), [250, 250, 250]);
    s.align = HAlign::Center;
    s.animators = vec![
        TextAnimator {
            id: "wave".into(),
            name: "Wave".into(),
            enabled: true,
            properties: AnimatorProperties {
                position: Some([0.0, -32.0]),
                scale: Some([115.0, 115.0]),
                rotation: Some(12.0),
                fill_color: Some([255, 180, 60]),
                blur: Some(4.0),
                ..Default::default()
            },
            selectors: vec![TextSelector::Range(RangeSelector {
                id: "r1".into(),
                shape: RangeShape::Smooth,
                start: 10.0,
                end: 90.0,
                ..Default::default()
            })],
        },
        TextAnimator {
            id: "wig".into(),
            name: "Wiggle".into(),
            enabled: true,
            properties: AnimatorProperties {
                position: Some([10.0, 10.0]),
                opacity: Some(85.0),
                ..Default::default()
            },
            selectors: vec![TextSelector::Wiggly(WigglySelector {
                id: "w1".into(),
                wiggles_per_second: 2.0,
                correlation: 40.0,
                ..Default::default()
            })],
        },
    ];

    let gpu = Gpu::new(true).expect("GPU");
    let mut painter = TextPainter::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm);

    // Pre-build 20 distinct animated frames (different relative_frame so TextPainter cache misses every frame!)
    let frames: Vec<TextPaint> = (0..20)
        .map(|f| paint_with(&book, &s, (3600.0, 1600.0), (120.0, 280.0), f as f64).1)
        .collect();

    // Warm up pipelines & texture pools
    for p in &frames[..3] {
        painter
            .paint(&gpu.device, &gpu.queue, p, (3840, 2160))
            .expect("warmup paint");
    }
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");

    // Measure GPU paint across distinct frames (cache miss every frame)
    let mut times_ms = Vec::new();
    for p in &frames[3..] {
        let t0 = Instant::now();
        painter
            .paint(&gpu.device, &gpu.queue, p, (3840, 2160))
            .expect("paint");
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        times_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    times_ms.sort_by(|a, b| a.total_cmp(b));
    let median = times_ms[times_ms.len() / 2];
    let min = times_ms[0];
    let max = *times_ms.last().unwrap();
    println!(
        "4K 200-glyph animated multi-script GPU render: median={median:.2} ms (min={min:.2} ms, max={max:.2} ms, target<=4.50 ms)"
    );
    assert!(
        median <= 4.5,
        "4K 200-glyph animated GPU render median {median:.2} ms exceeded 4.5 ms target"
    );
}
