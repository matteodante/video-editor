#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Lines of mixed scripts and directions, font fallback per grapheme cluster, variable faces, colour and bitmap
//! glyphs, all with the fonts in `tests/fonts/`.

use editor_text::{Face, FaceChain, Script, ShapedLine, Tag, shape_line};
use editor_types::text::{ColorBrush, ColorOp, PathVerb};
use std::sync::Arc;

fn font(name: &str) -> Face {
    let path = format!("{}/tests/fonts/{name}", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    Face::from_sfnt(bytes).unwrap_or_else(|e| panic!("{path}: {e}"))
}

const INTER: &str = "inter-latin-400.ttf";
const INTER_BOLD: &str = "inter-latin-700.ttf";
const INTER_EXT: &str = "inter-latin-ext-400.ttf";
const INTER_VARIABLE: &str = "inter-variable-latin.ttf";
const ARABIC: &str = "noto-sans-arabic-400.ttf";
const CJK: &str = "noto-sans-cjk-400.ttf";
const EMOJI: &str = "noto-color-emoji-colrv1.ttf";
const SBIX: &str = "test-bitmap-sbix.ttf";
const CBDT: &str = "test-bitmap-cbdt.ttf";

/// Face 0 first, then the others in order; each fallback asked is recorded.
struct Chain {
    faces: Vec<Face>,
    asked: Vec<(String, Script)>,
}

impl Chain {
    fn of(names: &[&str]) -> Chain {
        Chain {
            faces: names.iter().map(|n| font(n)).collect(),
            asked: Vec::new(),
        }
    }
}

impl FaceChain for Chain {
    fn face(&self, index: usize) -> &Face {
        &self.faces[index]
    }

    fn fallback(&mut self, cluster: &str, script: Script) -> Option<usize> {
        self.asked.push((cluster.to_owned(), script));
        (1..self.faces.len()).find(|&i| self.faces[i].covers_cluster(cluster))
    }
}

/// The face drawing the cluster that starts at byte `at`.
fn face_of(line: &ShapedLine, at: usize) -> usize {
    line.runs
        .iter()
        .find(|r| r.range.contains(&at))
        .unwrap_or_else(|| panic!("no run holds byte {at}"))
        .face
}

#[test]
fn text_the_primary_face_covers_shapes_exactly_as_face_glyphs_and_measure() {
    let latin = [
        "",
        " ",
        "a",
        "Hello World",
        "AV fi Typo",
        "fi ffl -> wave",
        "Typography  with  double spaces ",
        "\tTabbed\ttext",
        "Çöü ılık ÇÖÜ",
        "WAVE AVATAR To Ta Vo We LT",
        "1234.56 + 7/8 = ?",
        "--> <-- == {[()]} @#$%",
        "o\u{308}",
    ];
    let cjk = [
        "你好世界",
        "你好　世界",
        "新年快乐！",
        "测试：一、二、三？",
        "欢迎，我的电影。",
        "「片头」《片尾》",
    ];
    let cases: [(&str, &[&str]); 3] = [(INTER, &latin), (INTER_BOLD, &latin), (CJK, &cjk)];
    let mut checked = 0;
    for (name, texts) in cases {
        let mut chain = Chain::of(&[name]);
        for &text in texts {
            for size in [7.3, 9.0, 13.5, 24.0, 48.0, 96.0, 200.0] {
                for spacing in [0.0, 1.0, -0.5, 2.25, 6.0] {
                    let face = chain.faces[0].clone();
                    let line = shape_line(text, size, spacing, &mut chain);
                    let label = format!("{name} {text:?} {size} px, spacing {spacing}");
                    let expected = face.glyphs(text, size, spacing);
                    assert_eq!(
                        line.width.to_bits(),
                        face.measure(text, size, spacing).to_bits(),
                        "{label}"
                    );
                    if text.is_empty() {
                        assert!(line.runs.is_empty(), "{label}");
                        continue;
                    }
                    assert_eq!(line.runs.len(), 1, "{label}");
                    let run = &line.runs[0];
                    assert_eq!((run.face, run.rtl, run.x), (0, false, 0.0), "{label}");
                    assert_eq!(run.width.to_bits(), line.width.to_bits(), "{label}");
                    assert_eq!(run.glyphs.len(), expected.len(), "{label}");
                    for (got, want) in run.glyphs.iter().zip(&expected) {
                        assert_eq!(got.id, want.id, "{label}");
                        assert_eq!(got.x.to_bits(), want.x.to_bits(), "{label}");
                        assert_eq!(got.y.to_bits(), want.y.to_bits(), "{label}");
                    }
                    checked += 1;
                }
            }
        }
        assert!(chain.asked.is_empty(), "{name}: {:?}", chain.asked);
    }
    assert!(checked > 600);
}

#[test]
fn a_left_to_right_line_keeps_its_scripts_in_reading_order_and_reverses_arabic_inside_its_run() {
    let text = "Hello مرحبا 你好";
    let mut chain = Chain::of(&[INTER, ARABIC, CJK]);
    let line = shape_line(text, 32.0, 0.0, &mut chain);
    let arabic = text.find('م').unwrap();
    let han = text.find('你').unwrap();
    let runs: Vec<(usize, bool, &str)> = line
        .runs
        .iter()
        .map(|r| (r.face, r.rtl, &text[r.range.clone()]))
        .collect();
    assert_eq!(
        runs,
        vec![
            (0, false, "Hello "),
            (1, true, "مرحبا"),
            (1, false, " "),
            (2, false, "你好"),
        ]
    );
    // runs abut, left to right, and add up to the line
    let mut x = 0f32;
    for run in &line.runs {
        assert_eq!(run.x, f64::from(x));
        x += run.width as f32;
    }
    assert_eq!(line.width, f64::from(x));
    // inside the right-to-left run the first letter read is the rightmost
    let rtl = &line.runs[1];
    assert!(rtl.glyphs.windows(2).all(|w| w[0].cluster >= w[1].cluster));
    assert_eq!(rtl.glyphs.last().unwrap().cluster, arabic);
    // clusters in reading order: the Arabic ones move left as reading goes on, the Han ones right
    let clusters = line.clusters();
    let starts: Vec<usize> = clusters.iter().map(|c| c.range.start).collect();
    let mut sorted = starts.clone();
    sorted.sort_unstable();
    assert_eq!(starts, sorted);
    assert_eq!(clusters.last().unwrap().range.end, text.len());
    let arabic_x: Vec<f64> = clusters
        .iter()
        .filter(|c| c.range.start >= arabic && c.range.start < han - 1)
        .map(|c| c.x0)
        .collect();
    assert_eq!(arabic_x.len(), 5);
    assert!(arabic_x.windows(2).all(|w| w[0] > w[1]), "{arabic_x:?}");
    let han_x: Vec<f64> = clusters
        .iter()
        .filter(|c| c.range.start >= han)
        .map(|c| c.x0)
        .collect();
    assert!(han_x.windows(2).all(|w| w[0] < w[1]), "{han_x:?}");
    for c in &clusters {
        assert!(c.x1 >= c.x0, "{c:?}");
        assert!(!c.glyphs.is_empty(), "{c:?}");
    }
}

#[test]
fn a_right_to_left_line_puts_its_embedded_left_to_right_text_left_of_the_arabic() {
    let text = "مرحبا Hello 你好";
    let mut chain = Chain::of(&[INTER, ARABIC, CJK]);
    let line = shape_line(text, 32.0, 0.0, &mut chain);
    let runs: Vec<(usize, bool, &str)> = line
        .runs
        .iter()
        .map(|r| (r.face, r.rtl, &text[r.range.clone()]))
        .collect();
    assert_eq!(
        runs,
        vec![
            (0, false, "Hello "),
            (2, false, "你好"),
            (1, true, "مرحبا "),
        ]
    );
}

#[test]
fn clusters_go_to_the_face_of_their_script_and_common_ones_stay_with_it() {
    let mut chain = Chain::of(&[INTER, ARABIC, INTER_EXT, EMOJI]);
    // Arabic words and the space between them in the Arabic face; the Latin around them in the own face
    let text = "Go مرحبا بالعالم now";
    let line = shape_line(text, 24.0, 0.0, &mut chain);
    let space = text.find(" ب").unwrap();
    assert_eq!(face_of(&line, text.find('م').unwrap()), 1);
    assert_eq!(face_of(&line, space), 1);
    assert_eq!(face_of(&line, text.find("now").unwrap()), 0);
    assert_eq!(
        face_of(&line, 2),
        0,
        "the space after a Latin word stays Latin"
    );

    // "s" + U+0327 composes to "ş", which only the latin-ext subset has: one cluster, drawn there whole
    let text = "Kus\u{327}";
    let line = shape_line(text, 24.0, 0.0, &mut chain);
    assert_eq!(face_of(&line, 2), 2);
    let clusters = line.clusters();
    assert_eq!(clusters.len(), 3);
    assert_eq!(clusters[2].range, 2..text.len());
    // a mark no face has stays in its grapheme, drawn by the own face
    let text = "e\u{301}x";
    let line = shape_line(text, 24.0, 0.0, &mut chain);
    assert_eq!(line.clusters()[0].range, 0..3);
    assert_eq!(line.runs.len(), 1);
    assert_eq!(line.runs[0].face, 0);
    // "o" + U+0308 composes to "ö", which the own face has
    let line = shape_line("o\u{308}", 24.0, 0.0, &mut chain);
    assert_eq!(line.runs[0].face, 0);
    assert_eq!(line.runs[0].glyphs.len(), 1);

    // an emoji ZWJ sequence and an emoji with U+FE0F are single clusters of the emoji face; the text after an emoji
    // goes back to the own face
    for text in [
        "a\u{2764}\u{200D}\u{1F525}b",
        "a\u{2764}\u{FE0F}\u{200D}\u{1F525}b",
        "a\u{1F44D}\u{FE0F}b",
        "a\u{1F600} 2024",
    ] {
        let line = shape_line(text, 24.0, 0.0, &mut chain);
        let emoji_end = text
            .char_indices()
            .rev()
            .find(|(_, c)| u32::from(*c) >= 0x2000)
            .unwrap();
        let emoji_end = emoji_end.0 + emoji_end.1.len_utf8();
        let clusters = line.clusters();
        assert_eq!(clusters[1].range, 1..emoji_end, "{text:?}");
        assert_eq!(face_of(&line, 1), 3, "{text:?}");
        assert_eq!(face_of(&line, emoji_end), 0, "{text:?}");
        assert!(
            line.runs.iter().all(|r| r.glyphs.iter().all(|g| g.id != 0)),
            "{text:?}"
        );
    }
    // the ZWJ sequence draws as the font's one ligature glyph
    let line = shape_line("\u{2764}\u{FE0F}\u{200D}\u{1F525}", 24.0, 0.0, &mut chain);
    let ids: Vec<u32> = line
        .runs
        .iter()
        .flat_map(|r| r.glyphs.iter().map(|g| g.id))
        .collect();
    assert_eq!(ids, vec![6]);
}

#[test]
fn a_chain_that_covers_the_text_draws_no_notdef() {
    let mut chain = Chain::of(&[INTER, ARABIC, CJK, EMOJI, INTER_EXT]);
    for text in [
        "Hello مرحبا 你好 \u{1F600} Kuş İstanbul ğ",
        "مرحبا بالعالم ١٢٣ (test) 新年快乐！",
        "\u{1F916}\u{1F308} 字幕标题 (Çöü)",
    ] {
        let line = shape_line(text, 40.0, 1.5, &mut chain);
        for run in &line.runs {
            for g in &run.glyphs {
                assert_ne!(
                    g.id, 0,
                    "{text:?}: .notdef at byte {} in face {}",
                    g.cluster, run.face
                );
            }
        }
        // every byte belongs to exactly one run
        let mut ranges: Vec<_> = line.runs.iter().map(|r| r.range.clone()).collect();
        ranges.sort_by_key(|r| r.start);
        assert_eq!(ranges.first().unwrap().start, 0);
        assert_eq!(ranges.last().unwrap().end, text.len());
        assert!(ranges.windows(2).all(|w| w[0].end == w[1].start));
    }
}

#[test]
fn arabic_letters_take_their_joining_forms() {
    let mut chain = Chain::of(&[ARABIC]);
    let ids = |chain: &mut Chain, text: &str| -> Vec<u32> {
        shape_line(text, 32.0, 0.0, chain).runs[0]
            .glyphs
            .iter()
            .map(|g| g.id)
            .collect()
    };
    let isolated = ids(&mut chain, "ب");
    let word = ids(&mut chain, "ببب");
    let joined: std::collections::BTreeSet<u32> = word
        .iter()
        .copied()
        .filter(|id| !isolated.contains(id))
        .collect();
    assert_eq!(joined.len(), 3, "isolated {isolated:?}, joined {word:?}");
}

#[test]
fn letter_spacing_goes_after_every_character_of_a_right_to_left_run() {
    let mut chain = Chain::of(&[ARABIC]);
    let plain = shape_line("مرحبا", 32.0, 0.0, &mut chain);
    let spaced = shape_line("مرحبا", 32.0, 3.0, &mut chain);
    assert!((spaced.width - plain.width - 15.0).abs() < 1e-3);
}

fn wght(value: f32) -> [(Tag, f32); 1] {
    [(Tag::new(b"wght"), value)]
}

fn outline_of(face: &Face, ch: char) -> Vec<PathVerb> {
    let mut out = Vec::new();
    let glyph = face.glyph_id(ch).unwrap();
    face.outline(glyph, 100.0, (0.0, 0.0), [1.0, 0.0, 0.0, 1.0], &mut out);
    out
}

#[test]
fn a_variable_face_changes_advances_and_outlines_with_its_weight() {
    let face = font(INTER_VARIABLE);
    let axes = face.axes();
    assert_eq!(axes.len(), 1);
    assert_eq!(axes[0].tag, Tag::new(b"wght"));
    assert_eq!(
        (axes[0].min, axes[0].default, axes[0].max),
        (100.0, 400.0, 900.0)
    );
    // at a size of one em each advance is the font's own, in font units
    let table = [
        (100.0, [1196.0, 1186.0, 1902.0, 752.0]),
        (400.0, [1210.0, 1228.0, 2018.0, 833.0]),
        (700.0, [1275.0, 1256.0, 2125.0, 883.0]),
        (800.0, [1301.0, 1268.0, 2168.0, 904.0]),
        (900.0, [1330.0, 1280.0, 2216.0, 926.0]),
    ];
    for (weight, advances) in table {
        let instance = face.instance(&wght(weight));
        for (ch, want) in ['n', 'o', 'W', '1'].into_iter().zip(advances) {
            let got = instance.measure(&ch.to_string(), 2048.0, 0.0);
            assert!(
                (got - want).abs() < 0.01,
                "wght {weight} {ch:?}: {got} for {want}"
            );
        }
    }
    // the default location is the face itself
    let default = face.instance(&wght(400.0));
    for text in ["Hello World", "AV fi Typo"] {
        assert_eq!(
            default.glyphs(text, 37.0, 0.5),
            face.glyphs(text, 37.0, 0.5)
        );
        assert_eq!(
            default.measure(text, 37.0, 0.5).to_bits(),
            face.measure(text, 37.0, 0.5).to_bits()
        );
    }
    assert_eq!(outline_of(&default, 'n'), outline_of(&face, 'n'));
    // a weight outside the axis clamps to its end
    assert_eq!(
        face.instance(&wght(1000.0)).measure("n", 2048.0, 0.0),
        face.instance(&wght(900.0)).measure("n", 2048.0, 0.0)
    );
    let thin = outline_of(&face.instance(&wght(100.0)), 'n');
    let black = outline_of(&face.instance(&wght(900.0)), 'n');
    assert_eq!(thin.len(), black.len());
    assert_ne!(thin, black);
    // the black stem is wider: the outline's leftmost and rightmost points spread further
    let span = |verbs: &[PathVerb]| {
        let xs: Vec<f32> = verbs
            .iter()
            .filter_map(|v| match v {
                PathVerb::Move(p) | PathVerb::Line(p) => Some(p[0]),
                PathVerb::Quad(_, p) | PathVerb::Cubic(_, _, p) => Some(p[0]),
                PathVerb::Close => None,
            })
            .collect();
        xs.iter().copied().fold(f32::MIN, f32::max) - xs.iter().copied().fold(f32::MAX, f32::min)
    };
    assert!(
        span(&black) > span(&thin) + 1.0,
        "{} vs {}",
        span(&black),
        span(&thin)
    );
}

fn clip_points(ops: &[ColorOp]) -> Vec<[f32; 2]> {
    ops.iter()
        .filter_map(|op| match op {
            ColorOp::PushClip(path) => Some(path),
            _ => None,
        })
        .flatten()
        .filter_map(|v| match v {
            PathVerb::Move(p) | PathVerb::Line(p) => Some(*p),
            PathVerb::Quad(_, p) | PathVerb::Cubic(_, _, p) => Some(*p),
            PathVerb::Close => None,
        })
        .collect()
}

#[test]
fn a_colr_v1_emoji_flattens_to_clips_and_gradients_in_canvas_space() {
    let face = font(EMOJI);
    let robot = face.glyph_id('\u{1F916}').unwrap();
    assert!(face.has_color_glyph(robot));
    let (size, origin) = (64.0, (10.0, 80.0));
    let ops = face
        .color_glyph(
            robot,
            size,
            origin,
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
        )
        .unwrap();
    let count = |f: &dyn Fn(&ColorOp) -> bool| ops.iter().filter(|op| f(op)).count();
    let pushes = count(&|op| matches!(op, ColorOp::PushClip(_)));
    assert!(pushes >= 15);
    assert_eq!(pushes, count(&|op| matches!(op, ColorOp::PopClip)));
    assert_eq!(
        count(&|op| matches!(op, ColorOp::PushLayer(_))),
        count(&|op| matches!(op, ColorOp::PopLayer))
    );
    assert_eq!(
        count(&|op| matches!(op, ColorOp::Fill(ColorBrush::Linear { .. }))),
        8
    );
    assert_eq!(
        count(&|op| matches!(op, ColorOp::Fill(ColorBrush::Radial { .. }))),
        2
    );
    assert_eq!(
        count(&|op| matches!(op, ColorOp::Fill(ColorBrush::Solid(_)))),
        5
    );
    // the glyph sits on the baseline at the origin, one em wide, above the baseline (y grows down)
    let points = clip_points(&ops);
    let (xs, ys): (Vec<f32>, Vec<f32>) = points.iter().map(|p| (p[0], p[1])).unzip();
    let (min_x, max_x) = (
        xs.iter().copied().fold(f32::MAX, f32::min),
        xs.iter().copied().fold(f32::MIN, f32::max),
    );
    let (min_y, max_y) = (
        ys.iter().copied().fold(f32::MAX, f32::min),
        ys.iter().copied().fold(f32::MIN, f32::max),
    );
    let advance = face.measure("\u{1F916}", size, 0.0) as f32;
    assert!(
        min_x >= 10.0 && max_x <= 10.0 + advance,
        "{min_x}..{max_x} for {advance}"
    );
    assert!(
        min_y >= 80.0 - 64.0 && max_y <= 80.0 + 20.0,
        "{min_y}..{max_y}"
    );
    assert!(ys.iter().sum::<f32>() / ys.len() as f32 <= 80.0 - 16.0);
    // a gradient's brush space is the glyph's font units mapped to the canvas, flipped
    for op in &ops {
        if let ColorOp::Fill(
            ColorBrush::Linear { transform, .. } | ColorBrush::Radial { transform, .. },
        ) = op
        {
            assert!(transform[3] < 0.0 || transform[2] < 0.0, "{transform:?}");
        }
    }
    // a solid glyph keeps palette 0's colours, opaque
    let thumbs = face
        .color_glyph(
            face.glyph_id('\u{1F44D}').unwrap(),
            size,
            origin,
            [1.0, 0.0, 0.0, 1.0],
            [0.0; 4],
        )
        .unwrap();
    for op in &thumbs {
        if let ColorOp::Fill(brush) = op {
            let ColorBrush::Solid(color) = brush else {
                panic!("{brush:?}");
            };
            assert!(color[3] > 0.0, "{color:?}");
        }
    }
    // an outline glyph has no paint
    assert!(
        font(INTER)
            .color_glyph(36, size, origin, [1.0, 0.0, 0.0, 1.0], [0.0; 4])
            .is_none()
    );
}

fn pixel(image: &editor_types::text::TextImage, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * image.width + x) * 4) as usize;
    image.rgba[at..at + 4].try_into().unwrap()
}

fn premultiplied(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    let m = |c: u8| (f32::from(c) * f32::from(a) / 255.0).round() as u8;
    [m(r), m(g), m(b), a]
}

fn assert_near(got: [u8; 4], want: [u8; 4], label: &str) {
    for (g, w) in got.iter().zip(want) {
        assert!(g.abs_diff(w) <= 1, "{label}: {got:?} for {want:?}");
    }
}

fn map(m: &[f32; 6], x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// Each probe: character, size, the image's size, where its top-left corner lands from the origin (100, 200),
/// its scale, and pixels with their straight RGBA.
type Probe = (
    char,
    f64,
    (u32, u32),
    (f32, f32),
    f32,
    &'static [((u32, u32), [u8; 4])],
);

fn check_bitmaps(name: &str, probes: &[Probe]) {
    let face = font(name);
    assert!(face.has_bitmaps());
    for &(ch, size, (w, h), (left, top), scale, pixels) in probes {
        let label = format!("{name} U+{:04X} at {size} px", u32::from(ch));
        let glyph = face.glyph_id(ch).unwrap();
        let (image, m) = face
            .bitmap_glyph(glyph, size, (100.0, 200.0), [1.0, 0.0, 0.0, 1.0])
            .unwrap_or_else(|| panic!("{label}: no bitmap"));
        assert_eq!((image.width, image.height), (w, h), "{label}");
        assert_eq!(image.rgba.len(), (w * h * 4) as usize, "{label}");
        let corner = map(&m, 0.0, 0.0);
        assert!(
            (corner.0 - (100.0 + left)).abs() < 1e-3 && (corner.1 - (200.0 - top)).abs() < 1e-3,
            "{label}: {corner:?}"
        );
        let far = map(&m, w as f32, h as f32);
        let want = (
            100.0 + left + w as f32 * scale,
            200.0 - top + h as f32 * scale,
        );
        assert!(
            (far.0 - want.0).abs() < 1e-3 && (far.1 - want.1).abs() < 1e-3,
            "{label}: {far:?} for {want:?}"
        );
        for &((x, y), [r, g, b, a]) in pixels {
            assert_near(
                pixel(&image, x, y),
                premultiplied(r, g, b, a),
                &format!("{label} ({x}, {y})"),
            );
        }
        // decoded once: the same image comes back, with a content id
        let (again, _) = face
            .bitmap_glyph(glyph, size, (0.0, 0.0), [1.0, 0.0, 0.0, 1.0])
            .unwrap();
        assert!(Arc::ptr_eq(&image, &again), "{label}");
    }
    let ids: std::collections::BTreeSet<u64> = ['\u{1F600}', '\u{2B50}', '\u{25A0}']
        .iter()
        .map(|&ch| {
            face.bitmap_glyph(
                face.glyph_id(ch).unwrap(),
                64.0,
                (0.0, 0.0),
                [1.0, 0.0, 0.0, 1.0],
            )
            .unwrap()
            .0
            .id
        })
        .collect();
    assert_eq!(ids.len(), 3);
}

const FACE_64: &[((u32, u32), [u8; 4])] = &[
    ((16, 16), [230, 40, 20, 255]),
    ((47, 16), [20, 90, 230, 255]),
    ((32, 47), [250, 210, 30, 255]),
    ((2, 2), [0, 0, 0, 0]),
];
const STAR_64: &[((u32, u32), [u8; 4])] = &[
    ((32, 16), [255, 140, 0, 255]),
    ((16, 47), [30, 160, 80, 128]),
    ((47, 47), [200, 30, 160, 255]),
    ((61, 61), [0, 0, 0, 0]),
];
const SQUARE_64: &[((u32, u32), [u8; 4])] = &[
    ((4, 4), [255, 255, 255, 255]),
    ((20, 24), [110, 40, 220, 255]),
    ((35, 43), [0, 0, 0, 255]),
];

#[test]
fn sbix_bitmaps_land_where_their_bottom_left_origin_puts_them() {
    check_bitmaps(
        SBIX,
        &[
            ('\u{1F600}', 64.0, (64, 64), (0.0, 56.0), 1.0, FACE_64),
            ('\u{2B50}', 64.0, (64, 64), (0.0, 56.0), 1.0, STAR_64),
            ('\u{25A0}', 64.0, (40, 48), (12.0, 52.0), 1.0, SQUARE_64),
            (
                '\u{1F600}',
                128.0,
                (128, 128),
                (0.0, 112.0),
                1.0,
                &[
                    ((32, 32), [230, 40, 20, 255]),
                    ((94, 32), [20, 90, 230, 255]),
                    ((4, 4), [0, 0, 0, 0]),
                ],
            ),
            (
                '\u{25A0}',
                128.0,
                (80, 96),
                (24.0, 104.0),
                1.0,
                &[((40, 48), [110, 40, 220, 255])],
            ),
            // the strike nearest at or above the size, scaled down
            ('\u{1F600}', 32.0, (64, 64), (0.0, 28.0), 0.5, FACE_64),
            (
                '\u{25A0}',
                100.0,
                (80, 96),
                (18.75, 81.25),
                0.781_25,
                &[((70, 86), [0, 0, 0, 255])],
            ),
        ],
    );
}

#[test]
fn cbdt_bitmaps_land_where_their_top_left_origin_puts_them() {
    check_bitmaps(
        CBDT,
        &[
            ('\u{1F600}', 64.0, (64, 64), (0.0, 56.0), 1.0, FACE_64),
            ('\u{2B50}', 64.0, (64, 64), (0.0, 56.0), 1.0, STAR_64),
            ('\u{25A0}', 64.0, (40, 48), (12.0, 52.0), 1.0, SQUARE_64),
            // past the largest strike, that strike scaled up
            ('\u{25A0}', 128.0, (40, 48), (24.0, 104.0), 2.0, SQUARE_64),
        ],
    );
}

#[test]
fn faces_without_colour_glyphs_have_no_bitmaps_or_paint() {
    let emoji = font(EMOJI);
    assert!(!emoji.has_bitmaps());
    assert!(
        emoji
            .bitmap_glyph(2, 64.0, (0.0, 0.0), [1.0, 0.0, 0.0, 1.0])
            .is_none()
    );
    let sbix = font(SBIX);
    assert!(!sbix.has_color_glyph(2));
}
