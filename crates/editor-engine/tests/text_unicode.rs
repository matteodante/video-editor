#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Mixed scripts and directions, a face per grapheme cluster, colour emoji and variable weights through the static
//! text path: layout, paint and the GPU text painter, with font books closed over the fixture fonts.
//!
//! The goldens use the thresholds of `visual_golden.rs`'s text scenes (block SSIM 0.990, mean channel delta 3.0):
//! vector edges antialias a level or two apart between GPUs, and those bounds allow that, while a glyph drawn in the
//! wrong face, upside down or not at all, or a colour glyph drawn flat, moves whole 8x8 blocks of these large glyphs.
//! What each glyph is (its face, order and advance) is asserted exactly on the CPU beside each golden.

mod support;

use editor_core::text::{Font, HAlign, Span, TextStyle};
use editor_core::text_motion::{
    TextMotionEasing, TextMotionEffect, TextMotionOrder, TextMotionPresetId, TextMotionSpec,
    TextMotionUnit,
};
use editor_engine::fonts::BundledFontBook;
use editor_engine::text::{FontBook, face_for, measure_text, shape_text};
use editor_text::Face;
use editor_types::text::{ColorOp, PathVerb, TextDraw, TextPaint, TextShape};
use std::sync::Arc;
use support::{
    ARABIC, CBDT, CJK, EMOJI, INTER, INTER_BOLD, INTER_VARIABLE, SBIX, assert_golden, closed_book,
    font, fontsource_root, paint_with, pixel, render, style,
};

const MIN_SSIM: f64 = 0.990;
const MAX_MEAN_ABS: f64 = 3.0;

/// The family (of `families`) whose face at some weight is `face`.
fn family_of(book: &BundledFontBook, families: &[&str], face: &Arc<Face>) -> String {
    for family in families {
        for w in book.weights(family) {
            if book.face(family, w).is_some_and(|f| Arc::ptr_eq(&f, face)) {
                return (*family).to_owned();
            }
        }
    }
    "?".to_owned()
}

fn ink(paint: &TextPaint) -> impl Iterator<Item = &TextDraw> {
    paint.draws.iter().filter(|d| d.shadow.is_none())
}

fn points(verbs: &[PathVerb]) -> impl Iterator<Item = [f32; 2]> + '_ {
    verbs.iter().filter_map(|v| match *v {
        PathVerb::Move(p) | PathVerb::Line(p) | PathVerb::Quad(_, p) | PathVerb::Cubic(_, _, p) => {
            Some(p)
        }
        PathVerb::Close => None,
    })
}

fn outline_x_extent(paint: &TextPaint) -> (f32, f32) {
    ink(paint)
        .filter_map(|d| match &d.shape {
            TextShape::Fill(v) | TextShape::Bold { path: v, .. } => Some(v),
            _ => None,
        })
        .flat_map(|v| points(v))
        .fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(p[0]), hi.max(p[0]))
        })
}

const BIDI_FAMILIES: &[&str] = &["Inter", "Noto Sans Arabic", "Noto Sans SC Thin"];

#[test]
fn a_latin_arabic_and_han_title_reads_in_bidi_order_with_each_script_in_its_face() {
    let book = closed_book(&[INTER, ARABIC, CJK]);
    let text = "Hello مرحبا 你好\nمرحبا بالعالم 字幕标题 Title";
    let title = style(text, font("Inter", 40.0, 400), [250, 245, 235]);
    let (laid, painted) = paint_with(&book, &title, (620.0, 120.0), (10.0, 6.0), 0.0);
    assert_eq!(laid.layout.lines.len(), 2);
    let expected: [&[(&str, bool, &str)]; 2] = [
        &[
            ("Inter", false, "Hello "),
            ("Noto Sans Arabic", true, "مرحبا"),
            ("Noto Sans Arabic", false, " "),
            ("Noto Sans SC Thin", false, "你好"),
        ],
        // a right-to-left line: its left-to-right text sits left of the Arabic, in reading order
        &[
            ("Noto Sans SC Thin", false, "字幕标题 "),
            ("Inter", false, "Title"),
            ("Noto Sans Arabic", true, "مرحبا بالعالم "),
        ],
    ];
    for (line, want) in laid.layout.lines.iter().zip(expected) {
        let drawn = face_for(&book, &line.font).unwrap();
        let (shaped, chain) = shape_text(&drawn, &line.font, &line.text, line.letter_spacing);
        let runs: Vec<(String, bool, &str)> = shaped
            .runs
            .iter()
            .map(|r| {
                (
                    family_of(&book, BIDI_FAMILIES, &chain.drawn(r.face).face),
                    r.rtl,
                    &line.text[r.range.clone()],
                )
            })
            .collect();
        let want: Vec<(String, bool, &str)> = want
            .iter()
            .map(|(f, rtl, t)| ((*f).to_owned(), *rtl, *t))
            .collect();
        assert_eq!(runs, want, "{:?}", line.text);
        // the width layout measured is the advance the glyphs are drawn with
        let mut advance = 0f32;
        for run in &shaped.runs {
            assert_eq!(run.x, f64::from(advance));
            advance += run.width as f32;
        }
        assert_eq!(line.width.to_bits(), shaped.width.to_bits());
        assert_eq!(line.width, f64::from(advance));
        // no glyph is .notdef
        for run in &shaped.runs {
            assert!(run.glyphs.iter().all(|g| g.id != 0), "{:?}", line.text);
        }
    }
    // the outlines lie within the measured lines
    let (lo, hi) = outline_x_extent(&painted);
    let right = laid
        .layout
        .lines
        .iter()
        .map(|l| 10.0 + l.start_x + l.width)
        .fold(0.0, f64::max);
    assert!(
        f64::from(lo) >= 10.0 - 1.0 && f64::from(hi) <= right + 1.0,
        "{lo}..{hi} for {right}"
    );

    let rgba = render(&[painted], (640, 120), [24, 28, 36]);
    assert_golden("text_bidi_title", 640, 120, &rgba, MIN_SSIM, MAX_MEAN_ABS);
}

#[test]
fn colour_emoji_draw_from_colr_v1_sbix_and_cbdt() {
    let white = [255, 255, 255];
    let colr_book = closed_book(&[INTER, EMOJI]);
    let colr_text = "Go \u{1F600}\u{1F916}\u{2764}\u{FE0F}\u{200D}\u{1F525}";
    let (_, colr) = paint_with(
        &colr_book,
        &style(colr_text, font("Inter", 56.0, 400), white),
        (400.0, 80.0),
        (10.0, 4.0),
        0.0,
    );
    let colour_draws = ink(&colr)
        .filter(|d| matches!(d.shape, TextShape::Color(_)))
        .count();
    assert_eq!(
        colour_draws, 3,
        "the smiley, the robot and the ZWJ heart on fire"
    );
    assert_eq!(
        ink(&colr)
            .filter(|d| matches!(d.shape, TextShape::Fill(_)))
            .count(),
        1,
        "\"Go \" in Inter"
    );

    let mut paints = vec![colr];
    let mut probes = Vec::new();
    for (name, family, y) in [
        (SBIX, "Test Bitmap Sbix", 90.0),
        (CBDT, "Test Bitmap Cbdt", 176.0),
    ] {
        let book = closed_book(&[name]);
        let (_, painted) = paint_with(
            &book,
            &style("\u{1F600}\u{2B50}\u{25A0}", font(family, 64.0, 400), white),
            (400.0, 86.0),
            (10.0, y),
            0.0,
        );
        let images: Vec<_> = ink(&painted)
            .filter_map(|d| match &d.shape {
                TextShape::Image { image, transform } => Some((Arc::clone(image), *transform)),
                _ => None,
            })
            .collect();
        assert_eq!(images.len(), 3, "{family}");
        for (image, transform) in &images {
            // drawn at its strike's size: one image pixel per canvas pixel
            assert_eq!((transform[0], transform[3]), (1.0, 1.0), "{family}");
            assert!(image.width > 0 && image.height > 0);
        }
        // the smiley's pixel (16, 16) is red, (47, 16) blue; the square's (20, 24) violet
        let at = |t: &[f32; 6], x: f32, y: f32| {
            (
                (t[0] * x + t[2] * y + t[4]) as u32,
                (t[1] * x + t[3] * y + t[5]) as u32,
            )
        };
        probes.push((at(&images[0].1, 16.5, 16.5), [230, 40, 20], family));
        probes.push((at(&images[0].1, 47.5, 16.5), [20, 90, 230], family));
        probes.push((at(&images[2].1, 20.5, 24.5), [110, 40, 220], family));
        paints.push(painted);
    }

    let (w, h) = (400, 264);
    let rgba = render(&paints, (w, h), [40, 44, 52]);
    for ((x, y), want, family) in probes {
        let got = pixel(&rgba, w, x, y);
        for c in 0..3 {
            assert!(
                got[c].abs_diff(want[c]) <= 6,
                "{family} at ({x}, {y}): {got:?} for {want:?}"
            );
        }
    }
    assert_golden("text_colour_emoji", w, h, &rgba, MIN_SSIM, MAX_MEAN_ABS);
}

#[test]
fn a_variable_face_draws_weights_100_to_900_as_instances() {
    let book = closed_book(&[INTER_VARIABLE]);
    let weights: Vec<u16> = (1..=9).map(|k| k * 100).collect();
    assert_eq!(book.weights("Inter"), weights);
    let sources = [
        (100, 1196.0),
        (400, 1210.0),
        (700, 1275.0),
        (800, 1301.0),
        (900, 1330.0),
    ];
    let mut widths = Vec::new();
    let mut paints = Vec::new();
    for (i, &w) in weights.iter().enumerate() {
        let f = font("Inter", 26.0, w);
        let drawn = face_for(&book, &f).unwrap();
        assert!(!drawn.bold, "{w}: an instance, not synthetic bold");
        if let Some((_, units)) = sources.iter().find(|(sw, _)| *sw == w) {
            let n = drawn.face.measure("n", 2048.0, 0.0);
            assert!(
                (n - units).abs() < 0.01,
                "{w}: 'n' advances {n}, not {units}"
            );
        }
        widths.push(measure_text(&drawn, &f, "Wnon", 0.0));
        let (_, painted) = paint_with(
            &book,
            &style(&format!("Weight {w} Wnon"), f, [240, 240, 240]),
            (300.0, 40.0),
            (10.0, 4.0 + 30.0 * i as f64),
            0.0,
        );
        paints.push(painted);
    }
    assert!(widths.windows(2).all(|p| p[0] < p[1]), "{widths:?}");
    let rgba = render(&paints, (300, 280), [16, 20, 28]);
    assert_golden(
        "text_variable_weights",
        300,
        280,
        &rgba,
        MIN_SSIM,
        MAX_MEAN_ABS,
    );
}

#[test]
fn turkish_letters_come_from_the_bundled_family_latin_ext_subset() {
    let root = fontsource_root();
    let book = BundledFontBook::load_from(&root, false);
    let ext_path = root.join("inter/files/inter-latin-ext-400-normal.woff");
    let ext = Face::from_woff(&std::fs::read(&ext_path).unwrap()).unwrap();
    let f = font("Inter", 40.0, 400);
    let text = "Kuş Ağaç İstanbul";
    let drawn = face_for(&book, &f).unwrap();
    let (shaped, chain) = shape_text(&drawn, &f, text, 0.0);
    let clusters = shaped.clusters();
    for ch in ['ş', 'ğ', 'İ'] {
        let at = text.find(ch).unwrap();
        let cluster = clusters.iter().find(|c| c.range.start == at).unwrap();
        let (run, glyph) = cluster.glyphs[0];
        let run = &shaped.runs[run];
        assert_ne!(run.face, 0, "{ch} is not in the latin subset");
        let face = &chain.drawn(run.face).face;
        assert!(!face.covers('a') && face.covers(ch));
        assert_eq!(Some(run.glyphs[glyph].id), ext.glyph_id(ch), "{ch}");
        let advance = cluster.x1 - cluster.x0;
        assert_eq!(advance, ext.measure(&ch.to_string(), 40.0, 0.0), "{ch}");
    }
    // the latin subset keeps what it has
    let at = text.find('ç').unwrap();
    let c = clusters.iter().find(|c| c.range.start == at).unwrap();
    assert_eq!(shaped.runs[c.glyphs[0].0].face, 0);
}

#[test]
fn fallback_faces_take_the_text_synthetic_bold_and_slant() {
    let text = "Go مرحبا";
    // no Inter 700: Inter 400 and the Arabic face both draw with synthetic bold, as one group
    let book = closed_book(&[INTER, ARABIC]);
    let (_, painted) = paint_with(
        &book,
        &style(text, font("Inter", 40.0, 700), [255; 3]),
        (400.0, 80.0),
        (0.0, 0.0),
        0.0,
    );
    let bold: Vec<&TextDraw> = ink(&painted)
        .filter(|d| matches!(d.shape, TextShape::Bold { .. }))
        .collect();
    assert_eq!(bold.len(), 1);
    assert_eq!(
        ink(&painted)
            .filter(|d| matches!(d.shape, TextShape::Fill(_)))
            .count(),
        0
    );
    let f = font("Inter", 40.0, 700);
    let drawn = face_for(&book, &f).unwrap();
    let (shaped, _) = shape_text(&drawn, &f, text, 0.0);
    let arabic = shaped.runs.iter().find(|r| r.rtl).unwrap();
    let TextShape::Bold { path, .. } = &bold[0].shape else {
        unreachable!()
    };
    assert!(
        points(path)
            .any(|p| f64::from(p[0]) > arabic.x + 2.0
                && f64::from(p[0]) < arabic.x + arabic.width - 2.0),
        "the Arabic outlines are in the bold group"
    );
    // a real Inter 700: Inter fills plainly, the Arabic face (400 only) with synthetic bold
    let book = closed_book(&[INTER, INTER_BOLD, ARABIC]);
    let (_, painted) = paint_with(
        &book,
        &style(text, font("Inter", 40.0, 700), [255; 3]),
        (400.0, 80.0),
        (0.0, 0.0),
        0.0,
    );
    assert_eq!(
        ink(&painted)
            .filter(|d| matches!(d.shape, TextShape::Fill(_)))
            .count(),
        1
    );
    assert_eq!(
        ink(&painted)
            .filter(|d| matches!(d.shape, TextShape::Bold { .. }))
            .count(),
        1
    );
    // italic slants the fallback face's glyphs as well
    let mut italic = font("Inter", 40.0, 400);
    italic.italic = true;
    let mut upright_style = style("مرحبا", font("Inter", 40.0, 400), [255; 3]);
    let (_, upright) = paint_with(&book, &upright_style, (400.0, 80.0), (0.0, 0.0), 0.0);
    upright_style.spans[0].font = italic;
    let (_, slanted) = paint_with(&book, &upright_style, (400.0, 80.0), (0.0, 0.0), 0.0);
    assert_ne!(outline_x_extent(&upright), outline_x_extent(&slanted));
}

fn fade_up() -> TextMotionSpec {
    TextMotionSpec {
        r#in: Some(TextMotionEffect {
            preset_id: TextMotionPresetId::FadeUp,
            duration_frames: 20.0,
            stagger_frames: 1.0,
            intensity: 1.0,
            order: TextMotionOrder::Forward,
            easing: TextMotionEasing::Linear,
            seed: 0.0,
            unit: Some(TextMotionUnit::Character),
            offset_frames: 0.0,
        }),
        out: None,
        r#loop: None,
    }
}

#[test]
fn text_motion_moves_fallback_runs_and_colour_glyphs_like_the_static_text() {
    let book = closed_book(&[INTER, ARABIC, EMOJI]);
    let still = style("Go مرحبا \u{1F600}!", font("Inter", 40.0, 400), [255; 3]);
    let mut moving = still.clone();
    moving.motion = Some(fade_up());
    let (_, static_paint) = paint_with(&book, &still, (500.0, 80.0), (10.0, 10.0), 0.0);
    // past the fade: every unit at rest
    let (_, rest) = paint_with(&book, &moving, (500.0, 80.0), (10.0, 10.0), 60.0);
    let (lo, hi) = outline_x_extent(&static_paint);
    let (mlo, mhi) = outline_x_extent(&rest);
    assert!(
        (lo - mlo).abs() < 0.05 && (hi - mhi).abs() < 0.05,
        "{lo}..{hi} vs {mlo}..{mhi}"
    );
    let still_emoji = colour_glyphs(&static_paint);
    let rest_emoji = colour_glyphs(&rest);
    assert_eq!((still_emoji.len(), rest_emoji.len()), (1, 1));
    let (still_top, still_bottom) = clip_y_extent(still_emoji[0].0);
    let (rest_top, rest_bottom) = clip_y_extent(rest_emoji[0].0);
    assert!(
        (still_top - rest_top).abs() < 0.05 && (still_bottom - rest_bottom).abs() < 0.05,
        "at rest the emoji is where the static text draws it"
    );
    // The emoji is the tenth character: with a stagger of a frame it fades in over frames 9 to 29, so at frame 19
    // it is halfway, below its place and partly transparent, while each other glyph draws on its own.
    let (_, mid) = paint_with(&book, &moving, (500.0, 80.0), (10.0, 10.0), 19.0);
    let mid_emoji = colour_glyphs(&mid);
    assert_eq!(mid_emoji.len(), 1);
    let (mid_top, mid_bottom) = clip_y_extent(mid_emoji[0].0);
    assert!(
        mid_top > still_top + 1.0 && mid_bottom > still_bottom + 1.0,
        "{mid_top}..{mid_bottom} rises to {still_top}..{still_bottom}"
    );
    assert!(
        mid_emoji[0].1 > 0.0 && mid_emoji[0].1 < 1.0,
        "{}",
        mid_emoji[0].1
    );
    let glyph_draws = ink(&mid)
        .filter(|d| matches!(d.shape, TextShape::Fill(_)))
        .count();
    assert!(
        glyph_draws >= 8,
        "each glyph draws on its own: {glyph_draws}"
    );
}

/// The colour glyphs `paint` draws (through a blur, if softened), with their alpha.
fn colour_glyphs(paint: &TextPaint) -> Vec<(&[ColorOp], f32)> {
    fn collect<'a>(draw: &'a TextDraw, out: &mut Vec<(&'a [ColorOp], f32)>) {
        match &draw.shape {
            TextShape::Color(ops) => out.push((ops, draw.color[3])),
            TextShape::Blur { draws, .. } => draws.iter().for_each(|d| collect(d, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    ink(paint).for_each(|d| collect(d, &mut out));
    out
}

fn clip_y_extent(ops: &[ColorOp]) -> (f32, f32) {
    ops.iter()
        .filter_map(|op| match op {
            ColorOp::PushClip(v) => Some(v),
            _ => None,
        })
        .flat_map(|v| points(v))
        .fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(p[1]), hi.max(p[1]))
        })
}

#[test]
fn inline_spans_shape_each_span_with_its_own_fallbacks() {
    let book = closed_book(&[INTER, ARABIC, CJK]);
    let mut s: TextStyle = style("Hi 你好", font("Inter", 32.0, 400), [255; 3]);
    s.inline = true;
    s.align = HAlign::Left;
    s.spans = vec![
        Span {
            text: "Hi ".into(),
            ..s.spans[0].clone()
        },
        Span {
            text: "你好".into(),
            color: [255, 200, 0],
            ..s.spans[0].clone()
        },
    ];
    let (laid, painted) = paint_with(&book, &s, (400.0, 60.0), (0.0, 0.0), 0.0);
    let runs = &laid.layout.lines[0].runs;
    assert_eq!(runs.len(), 2);
    let f: &Font = &runs[1].font;
    let drawn = face_for(&book, f).unwrap();
    assert_eq!(runs[1].width, measure_text(&drawn, f, "你好", 0.0));
    let fills: Vec<[f32; 4]> = ink(&painted)
        .filter(|d| matches!(d.shape, TextShape::Fill(_)))
        .map(|d| d.color)
        .collect();
    assert_eq!(fills.len(), 2);
    assert_eq!(fills[1][1], 200.0 / 255.0);
}
