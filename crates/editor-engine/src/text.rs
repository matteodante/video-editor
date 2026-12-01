//! Text draw preparation (`paint`): shapes text laid out by `editor_core::compose` via
//! `editor_text` into exact outline draws with optional shadows, slant, synthetic bold, and text motion.

use editor_core::compose::TextFrame;
use editor_core::text::{Font, Measurer, TextStyle};
use editor_core::text_motion::{
    GlyphMotionContext, GlyphMotionState, evaluate_glyph_motion, get_active_slot,
    segment_text_units,
};
use editor_text::Face;
use editor_types::text::{PathVerb, Shadow, TextDraw, TextPaint, TextShape};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

const ITALIC_SLANT: f64 = 0.25;

/// Loaded font faces resolved by family and weight.
pub trait FontBook {
    /// Available weights for `family`, empty if none loaded.
    fn weights(&self, family: &str) -> Vec<u16>;
    fn face(&self, family: &str, weight: u16) -> Option<Arc<Face>>;
}

/// Choose the closest CSS Fonts 4 weight from `available` for `asked`, returning `(chosen, synthetic_bold)`.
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

/// Resolved font face and whether synthetic emboldening applies.
#[derive(Clone)]
pub struct Drawn {
    pub face: Arc<Face>,
    pub bold: bool,
}

/// Synthetic bold stroke width when a bold face is absent.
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
    })
}

/// Resolve the [`Drawn`] face for `font` from `book`, falling back to `"Inter"` (with one structured
/// warning per missing family) when `font.family` is absent on this machine.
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

/// Faces by font implementing [`Measurer`].
pub struct Faces<'f> {
    pub by_font: &'f dyn Fn(&Font) -> Option<Drawn>,
}

impl Measurer for Faces<'_> {
    fn measure(&self, font: &Font, text: &str, letter_spacing: f64) -> f64 {
        (self.by_font)(font).map_or(f64::NAN, |d| {
            d.face.measure(text, font.size, letter_spacing)
        })
    }

    fn metrics(&self, font: &Font) -> (f64, f64) {
        (self.by_font)(font).map_or((f64::NAN, f64::NAN), |d| d.face.metrics(font.size))
    }
}

/// `[x, y, width, height]` (optionally rounded) mapped through 2D affine `[a, b, c, d, e, f]`.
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

/// `[r, g, b]` codes at `opacity`, straight.
fn colour([r, g, b]: [u8; 3], opacity: f64) -> [f32; 4] {
    let c = |v: u8| f32::from(v) / 255.0;
    [c(r), c(g), c(b), opacity as f32]
}

/// Build draws for `frame` (`style`, resolved via `faces`).
pub fn paint(
    frame: &TextFrame,
    style: &TextStyle,
    faces: &dyn Fn(&Font) -> Option<Drawn>,
) -> Result<TextPaint, String> {
    let (left, top) = frame.origin;
    let mut draws = Vec::new();
    if let (Some(c), Some(b)) = (style.background, frame.layout.background) {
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
            color: colour(c, frame.opacity),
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
    let push = |draws: &mut Vec<TextDraw>, shape: TextShape, color: [f32; 4]| {
        if let Some((s, c)) = shadow {
            draws.push(TextDraw {
                shape: shape.clone(),
                color: c,
                shadow: Some(s),
            });
        }
        draws.push(TextDraw {
            shape,
            color,
            shadow: None,
        });
    };
    if let Some(spec) = &style.motion
        && let Some((_slot, effect)) =
            get_active_slot(spec, frame.relative_frame, frame.duration_in_frames)
    {
        return paint_with_motion(frame, style, spec, effect, faces, draws, shadow);
    }

    let turn_mat = frame.turn.map(|t| t.matrix());
    for line in &frame.layout.lines {
        if line.text.is_empty() {
            continue;
        }
        let drawn = faces(&line.font).ok_or_else(|| {
            format!(
                "the font {} {} is not loaded",
                line.font.family, line.font.weight
            )
        })?;
        let face = drawn.face;
        let bold = drawn.bold.then(|| fake_bold_width(line.font.size));
        let filled = |path: Vec<PathVerb>| match bold {
            Some(width) => TextShape::Bold {
                path,
                width: width as f32,
            },
            None => TextShape::Fill(path),
        };
        let x = left + line.start_x;
        let y = top + line.baseline;
        let slant = if line.font.italic { ITALIC_SLANT } else { 0.0 };
        let glyphs_of = |text: &str, from: f64| {
            let mut out = Vec::new();
            for g in face.glyphs(text, line.font.size, line.letter_spacing) {
                let (lx, ly) = (from + g.x, y + g.y);
                match turn_mat {
                    None => face.outline(
                        g.id,
                        line.font.size,
                        (lx, ly),
                        [1.0, 0.0, -slant, 1.0],
                        &mut out,
                    ),
                    Some([a, b, c, d, e, f]) => face.outline(
                        g.id,
                        line.font.size,
                        (a * lx + c * ly + e, b * lx + d * ly + f),
                        [a, b, c - a * slant, d - b * slant],
                        &mut out,
                    ),
                }
            }
            out
        };
        let glyphs = glyphs_of(&line.text, x);
        if let Some((width, c)) = style.stroke {
            push(
                &mut draws,
                TextShape::Stroke {
                    path: glyphs.clone(),
                    width: (width * 2.0) as f32,
                },
                colour(c, frame.opacity),
            );
        }
        let underline = |draws: &mut Vec<TextDraw>, from: f64, width: f64, color: [f32; 4]| {
            let ink = (width - line.letter_spacing).max(0.0);
            if ink <= 0.0 {
                return;
            }
            let thickness = (line.font.size * 0.05).max(1.0);
            let at = y + (line.font.size * 0.08).max(1.0);
            push(
                draws,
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
            let fill = colour(line.color, frame.opacity);
            push(&mut draws, filled(glyphs), fill);
            if line.underline {
                underline(&mut draws, x, line.width, fill);
            }
        } else {
            for run in &line.runs {
                let fill = colour(run.color, frame.opacity);
                push(
                    &mut draws,
                    filled(glyphs_of(&run.text, x + run.offset_x)),
                    fill,
                );
                if run.underline {
                    underline(&mut draws, x + run.offset_x, run.width, fill);
                }
            }
        }
    }
    if let Some(m) = turn_mat {
        for draw in &mut draws {
            if let TextShape::Rect { rect, radius } = draw.shape {
                draw.shape = TextShape::Fill(transformed_rect_verbs(rect, radius, m));
            }
        }
    }
    Ok(TextPaint { draws })
}

/// Apply `motion` about glyph pivot `(cx, cy)` (and optional block `turn` matrix) to outline verbs.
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

/// Per-glyph motion text painter (`studio/src/runtime/renderer/canvas-item-renderer/text.ts:paintTextBlockWithMotion`).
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
    // Map background rectangle under turn if present (before per-glyph draws)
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
        let drawn = faces(&line.font).ok_or_else(|| {
            format!(
                "the font {} {} is not loaded",
                line.font.family, line.font.weight
            )
        })?;
        let face = drawn.face;
        let bold = drawn.bold.then(|| fake_bold_width(line.font.size));
        let slant = if line.font.italic { ITALIC_SLANT } else { 0.0 };
        let line_units = seg.line_unit_indices.get(line_idx);
        let run_colors: Vec<[u8; 3]> = if line.runs.is_empty() {
            Vec::new()
        } else {
            line.runs
                .iter()
                .flat_map(|r| std::iter::repeat_n(r.color, r.text.chars().count()))
                .collect()
        };
        let baseline = top + line.baseline;
        let mut cur_x = left + line.start_x;
        let mut ch_buf = [0u8; 4];
        for (char_idx, ch) in line.text.chars().enumerate() {
            let s = ch.encode_utf8(&mut ch_buf);
            let advance = face.measure(s, line.font.size, 0.0);
            if ch != ' ' {
                let unit_idx = line_units.and_then(|u| u.get(char_idx).copied().flatten());
                let gm = eval_unit(unit_idx, line.font.size);
                let alpha = gm.map_or(1.0, |m| m.alpha);
                if alpha > 0.0 {
                    let mut raw_verbs = Vec::new();
                    for g in face.glyphs(s, line.font.size, 0.0) {
                        face.outline(
                            g.id,
                            line.font.size,
                            (cur_x + g.x, baseline + g.y),
                            [1.0, 0.0, -slant, 1.0],
                            &mut raw_verbs,
                        );
                    }
                    let cx = cur_x + advance / 2.0;
                    let cy = baseline - line.font.size * 0.3;
                    let verbs = transform_motion_verbs(raw_verbs, cx, cy, gm, turn_mat);
                    let soften = gm.map_or(0.0, |m| m.soften);
                    if let Some((sw, sc)) = style.stroke {
                        push_glyph(
                            &mut shadow_draws,
                            &mut ink_draws,
                            TextShape::Stroke {
                                path: verbs.clone(),
                                width: (sw * 2.0) as f32,
                            },
                            sc,
                            alpha,
                            soften,
                        );
                    }
                    let fill_rgb = run_colors.get(char_idx).copied().unwrap_or(line.color);
                    let shape = match bold {
                        Some(w) => TextShape::Bold {
                            path: verbs,
                            width: w as f32,
                        },
                        None => TextShape::Fill(verbs),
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
            cur_x += advance + line.letter_spacing;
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
