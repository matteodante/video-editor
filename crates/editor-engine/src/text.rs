use editor_core::compose::TextFrame;
use editor_core::text::{Font, Measurer, TextStyle};
use editor_core::text_motion::{
    GlyphMotionContext, GlyphMotionState, evaluate_glyph_motion, get_active_slot,
    segment_text_units,
};
use editor_text::{Face, FaceChain, Script, ShapedLine, shape_line};
use editor_types::text::{PathVerb, Shadow, TextDraw, TextPaint, TextShape};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

const ITALIC_SLANT: f64 = 0.25;

/// Faces for the grapheme clusters a font cannot draw.
pub trait Fallbacks: Send + Sync {
    /// A face (with its synthetic bold for `font`'s weight) drawing the whole grapheme `cluster`, of `script`, which
    /// `font`'s own face cannot draw. `context` is the text being shaped: kana or hangul in it pick a Japanese or
    /// Korean face for Han.
    fn fallback(&self, font: &Font, cluster: &str, script: Script, context: &str) -> Option<Drawn>;
}

pub trait FontBook {
    fn weights(&self, family: &str) -> Vec<u16>;
    fn face(&self, family: &str, weight: u16) -> Option<Arc<Face>>;
    /// Where the faces this book gives find the clusters they lack; none, and they draw `.notdef`.
    fn fallbacks(&self) -> Option<Arc<dyn Fallbacks>> {
        None
    }
}

pub fn chosen_weight(available: &[u16], asked: u16) -> Option<(u16, bool)> {
    let up = |from: u16, to: u16| {
        available
            .iter()
            .copied()
            .filter(|w| (from..=to).contains(w))
            .min()
    };
    let down = |below: u16| available.iter().copied().filter(|&w| w < below).max();
    let chosen = if available.contains(&asked) {
        Some(asked)
    } else if (400..=500).contains(&asked) {
        up(asked, 500)
            .or_else(|| down(asked))
            .or_else(|| up(501, u16::MAX))
    } else if asked > 500 {
        up(asked, u16::MAX).or_else(|| down(asked))
    } else {
        down(asked).or_else(|| up(asked, u16::MAX))
    }?;
    Some((chosen, asked >= 600 && chosen < 600))
}

#[derive(Clone)]
pub struct Drawn {
    pub face: Arc<Face>,
    pub bold: bool,
    /// Faces for the clusters `face` lacks.
    pub fallbacks: Option<Arc<dyn Fallbacks>>,
}

pub fn fake_bold_width(size: f64) -> f64 {
    let s = if size <= 9.0 {
        1.0 / 24.0
    } else if size >= 36.0 {
        1.0 / 32.0
    } else {
        1.0 / 24.0 + (1.0 / 32.0 - 1.0 / 24.0) * (size - 9.0) / 27.0
    };
    size * s
}

fn warn_missing_family(family: &str) {
    static WARNED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let set = WARNED.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = set.lock()
        && guard.insert(family.to_owned())
    {
        eprintln!("[fonts] missing font family `{family}`; falling back to `Inter`");
    }
}

fn lookup_exact(book: &dyn FontBook, family: &str, requested_weight: u16) -> Option<Drawn> {
    let weights = book.weights(family);
    let (weight, synthetic) = chosen_weight(&weights, requested_weight)?;
    let face = book.face(family, weight)?;
    Some(Drawn {
        face,
        bold: synthetic,
        fallbacks: book.fallbacks(),
    })
}

pub fn face_for(book: &dyn FontBook, font: &Font) -> Result<Drawn, String> {
    if let Some(drawn) = lookup_exact(book, &font.family, font.weight) {
        return Ok(drawn);
    }
    if font.family != "Inter" {
        warn_missing_family(&font.family);
        if let Some(fallback) = lookup_exact(book, "Inter", font.weight) {
            return Ok(fallback);
        }
    }
    Err(format!(
        "the family {} (and fallback Inter) has no face loaded",
        font.family
    ))
}

/// The faces a text draws with: its own (index 0), then the fallbacks its clusters needed, each with its synthetic
/// bold.
pub struct Chain<'a> {
    font: &'a Font,
    context: &'a str,
    faces: Vec<Drawn>,
}

impl<'a> Chain<'a> {
    pub fn new(drawn: &Drawn, font: &'a Font, context: &'a str) -> Chain<'a> {
        Chain {
            font,
            context,
            faces: vec![drawn.clone()],
        }
    }

    pub fn drawn(&self, index: usize) -> &Drawn {
        &self.faces[index]
    }
}

impl FaceChain for Chain<'_> {
    fn face(&self, index: usize) -> &Face {
        &self.faces[index].face
    }

    fn fallback(&mut self, cluster: &str, script: Script) -> Option<usize> {
        let found =
            self.faces[0]
                .fallbacks
                .as_ref()?
                .fallback(self.font, cluster, script, self.context)?;
        let known = self
            .faces
            .iter()
            .position(|d| Arc::ptr_eq(&d.face, &found.face) && d.bold == found.bold);
        Some(known.unwrap_or_else(|| {
            self.faces.push(found);
            self.faces.len() - 1
        }))
    }
}

/// `text` in `font` shaped as one line (BiDi, a face per grapheme cluster), with the faces it drew with. Measuring and
/// painting both shape through here, so a text's measured width is the advance its glyphs are drawn with.
pub fn shape_text<'a>(
    drawn: &Drawn,
    font: &'a Font,
    text: &'a str,
    letter_spacing: f64,
) -> (ShapedLine, Chain<'a>) {
    let mut chain = Chain::new(drawn, font, text);
    let line = shape_line(text, font.size, letter_spacing, &mut chain);
    (line, chain)
}

/// The width of `text` in `font` as [`shape_text`] lays it out.
pub fn measure_text(drawn: &Drawn, font: &Font, text: &str, letter_spacing: f64) -> f64 {
    shape_text(drawn, font, text, letter_spacing).0.width
}

pub struct Faces<'f> {
    pub by_font: &'f dyn Fn(&Font) -> Option<Drawn>,
}

impl Measurer for Faces<'_> {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
        (self.by_font)(font).map_or(f64::NAN, |d| measure_text(&d, font, text, letter_spacing))
    }

    fn metrics(&self, font: &Font) -> (f64, f64) {
        (self.by_font)(font).map_or((f64::NAN, f64::NAN), |d| d.face.metrics(font.size))
    }
}

fn transformed_rect_verbs(
    rect: [f32; 4],
    radius: f32,
    [a, b, c, d, e, f]: [f64; 6],
) -> Vec<PathVerb> {
    let [x, y, w, h] = rect.map(f64::from);
    let at = |px: f64, py: f64| [(a * px + c * py + e) as f32, (b * px + d * py + f) as f32];
    let r = f64::from(radius).max(0.0).min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        return vec![
            PathVerb::Move(at(x, y)),
            PathVerb::Line(at(x + w, y)),
            PathVerb::Line(at(x + w, y + h)),
            PathVerb::Line(at(x, y + h)),
            PathVerb::Close,
        ];
    }
    const K: f64 = 0.5522847498307936;
    let kr = K * r;
    vec![
        PathVerb::Move(at(x + r, y)),
        PathVerb::Line(at(x + w - r, y)),
        PathVerb::Cubic(
            at(x + w - r + kr, y),
            at(x + w, y + r - kr),
            at(x + w, y + r),
        ),
        PathVerb::Line(at(x + w, y + h - r)),
        PathVerb::Cubic(
            at(x + w, y + h - r + kr),
            at(x + w - r + kr, y + h),
            at(x + w - r, y + h),
        ),
        PathVerb::Line(at(x + r, y + h)),
        PathVerb::Cubic(
            at(x + r - kr, y + h),
            at(x, y + h - r + kr),
            at(x, y + h - r),
        ),
        PathVerb::Line(at(x, y + r)),
        PathVerb::Cubic(at(x, y + r - kr), at(x + r - kr, y), at(x + r, y)),
        PathVerb::Close,
    ]
}

fn colour([r, g, b]: [u8; 3], opacity: f64) -> [f32; 4] {
    let c = |v: u8| f32::from(v) / 255.0;
    [c(r), c(g), c(b), opacity as f32]
}

/// A text's glyphs as drawn: outlines grouped by synthetic bold (the text's own face's group first, there even when
/// empty, then a group for each other bold width a fallback face needs), and colour glyphs as shapes of their own.
struct Ink {
    fills: Vec<(Option<f64>, Vec<PathVerb>)>,
    colored: Vec<TextShape>,
}

impl Ink {
    /// Every outline, for the stroke.
    fn outlines(&self) -> Vec<PathVerb> {
        match self.fills.as_slice() {
            [(_, verbs)] => verbs.clone(),
            groups => groups.iter().flat_map(|(_, v)| v.iter().copied()).collect(),
        }
    }

    fn fill_shapes(self) -> (Vec<TextShape>, Vec<TextShape>) {
        let fills = self
            .fills
            .into_iter()
            .enumerate()
            .filter(|(i, (_, verbs))| *i == 0 || !verbs.is_empty())
            .map(|(_, (bold, path))| match bold {
                Some(width) => TextShape::Bold {
                    path,
                    width: width as f32,
                },
                None => TextShape::Fill(path),
            })
            .collect();
        (fills, self.colored)
    }
}

/// The colour glyph (`COLR`, else a colour bitmap) of `glyph`, placed as [`Face::outline`] places an outline.
fn colour_glyph(
    face: &Face,
    glyph: u32,
    size: f64,
    origin: (f64, f64),
    shape: [f64; 4],
    foreground: [f32; 4],
) -> Option<TextShape> {
    if let Some(ops) = face.color_glyph(glyph, size, origin, shape, foreground) {
        return Some(TextShape::Color(ops));
    }
    face.bitmap_glyph(glyph, size, origin, shape)
        .map(|(image, transform)| TextShape::Image { image, transform })
}

/// The pen position and glyph shape (slant, then the layer's turn) of a glyph at `(lx, ly)`.
fn glyph_place(
    (lx, ly): (f64, f64),
    slant: f64,
    turn_mat: Option<[f64; 6]>,
) -> ((f64, f64), [f64; 4]) {
    match turn_mat {
        None => ((lx, ly), [1.0, 0.0, -slant, 1.0]),
        Some([a, b, c, d, e, f]) => (
            (a * lx + c * ly + e, b * lx + d * ly + f),
            [a, b, c - a * slant, d - b * slant],
        ),
    }
}

/// `text` shaped and drawn from `(from, y)`: each run in its face, outlines slanted for italic and turned with the
/// layer, colour glyphs in `foreground` (straight RGBA) where a palette asks for the text's colour.
#[allow(clippy::too_many_arguments)]
fn ink_text(
    drawn: &Drawn,
    font: &Font,
    letter_spacing: f64,
    text: &str,
    from: f64,
    y: f64,
    turn_mat: Option<[f64; 6]>,
    foreground: [f32; 4],
) -> Ink {
    let slant = if font.italic { ITALIC_SLANT } else { 0.0 };
    let bold_of = |d: &Drawn| d.bold.then(|| fake_bold_width(font.size));
    let mut fills = vec![(bold_of(drawn), Vec::new())];
    let mut colored = Vec::new();
    let (line, chain) = shape_text(drawn, font, text, letter_spacing);
    for run in &line.runs {
        let run_face = chain.drawn(run.face);
        let bold = bold_of(run_face);
        let group = fills
            .iter()
            .position(|(b, _)| *b == bold)
            .unwrap_or_else(|| {
                fills.push((bold, Vec::new()));
                fills.len() - 1
            });
        let face = &run_face.face;
        let colour_face = face.has_color_glyphs();
        for g in &run.glyphs {
            let (origin, shape) = glyph_place((from + g.x, y + g.y), slant, turn_mat);
            if colour_face
                && let Some(shape) = colour_glyph(face, g.id, font.size, origin, shape, foreground)
            {
                colored.push(shape);
                continue;
            }
            face.outline(g.id, font.size, origin, shape, &mut fills[group].1);
        }
    }
    Ink { fills, colored }
}

fn opaque([r, g, b]: [u8; 3]) -> [f32; 4] {
    colour([r, g, b], 1.0)
}

pub fn paint(
    frame: &TextFrame,
    style: &TextStyle,
    faces: &dyn Fn(&Font) -> Option<Drawn>,
) -> Result<TextPaint, String> {
    let (left, top) = frame.origin;
    let mut draws = Vec::new();
    if let (Some([r, g, bl, a]), Some(b)) = (style.background, frame.layout.background) {
        let c = colour([r, g, bl], frame.opacity);
        draws.push(TextDraw {
            shape: TextShape::Rect {
                rect: [
                    (left + b.x) as f32,
                    (top + b.y) as f32,
                    b.width as f32,
                    b.height as f32,
                ],
                radius: b.radius as f32,
            },
            color: [c[0], c[1], c[2], c[3] * f32::from(a) / 255.0],
            shadow: None,
        });
    }
    let shadow = style
        .shadow
        .filter(|s| (s.blur > 0.0 || s.offset_x != 0.0 || s.offset_y != 0.0) && s.color[3] > 0)
        .map(|s| {
            let [r, g, b, a] = s.color;
            let c = colour([r, g, b], frame.opacity);
            (
                Shadow {
                    blur: s.blur as f32,
                    offset: [s.offset_x as f32, s.offset_y as f32],
                },
                [c[0], c[1], c[2], c[3] * f32::from(a) / 255.0],
            )
        });
    if let Some(spec) = &style.motion {
        let line_texts: Vec<&str> = frame.layout.lines.iter().map(|l| l.text.as_str()).collect();
        if let Some((_slot, effect)) = get_active_slot(
            spec,
            frame.relative_frame,
            frame.duration_in_frames,
            &line_texts,
        ) {
            return paint_with_motion(frame, style, spec, effect, faces, draws, shadow);
        }
    }

    let mut shadow_draws = Vec::new();
    let mut ink_draws = Vec::new();
    let push = |shadow_draws: &mut Vec<TextDraw>,
                ink_draws: &mut Vec<TextDraw>,
                shape: TextShape,
                color: [f32; 4]| {
        if let Some((s, c)) = shadow {
            shadow_draws.push(TextDraw {
                shape: shape.clone(),
                color: c,
                shadow: Some(s),
            });
        }
        ink_draws.push(TextDraw {
            shape,
            color,
            shadow: None,
        });
    };

    let turn_mat = frame.turn.map(|t| t.matrix());
    for line in &frame.layout.lines {
        if line.text.is_empty() {
            continue;
        }
        let x = left + line.start_x;
        let y = top + line.baseline;
        let push_underline = |shadow_draws: &mut Vec<TextDraw>,
                              ink_draws: &mut Vec<TextDraw>,
                              from: f64,
                              width: f64,
                              font_size: f64,
                              letter_spacing: f64,
                              color: [f32; 4]| {
            let ink = (width - letter_spacing).max(0.0);
            if ink <= 0.0 {
                return;
            }
            let thickness = (font_size * 0.05).max(1.0);
            let at = y + (font_size * 0.08).max(1.0);
            push(
                shadow_draws,
                ink_draws,
                TextShape::Rect {
                    rect: [
                        from as f32,
                        (at - thickness / 2.0) as f32,
                        ink as f32,
                        thickness as f32,
                    ],
                    radius: 0.0,
                },
                color,
            );
        };
        if line.runs.is_empty() {
            let drawn = faces(&line.font).ok_or_else(|| {
                format!(
                    "the font {} {} is not loaded",
                    line.font.family, line.font.weight
                )
            })?;
            let ink = ink_text(
                &drawn,
                &line.font,
                line.letter_spacing,
                &line.text,
                x,
                y,
                turn_mat,
                opaque(line.color),
            );
            if let Some((width, c)) = style.stroke {
                push(
                    &mut shadow_draws,
                    &mut ink_draws,
                    TextShape::Stroke {
                        path: ink.outlines(),
                        width: (width * 2.0) as f32,
                    },
                    colour(c, frame.opacity),
                );
            }
            let fill = colour(line.color, frame.opacity);
            let (fills, colored) = ink.fill_shapes();
            for shape in fills.into_iter().chain(colored) {
                push(&mut shadow_draws, &mut ink_draws, shape, fill);
            }
            if line.underline {
                push_underline(
                    &mut shadow_draws,
                    &mut ink_draws,
                    x,
                    line.width,
                    line.font.size,
                    line.letter_spacing,
                    fill,
                );
            }
        } else {
            let mut prepared = Vec::with_capacity(line.runs.len());
            for run in &line.runs {
                let drawn = faces(&run.font).ok_or_else(|| {
                    format!(
                        "the font {} {} is not loaded",
                        run.font.family, run.font.weight
                    )
                })?;
                let ink = ink_text(
                    &drawn,
                    &run.font,
                    run.letter_spacing,
                    &run.text,
                    x + run.offset_x,
                    y,
                    turn_mat,
                    opaque(run.color),
                );
                prepared.push((run, ink));
            }
            if let Some((width, c)) = style.stroke {
                let stroke_color = colour(c, frame.opacity);
                for (_, ink) in &prepared {
                    let outlines = ink.outlines();
                    if !outlines.is_empty() {
                        push(
                            &mut shadow_draws,
                            &mut ink_draws,
                            TextShape::Stroke {
                                path: outlines,
                                width: (width * 2.0) as f32,
                            },
                            stroke_color,
                        );
                    }
                }
            }
            for (run, ink) in prepared {
                let fill = colour(run.color, frame.opacity);
                let (fills, colored) = ink.fill_shapes();
                for shape in fills.into_iter().chain(colored) {
                    push(&mut shadow_draws, &mut ink_draws, shape, fill);
                }
                if run.underline {
                    push_underline(
                        &mut shadow_draws,
                        &mut ink_draws,
                        x + run.offset_x,
                        run.width,
                        run.font.size,
                        run.letter_spacing,
                        fill,
                    );
                }
            }
        }
    }
    draws.extend(shadow_draws);
    draws.extend(ink_draws);
    if let Some(m) = turn_mat {
        for draw in &mut draws {
            if let TextShape::Rect { rect, radius } = draw.shape {
                draw.shape = TextShape::Fill(transformed_rect_verbs(rect, radius, m));
            }
        }
    }
    Ok(TextPaint { draws })
}

fn transform_motion_verbs(
    verbs: Vec<PathVerb>,
    cx: f64,
    cy: f64,
    motion: Option<GlyphMotionState>,
    turn: Option<[f64; 6]>,
) -> Vec<PathVerb> {
    let map_pt = |[px, py]: [f32; 2]| -> [f32; 2] {
        let mut x = f64::from(px);
        let mut y = f64::from(py);
        if let Some(m) = motion {
            let mut dx = (x - cx) * m.scale;
            let mut dy = (y - cy) * m.scale;
            if m.rotation != 0.0 {
                let (s, c) = m.rotation.sin_cos();
                let rx = dx * c - dy * s;
                let ry = dx * s + dy * c;
                dx = rx;
                dy = ry;
            }
            x = cx + dx + m.dx;
            y = cy + dy + m.dy;
        }
        if let Some([a, b, c, d, e, f]) = turn {
            let nx = a * x + c * y + e;
            let ny = b * x + d * y + f;
            x = nx;
            y = ny;
        }
        [x as f32, y as f32]
    };
    verbs
        .into_iter()
        .map(|v| match v {
            PathVerb::Move(p) => PathVerb::Move(map_pt(p)),
            PathVerb::Line(p) => PathVerb::Line(map_pt(p)),
            PathVerb::Quad(a, b) => PathVerb::Quad(map_pt(a), map_pt(b)),
            PathVerb::Cubic(a, b, c) => PathVerb::Cubic(map_pt(a), map_pt(b), map_pt(c)),
            PathVerb::Close => PathVerb::Close,
        })
        .collect()
}

fn map_glyph_clusters(
    face: &Face,
    text: &str,
    size: f64,
    letter_spacing: f64,
    glyphs: &[editor_text::Glyph],
) -> Vec<usize> {
    let char_starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    if char_starts.is_empty() {
        return vec![0; glyphs.len()];
    }
    if glyphs.len() == char_starts.len() {
        return (0..glyphs.len()).collect();
    }
    let mut prefix_x = Vec::with_capacity(char_starts.len());
    prefix_x.push(0.0);
    for &byte_idx in &char_starts[1..] {
        prefix_x.push(face.measure(&text[..byte_idx], size, letter_spacing));
    }
    let mut out = Vec::with_capacity(glyphs.len());
    let mut cursor = 0usize;
    for g in glyphs {
        let mut best_idx = cursor;
        let mut best_dist = (prefix_x[cursor] - g.x).abs();
        for (ci, &px) in prefix_x.iter().enumerate().skip(cursor + 1) {
            let d = (px - g.x).abs();
            if d < best_dist {
                best_dist = d;
                best_idx = ci;
            } else if px > g.x {
                break;
            }
        }
        cursor = best_idx;
        out.push(best_idx);
    }
    out
}

fn verbs_center_x(verbs: &[PathVerb]) -> Option<f64> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut push = |p: [f32; 2]| {
        let x = f64::from(p[0]);
        lo = lo.min(x);
        hi = hi.max(x);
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
    lo.is_finite().then_some((lo + hi) * 0.5)
}

/// A glyph as text motion moves it: the face (in the shaping's chain) drawing it, its pen position from the
/// segment's start, the index of the character (in the segment) whose motion unit moves it, and the centre it turns
/// and scales about where its advance gives one.
struct MotionGlyph {
    face: usize,
    id: u32,
    x: f64,
    y: f64,
    char_index: usize,
    center: Option<f64>,
}

/// The glyphs of a shaped segment for text motion. A segment its own face draws left to right alone keeps the glyph
/// to character mapping by measured prefix and the centre from the next glyph's position; any other maps each glyph
/// to its grapheme cluster, whose advance gives the centre.
fn motion_glyphs(
    shaped: &ShapedLine,
    drawn: &Drawn,
    font: &Font,
    text: &str,
    letter_spacing: f64,
    seg_x: f64,
) -> Vec<MotionGlyph> {
    if let [run] = shaped.runs.as_slice()
        && run.face == 0
        && !run.rtl
    {
        let glyphs: Vec<editor_text::Glyph> = run
            .glyphs
            .iter()
            .map(|g| editor_text::Glyph {
                id: g.id,
                x: g.x,
                y: g.y,
            })
            .collect();
        let char_map = map_glyph_clusters(&drawn.face, text, font.size, letter_spacing, &glyphs);
        return glyphs
            .iter()
            .enumerate()
            .map(|(gi, g)| {
                let next_x = glyphs.get(gi + 1).map_or(shaped.width, |ng| ng.x);
                let adv = next_x - g.x - letter_spacing;
                MotionGlyph {
                    face: 0,
                    id: g.id,
                    x: g.x,
                    y: g.y,
                    char_index: char_map[gi],
                    center: (adv > 0.0).then(|| seg_x + g.x + adv / 2.0),
                }
            })
            .collect();
    }
    let clusters = shaped.clusters();
    let mut out = Vec::new();
    for run in &shaped.runs {
        for g in &run.glyphs {
            let center = clusters
                .binary_search_by_key(&g.cluster, |c| c.range.start)
                .ok()
                .and_then(|i| {
                    let c = &clusters[i];
                    let chars = text[c.range.clone()].chars().count() as f64;
                    let adv = c.x1 - c.x0 - letter_spacing * chars;
                    (adv > 0.0).then(|| seg_x + c.x0 + adv / 2.0)
                });
            out.push(MotionGlyph {
                face: run.face,
                id: g.id,
                x: g.x,
                y: g.y,
                char_index: text[..g.cluster].chars().count(),
                center,
            });
        }
    }
    out
}

/// The map a glyph's motion and the layer's turn put it through (`x' = a·x + c·y + e`): scaled and rotated about
/// `(cx, cy)` and moved, as [`transform_motion_verbs`] moves outline points, then turned.
fn motion_affine(
    motion: Option<GlyphMotionState>,
    cx: f64,
    cy: f64,
    turn: Option<[f64; 6]>,
) -> [f64; 6] {
    let moved = motion.map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |m| {
        let (sin, cos) = if m.rotation != 0.0 {
            m.rotation.sin_cos()
        } else {
            (0.0, 1.0)
        };
        let (a, b, c, d) = (m.scale * cos, m.scale * sin, -m.scale * sin, m.scale * cos);
        [
            a,
            b,
            c,
            d,
            cx + m.dx - (a * cx + c * cy),
            cy + m.dy - (b * cx + d * cy),
        ]
    });
    let Some(t) = turn else {
        return moved;
    };
    [
        t[0] * moved[0] + t[2] * moved[1],
        t[1] * moved[0] + t[3] * moved[1],
        t[0] * moved[2] + t[2] * moved[3],
        t[1] * moved[2] + t[3] * moved[3],
        t[0] * moved[4] + t[2] * moved[5] + t[4],
        t[1] * moved[4] + t[3] * moved[5] + t[5],
    ]
}

#[allow(clippy::too_many_arguments)]
fn paint_with_motion(
    frame: &TextFrame,
    style: &TextStyle,
    spec: &editor_core::text_motion::TextMotionSpec,
    effect: &editor_core::text_motion::TextMotionEffect,
    faces: &dyn Fn(&Font) -> Option<Drawn>,
    mut draws: Vec<TextDraw>,
    shadow: Option<(Shadow, [f32; 4])>,
) -> Result<TextPaint, String> {
    let (left, top) = frame.origin;
    let turn_mat = frame.turn.map(|t| t.matrix());
    if let Some(m) = turn_mat {
        for draw in &mut draws {
            if let TextShape::Rect { rect, radius } = draw.shape {
                draw.shape = TextShape::Fill(transformed_rect_verbs(rect, radius, m));
            }
        }
    }
    let line_texts: Vec<&str> = frame.layout.lines.iter().map(|l| l.text.as_str()).collect();
    let unit = effect
        .unit
        .unwrap_or_else(|| effect.preset_id.default_unit());
    let seg = segment_text_units(&line_texts, unit);
    let (box_w, box_h) = frame.box_size;
    let eval_unit = |unit_idx: Option<usize>, font_size: f64| -> Option<GlyphMotionState> {
        let idx = unit_idx?;
        evaluate_glyph_motion(
            spec,
            &GlyphMotionContext {
                relative_frame: frame.relative_frame,
                fps: frame.fps,
                duration_in_frames: frame.duration_in_frames,
                unit_index: idx,
                unit_count: seg.unit_count,
                font_size,
                box_width: box_w,
                box_height: box_h,
            },
        )
    };
    let mut shadow_draws: Vec<TextDraw> = Vec::new();
    let mut ink_draws: Vec<TextDraw> = Vec::new();
    let push_glyph = |shadow_draws: &mut Vec<TextDraw>,
                      ink_draws: &mut Vec<TextDraw>,
                      shape: TextShape,
                      rgb: [u8; 3],
                      alpha_mul: f64,
                      soften: f64| {
        let a = (frame.opacity * alpha_mul).clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let c = colour(rgb, a);
        if let Some((s, sc)) = shadow {
            shadow_draws.push(TextDraw {
                shape: shape.clone(),
                color: [sc[0], sc[1], sc[2], sc[3] * alpha_mul as f32],
                shadow: Some(s),
            });
        }
        if soften > 0.05 {
            ink_draws.push(TextDraw {
                shape,
                color: c,
                shadow: Some(Shadow {
                    blur: (soften * 2.0) as f32,
                    offset: [0.0, 0.0],
                }),
            });
        } else {
            ink_draws.push(TextDraw {
                shape,
                color: c,
                shadow: None,
            });
        }
    };

    for (line_idx, line) in frame.layout.lines.iter().enumerate() {
        if line.text.is_empty() {
            continue;
        }
        let line_units = seg.line_unit_indices.get(line_idx);
        let baseline = top + line.baseline;
        let line_x = left + line.start_x;
        struct MotionSegment<'a> {
            text: &'a str,
            font: &'a Font,
            letter_spacing: f64,
            color: [u8; 3],
            x: f64,
            char_offset: usize,
        }
        let segments: Vec<MotionSegment<'_>> = if line.runs.is_empty() {
            vec![MotionSegment {
                text: line.text.as_str(),
                font: &line.font,
                letter_spacing: line.letter_spacing,
                color: line.color,
                x: line_x,
                char_offset: 0,
            }]
        } else {
            let mut out = Vec::with_capacity(line.runs.len());
            let mut char_offset = 0usize;
            for run in &line.runs {
                out.push(MotionSegment {
                    text: run.text.as_str(),
                    font: &run.font,
                    letter_spacing: run.letter_spacing,
                    color: run.color,
                    x: line_x + run.offset_x,
                    char_offset,
                });
                char_offset += run.text.chars().count();
            }
            out
        };

        for seg_item in segments {
            let MotionSegment {
                text: seg_text,
                font,
                letter_spacing,
                color: fill_rgb,
                x: seg_x,
                char_offset,
            } = seg_item;
            if seg_text.is_empty() {
                continue;
            }
            let drawn = faces(font)
                .ok_or_else(|| format!("the font {} {} is not loaded", font.family, font.weight))?;
            let slant = if font.italic { ITALIC_SLANT } else { 0.0 };
            let (shaped, chain) = shape_text(&drawn, font, seg_text, letter_spacing);
            let foreground = opaque(fill_rgb);
            for p in motion_glyphs(&shaped, &drawn, font, seg_text, letter_spacing, seg_x) {
                let run_face = chain.drawn(p.face);
                let face = &run_face.face;
                let bold = run_face.bold.then(|| fake_bold_width(font.size));
                let origin = (seg_x + p.x, baseline + p.y);
                let is_colour = face.has_color_glyphs()
                    && (face.has_color_glyph(p.id)
                        || face
                            .bitmap_glyph(p.id, font.size, origin, [1.0, 0.0, 0.0, 1.0])
                            .is_some());
                let mut raw_verbs = Vec::new();
                if !is_colour {
                    face.outline(
                        p.id,
                        font.size,
                        origin,
                        [1.0, 0.0, -slant, 1.0],
                        &mut raw_verbs,
                    );
                    if raw_verbs.is_empty() {
                        continue;
                    }
                }
                let char_idx = char_offset + p.char_index;
                let unit_idx = line_units.and_then(|u| u.get(char_idx).copied().flatten());
                let gm = eval_unit(unit_idx, font.size);
                let alpha = gm.map_or(1.0, |m| m.alpha);
                let scale = gm.map_or(1.0, |m| m.scale.abs());
                if alpha <= 0.0 || scale <= 0.0 {
                    continue;
                }
                let cx = p
                    .center
                    .unwrap_or_else(|| verbs_center_x(&raw_verbs).unwrap_or(seg_x + p.x));
                let cy = baseline - font.size * 0.3;
                let soften = gm.map_or(0.0, |m| m.soften);
                if is_colour {
                    let m = motion_affine(gm, cx, cy, turn_mat);
                    let at =
                        |x: f64, y: f64| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
                    let shape = [m[0], m[1], m[2] - m[0] * slant, m[3] - m[1] * slant];
                    if let Some(shape) = colour_glyph(
                        face,
                        p.id,
                        font.size,
                        at(origin.0, origin.1),
                        shape,
                        foreground,
                    ) {
                        // a softened colour glyph keeps its colours, blurred as a group
                        let shape = if soften > 0.05 {
                            TextShape::Blur {
                                radius: (soften * 2.0) as f32,
                                draws: vec![TextDraw {
                                    shape,
                                    color: foreground,
                                    shadow: None,
                                }],
                            }
                        } else {
                            shape
                        };
                        push_glyph(
                            &mut shadow_draws,
                            &mut ink_draws,
                            shape,
                            fill_rgb,
                            alpha,
                            0.0,
                        );
                    }
                    continue;
                }
                let verbs = transform_motion_verbs(raw_verbs, cx, cy, gm, turn_mat);
                if let Some((sw, sc)) = style.stroke {
                    let scaled_sw = sw * 2.0 * scale;
                    if scaled_sw > 0.0 {
                        push_glyph(
                            &mut shadow_draws,
                            &mut ink_draws,
                            TextShape::Stroke {
                                path: verbs.clone(),
                                width: scaled_sw as f32,
                            },
                            sc,
                            alpha,
                            soften,
                        );
                    }
                }
                let shape = match bold {
                    Some(w) if w * scale > 0.0 => TextShape::Bold {
                        path: verbs,
                        width: (w * scale) as f32,
                    },
                    _ => TextShape::Fill(verbs),
                };
                push_glyph(
                    &mut shadow_draws,
                    &mut ink_draws,
                    shape,
                    fill_rgb,
                    alpha,
                    soften,
                );
            }
        }
        if line.underline {
            let rep = line_units.and_then(|u| u.iter().copied().flatten().next());
            let mut um = eval_unit(rep, line.font.size);
            if let Some(m) = &mut um {
                m.rotation = 0.0;
            }
            let alpha = um.map_or(1.0, |m| m.alpha);
            if alpha > 0.0 {
                let ink = (line.width - line.letter_spacing).max(0.0);
                if ink > 0.0 {
                    let thickness = (line.font.size * 0.05).max(1.0);
                    let at = baseline + (line.font.size * 0.08).max(1.0);
                    let ux = left + line.start_x;
                    let uy = at - thickness / 2.0;
                    let rect_verbs = vec![
                        PathVerb::Move([ux as f32, uy as f32]),
                        PathVerb::Line([(ux + ink) as f32, uy as f32]),
                        PathVerb::Line([(ux + ink) as f32, (uy + thickness) as f32]),
                        PathVerb::Line([ux as f32, (uy + thickness) as f32]),
                        PathVerb::Close,
                    ];
                    let cx = ux + ink / 2.0;
                    let verbs = transform_motion_verbs(rect_verbs, cx, baseline, um, turn_mat);
                    push_glyph(
                        &mut shadow_draws,
                        &mut ink_draws,
                        TextShape::Fill(verbs),
                        line.color,
                        alpha,
                        0.0,
                    );
                }
            }
        }
    }
    draws.extend(shadow_draws);
    draws.extend(ink_draws);
    Ok(TextPaint { draws })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::BundledFontBook;
    use editor_core::text::{HAlign, Span, TextShadow, VAlign, layout};
    use editor_core::text_motion::{
        TextMotionEasing, TextMotionEffect, TextMotionOrder, TextMotionPresetId, TextMotionSpec,
        TextMotionUnit,
    };
    use editor_types::compose::{LayerPlacement, MaskSet};
    use std::cell::RefCell;

    fn make_frame(
        style: &TextStyle,
        box_size: (f64, f64),
        relative_frame: f64,
        duration: f64,
        faces: &dyn Fn(&Font) -> Option<Drawn>,
    ) -> TextFrame {
        let measurer = Faces { by_font: faces };
        let laid = layout(style, box_size.0, box_size.1, &measurer);
        TextFrame {
            layout: laid,
            origin: (10.0, 20.0),
            opacity: 1.0,
            placement: LayerPlacement {
                to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                media: [0.0, 0.0, 400.0, 200.0],
                viewport: [0.0, 0.0, 400.0, 200.0],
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
            duration_in_frames: duration,
            fps: 30.0,
        }
    }

    fn base_text_style(text: &str) -> TextStyle {
        let font = Font {
            family: "Inter".into(),
            size: 48.0,
            weight: 400,
            italic: false,
        };
        TextStyle {
            text: text.into(),
            font_size: 48.0,
            font_family: "Inter".into(),
            font_weight: 400,
            color: [255, 255, 255],
            letter_spacing: 0.0,
            line_height: 1.2,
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
                color: [255, 255, 255],
                underline: false,
                own_size: false,
            }],
            inline: false,
            preset: false,
            motion: None,
            animators: Vec::new(),
            path: None,
        }
    }

    #[test]
    fn text2_static_paint_emits_all_shadows_before_all_ink() {
        let book = BundledFontBook::shared();
        let faces = |f: &Font| face_for(book, f).ok();
        let mut style = base_text_style("Line 1\nLine 2");
        style.stroke = Some((3.0, [0, 0, 0]));
        style.shadow = Some(TextShadow {
            offset_x: 4.0,
            offset_y: 4.0,
            blur: 6.0,
            color: [0, 0, 0, 128],
        });
        let frame = make_frame(&style, (400.0, 200.0), 0.0, 90.0, &faces);
        let painted = paint(&frame, &style, &faces).expect("paint");
        let first_ink = painted
            .draws
            .iter()
            .position(|d| d.shadow.is_none())
            .expect("ink draw");
        let last_shadow = painted
            .draws
            .iter()
            .rposition(|d| d.shadow.is_some())
            .expect("shadow draw");
        assert!(
            last_shadow < first_ink,
            "all shadow draws must precede all ink draws; last_shadow={last_shadow}, first_ink={first_ink}"
        );
    }

    #[test]
    fn a_translucent_background_box_keeps_its_alpha_and_an_opaque_one_the_layer_opacity() {
        let book = BundledFontBook::shared();
        let faces = |f: &Font| face_for(book, f).ok();
        let box_colour = |background: [u8; 4]| {
            let mut style = base_text_style("Caption");
            style.padding = 8.0;
            style.background = Some(background);
            let mut frame = make_frame(&style, (400.0, 200.0), 0.0, 90.0, &faces);
            frame.opacity = 0.5;
            let painted = paint(&frame, &style, &faces).expect("paint");
            match &painted.draws[0] {
                TextDraw {
                    shape: TextShape::Rect { .. },
                    color,
                    ..
                } => *color,
                other => panic!("the box is drawn first, got {other:?}"),
            }
        };
        assert_eq!(box_colour([0, 0, 0, 255]), [0.0, 0.0, 0.0, 0.5]);
        let [_, _, _, a] = box_colour([0, 0, 0, 140]);
        assert!((a - 0.5 * 140.0 / 255.0).abs() < 1e-6, "{a}");
    }

    #[test]
    fn text4_inline_paint_uses_per_run_font_and_italic() {
        let book = BundledFontBook::shared();
        let asked_weights: RefCell<Vec<u16>> = RefCell::new(Vec::new());
        let faces = |f: &Font| {
            asked_weights.borrow_mut().push(f.weight);
            face_for(book, f).ok()
        };
        let mut style = base_text_style("AA BB");
        style.inline = true;
        style.spans = vec![
            Span {
                text: "AA ".into(),
                font: Font {
                    family: "Inter".into(),
                    size: 48.0,
                    weight: 400,
                    italic: false,
                },
                letter_spacing: 0.0,
                color: [255, 255, 255],
                underline: false,
                own_size: false,
            },
            Span {
                text: "BB".into(),
                font: Font {
                    family: "Inter".into(),
                    size: 48.0,
                    weight: 700,
                    italic: true,
                },
                letter_spacing: 0.0,
                color: [255, 0, 0],
                underline: false,
                own_size: false,
            },
        ];
        let frame = make_frame(&style, (400.0, 200.0), 0.0, 90.0, &faces);
        asked_weights.borrow_mut().clear();
        let painted = paint(&frame, &style, &faces).expect("paint");
        assert!(
            asked_weights.borrow().contains(&700),
            "inline paint must look up per-run weight 700, saw {:?}",
            asked_weights.borrow()
        );
        // Compare non-italic run 0 vs italic run 1 (slanted): paint same text without italic and compare verbs
        let mut plain_style = style.clone();
        plain_style.spans[1].font.italic = false;
        let plain_frame = make_frame(&plain_style, (400.0, 200.0), 0.0, 90.0, &faces);
        let plain_painted = paint(&plain_frame, &plain_style, &faces).expect("plain paint");
        assert_ne!(
            painted.draws[1].shape, plain_painted.draws[1].shape,
            "italic run must produce slanted glyph outlines different from non-italic"
        );
    }

    #[test]
    fn motion1_paint_with_motion_preserves_kerning_and_scales_stroke() {
        let book = BundledFontBook::shared();
        let faces = |f: &Font| face_for(book, f).ok();
        // "AV" has strong HarfBuzz kerning in Inter
        let static_style = base_text_style("AV");
        let static_frame = make_frame(&static_style, (400.0, 200.0), 0.0, 90.0, &faces);
        let static_paint = paint(&static_frame, &static_style, &faces).expect("static paint");
        let max_x = |draws: &[TextDraw]| -> f32 {
            draws
                .iter()
                .flat_map(|d| match &d.shape {
                    TextShape::Fill(v)
                    | TextShape::Stroke { path: v, .. }
                    | TextShape::Bold { path: v, .. } => v.as_slice(),
                    _ => &[],
                })
                .filter_map(|v| match *v {
                    PathVerb::Move(p) | PathVerb::Line(p) => Some(p[0]),
                    PathVerb::Quad(_, p) => Some(p[0]),
                    PathVerb::Cubic(_, _, p) => Some(p[0]),
                    PathVerb::Close => None,
                })
                .fold(f32::NEG_INFINITY, f32::max)
        };
        let static_max_x = max_x(&static_paint.draws);

        // Motion active with identity transform (intensity = 0 -> Wave with 0 amplitude -> wait: use Pop with 0.01 intensity? Or FadeUp with small dy only, dx=0, scale=1!)
        let mut motion_style = base_text_style("AV");
        motion_style.motion = Some(TextMotionSpec {
            r#in: Some(TextMotionEffect {
                preset_id: TextMotionPresetId::FadeUp,
                duration_frames: 20.0,
                stagger_frames: 0.0,
                intensity: 1.0,
                order: TextMotionOrder::Forward,
                easing: TextMotionEasing::Linear,
                seed: 0.0,
                unit: Some(TextMotionUnit::Character),
                offset_frames: 0.0,
            }),
            out: None,
            r#loop: None,
        });
        let motion_frame = make_frame(&motion_style, (400.0, 200.0), 10.0, 90.0, &faces);
        let motion_paint = paint(&motion_frame, &motion_style, &faces).expect("motion paint");
        let motion_max_x = max_x(&motion_paint.draws);
        assert!(
            (motion_max_x - static_max_x).abs() < 0.05,
            "motion paint X extent ({motion_max_x}) must match HarfBuzz-kerned static paint ({static_max_x})"
        );

        // Stroke scaling under Pop at scale = 0.25 (Linear p = 0.25 -> scale = 0.25)
        let mut pop_style = base_text_style("A");
        pop_style.stroke = Some((10.0, [0, 0, 0]));
        pop_style.motion = Some(TextMotionSpec {
            r#in: Some(TextMotionEffect {
                preset_id: TextMotionPresetId::Pop,
                duration_frames: 20.0,
                stagger_frames: 0.0,
                intensity: 1.0,
                order: TextMotionOrder::Forward,
                easing: TextMotionEasing::Linear,
                seed: 0.0,
                unit: Some(TextMotionUnit::Character),
                offset_frames: 0.0,
            }),
            out: None,
            r#loop: None,
        });
        let pop_frame = make_frame(&pop_style, (400.0, 200.0), 5.0, 90.0, &faces);
        let pop_paint = paint(&pop_frame, &pop_style, &faces).expect("pop paint");
        let stroke_w = pop_paint
            .draws
            .iter()
            .find_map(|d| match d.shape {
                TextShape::Stroke { width, .. } => Some(width),
                _ => None,
            })
            .expect("stroke draw");
        // base stroke width is 10*2 = 20; at scale=0.25 should be 5.0
        assert!(
            (stroke_w - 5.0).abs() < 0.1,
            "stroke width under Pop scale=0.25 should be ~5.0, got {stroke_w}"
        );
    }
}
