//! Transitions between two clips of a track, as 0.1.11 times them (`studio/src/shared/timeline/transitions/
//! transition-planner.ts`, `runtime/composition-runtime/utils/transition-scene.ts`, `runtime/renderer/render-span.ts`)
//! and packs its GPU shaders' uniforms (`infrastructure/gpu-transitions/transitions/*.ts`, `packUniforms`), operation
//! for operation in f64, held to their answers by `tests/transitions_oracle.rs`.

use crate::keyframes::{Bezier, cubic_bezier};
use std::collections::BTreeMap;

/// A transition's easing (`timing`; `spring` and anything else unknown is linear, as 0.1.11's progress reads them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    /// `cubic-bezier`, linear when it has no points.
    CubicBezier(Option<Bezier>),
}

/// A property of a transition (`properties`), as its shader's packer reads it: a number, or a list (a colour).
#[derive(Clone, Debug, PartialEq)]
pub enum Property {
    Number(f64),
    List(Vec<Option<f64>>),
}

/// A transition (`Transition`).
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub id: String,
    /// The registry's key (`presentation`): what it looks like.
    pub presentation: String,
    pub timing: Timing,
    pub left_clip_id: String,
    pub right_clip_id: String,
    pub track_id: String,
    pub duration_in_frames: f64,
    /// `direction` as 0.1.11's shaders take it: from-left 0 (also when absent), from-right 1, from-top 2, from-bottom 3.
    pub direction: u32,
    /// `alignment` (0.5 when absent).
    pub alignment: Option<f64>,
    pub properties: BTreeMap<String, Property>,
}

/// A transition's window on the timeline (`ResolvedTransitionWindow`): `[start, end)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    /// The transition's index in the list it was resolved from.
    pub transition: usize,
    pub start_frame: f64,
    pub end_frame: f64,
    pub duration_in_frames: f64,
    pub left_portion: f64,
    pub right_portion: f64,
    pub cut_point: f64,
}

const FRAME_EPSILON: f64 = 1.0;

/// `calculateTransitionPortions`: the frames of the window before and after the cut.
pub fn portions(duration_in_frames: f64, alignment: Option<f64>) -> (f64, f64) {
    let safe = 1f64.max(duration_in_frames.floor());
    let clamped = 0f64.max(1f64.min(alignment.unwrap_or(0.5)));
    let left = (safe * clamped).floor();
    (left, safe - left)
}

/// `solveClipTransitionPressure`: a clip's incoming and outgoing portions fitted inside its length.
pub fn solve_pressure(clip_duration: f64, incoming: f64, outgoing: f64) -> (f64, f64) {
    let available = 0f64.max(clip_duration.floor());
    let start_use = 0f64.max(incoming.floor());
    let end_use = 0f64.max(outgoing.floor());
    let total = start_use + end_use;
    if total <= available {
        return (start_use, end_use);
    }
    if available == 0.0 {
        return (0.0, 0.0);
    }
    let scale = available / total;
    let mut new_start = (start_use * scale).floor();
    let mut new_end = (end_use * scale).floor();
    let mut remaining = available - (new_start + new_end);
    while remaining > 0.0 {
        let start_gain = start_use - new_start;
        let end_gain = end_use - new_end;
        if start_gain == 0.0 && end_gain == 0.0 {
            break;
        }
        if start_gain >= end_gain && start_gain > 0.0 {
            new_start += 1.0;
        } else if end_gain > 0.0 {
            new_end += 1.0;
        } else if start_gain > 0.0 {
            new_start += 1.0;
        }
        remaining -= 1.0;
    }
    (new_start, new_end)
}

/// A JavaScript `Map` keyed by string: `set` replaces a value in place, a new key goes last.
struct Ordered<T>(Vec<(String, T)>);

impl<T> Ordered<T> {
    fn set(&mut self, key: &str, value: T) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 = value,
            None => self.0.push((key.to_owned(), value)),
        }
    }
    fn get(&self, key: &str) -> Option<&T> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

struct Resolved {
    transition: usize,
    left: (f64, f64),
    right: (f64, f64),
    cut_point: f64,
    left_portion: f64,
    right_portion: f64,
    cut_centered: bool,
}

/// `localeCompare` for the ids that decide a tie between two windows starting at the same frame on the same cut: the
/// letters compared without case first, then as written (ids are ASCII; ICU's full rules are not needed for them).
fn locale_order(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_ascii_lowercase()
        .cmp(&b.to_ascii_lowercase())
        .then_with(|| b.cmp(a))
}

/// `resolveTransitionWindows`: each transition whose two clips (`clip(id)`: from and duration) meet within a frame
/// (cut-centred: the clips stay, the window straddles the cut by the alignment) or overlap (legacy: the overlap is the
/// window), a clip in two transitions sharing its length between them, sorted by start, cut and id.
pub fn resolve_windows(
    transitions: &[Transition],
    clip: &dyn Fn(&str) -> Option<(f64, f64)>,
) -> Vec<Window> {
    let mut resolved: Ordered<Resolved> = Ordered(Vec::new());
    let mut incoming: Ordered<String> = Ordered(Vec::new());
    let mut outgoing: Ordered<String> = Ordered(Vec::new());
    for (i, t) in transitions.iter().enumerate() {
        let (Some(left), Some(right)) = (clip(&t.left_clip_id), clip(&t.right_clip_id)) else {
            continue;
        };
        let left_end = left.0 + left.1;
        let entry = if (left_end - right.0).abs() <= FRAME_EPSILON {
            let (lp, rp) = portions(t.duration_in_frames, t.alignment);
            Resolved {
                transition: i,
                left,
                right,
                cut_point: right.0,
                left_portion: lp,
                right_portion: rp,
                cut_centered: true,
            }
        } else if right.0 < left_end - FRAME_EPSILON {
            let overlap = left_end - right.0;
            Resolved {
                transition: i,
                left,
                right,
                cut_point: left_end,
                left_portion: overlap,
                right_portion: overlap,
                cut_centered: false,
            }
        } else {
            continue;
        };
        resolved.set(&t.id, entry);
        outgoing.set(&t.left_clip_id, t.id.clone());
        incoming.set(&t.right_clip_id, t.id.clone());
    }
    for (clip_id, incoming_id) in &incoming.0 {
        let Some(outgoing_id) = outgoing.get(clip_id) else {
            continue;
        };
        let (Some(inc), Some(out), Some(c)) = (
            resolved.get(incoming_id),
            resolved.get(outgoing_id),
            clip(clip_id),
        ) else {
            continue;
        };
        let (new_in, new_out) = solve_pressure(c.1, inc.right_portion, out.left_portion);
        let incoming_id = incoming_id.clone();
        let outgoing_id = outgoing_id.clone();
        if let Some(r) = resolved.0.iter_mut().find(|(k, _)| *k == incoming_id) {
            r.1.right_portion = new_in;
        }
        if let Some(r) = resolved.0.iter_mut().find(|(k, _)| *k == outgoing_id) {
            r.1.left_portion = new_out;
        }
    }
    let mut windows: Vec<(String, Window)> = resolved
        .0
        .into_iter()
        .map(|(id, r)| {
            let left_end = r.left.0 + r.left.1;
            let (start, end) = if r.cut_centered {
                (
                    r.cut_point - 0f64.max(r.left_portion),
                    r.cut_point + 0f64.max(r.right_portion),
                )
            } else {
                (r.right.0, left_end)
            };
            (
                id,
                Window {
                    transition: r.transition,
                    start_frame: start,
                    end_frame: end,
                    duration_in_frames: 1f64.max(end - start),
                    left_portion: 0f64.max(r.left_portion),
                    right_portion: 0f64.max(r.right_portion),
                    cut_point: r.cut_point,
                },
            )
        })
        .collect();
    windows.sort_by(|(ia, a), (ib, b)| {
        a.start_frame
            .total_cmp(&b.start_frame)
            .then(a.cut_point.total_cmp(&b.cut_point))
            .then_with(|| locale_order(ia, ib))
    });
    windows.into_iter().map(|(_, w)| w).collect()
}

/// `calculateTransitionProgress`: 0 on the window's first frame, 1 on its last, eased.
pub fn progress(local_frame: f64, duration: f64, timing: Timing) -> f64 {
    let max_frame = 1f64.max(duration - 1.0);
    let t = 0f64.max(1f64.min(local_frame / max_frame));
    match timing {
        Timing::Linear | Timing::CubicBezier(None) => t,
        Timing::EaseIn => t * t,
        Timing::EaseOut => t * (2.0 - t),
        Timing::EaseInOut => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                -1.0 + (4.0 - 2.0 * t) * t
            }
        }
        Timing::CubicBezier(Some(b)) => cubic_bezier(t, b),
    }
}

/// `resolveTransitionRenderTimelineSpan` for a participant that is not timed by a source (an image): its timeline
/// window `(from, duration)` stretched to cover the transition's window.
pub fn participant_span((from, duration): (f64, f64), window: &Window) -> (f64, f64) {
    let before = 0f64.max(from - window.start_frame);
    let after = 0f64.max(window.end_frame - (from + duration));
    (from - before, duration + before + after)
}

/// A slot of a GPU transition's uniforms, in `packUniforms`'s order.
#[derive(Clone, Copy)]
enum Slot {
    Progress,
    Width,
    Height,
    Direction,
    Zero,
    /// `(properties?.<name> as number) ?? <default>`.
    Prop(&'static str, f64),
    /// `color[i] ?? 0` of `properties.color` when it is a list, else 0.
    Color(usize),
}

use Slot::{Color, Direction, Height, Progress, Prop, Width, Zero};

/// Each GPU transition's packer, as 0.1.11 writes it (pixelate's computes its own, below).
fn slots(id: &str) -> Option<&'static [Slot]> {
    Some(match id {
        "dissolve" | "additiveDissolve" | "nonAdditiveDissolve" | "fade" => {
            &[Progress, Width, Height, Zero]
        }
        "blurDissolve" => &[Progress, Width, Height, Prop("strength", 9.0)],
        "smoothCut" => &[Progress, Width, Height, Prop("strength", 0.9)],
        "dipToColorDissolve" => &[
            Progress,
            Width,
            Height,
            Color(0),
            Color(1),
            Color(2),
            Zero,
            Zero,
        ],
        "sparkles" => &[
            Progress,
            Width,
            Height,
            Prop("sparkleScale", 1.0),
            Prop("intensity", 1.0),
            Prop("density", 1.0),
            Prop("glow", 1.0),
            Zero,
        ],
        "glitch" => &[
            Progress,
            Width,
            Height,
            Prop("intensity", 1.0),
            Prop("blockSize", 30.0),
            Prop("rgbSplit", 1.0),
            Zero,
            Zero,
        ],
        "chromatic" => &[
            Progress,
            Width,
            Height,
            Direction,
            Prop("spread", 1.5),
            Prop("intensity", 1.0),
            Zero,
            Zero,
        ],
        "radialBlur" => &[
            Progress,
            Width,
            Height,
            Prop("blurStrength", 1.0),
            Prop("spin", 0.3),
            Prop("samples", 12.0),
            Zero,
            Zero,
        ],
        "wipe" | "slide" | "flip" => &[Progress, Width, Height, Direction],
        "clockWipe" => &[Progress, Width, Height, Prop("edgeSoftness", 8.0)],
        "iris" => &[Progress, Width, Height, Prop("edgeSoftness", 6.0)],
        "liquidDistort" => &[
            Progress,
            Width,
            Height,
            Direction,
            Prop("intensity", 1.0),
            Prop("scale", 4.5),
            Prop("turbulence", 1.0),
            Prop("edgeSoftness", 0.18),
            Prop("chroma", 0.75),
            Prop("swirl", 0.8),
            Prop("shine", 1.0),
            Zero,
        ],
        "lensWarpZoom" => &[
            Progress,
            Width,
            Height,
            Prop("zoomStrength", 1.0),
            Prop("warpStrength", 0.75),
            Prop("blurStrength", 1.0),
            Prop("chroma", 0.65),
            Prop("vignette", 0.7),
            Prop("centerX", 0.5),
            Prop("centerY", 0.5),
            Prop("glow", 1.0),
            Zero,
        ],
        "lightLeakBurn" => &[
            Progress,
            Width,
            Height,
            Direction,
            Prop("intensity", 1.25),
            Prop("spread", 1.0),
            Prop("warmth", 0.75),
            Prop("burn", 1.1),
            Prop("edgeSoftness", 0.16),
            Prop("grain", 0.5),
            Zero,
            Zero,
        ],
        "filmGateSlip" => &[
            Progress,
            Width,
            Height,
            Prop("slip", 1.0),
            Prop("shake", 1.0),
            Prop("exposure", 0.85),
            Prop("gateWidth", 0.075),
            Prop("grain", 0.6),
            Prop("chroma", 0.55),
            Prop("roll", 0.75),
            Zero,
            Zero,
        ],
        _ => return None,
    })
}

/// `packUniforms` of GPU transition `id`: its uniform words, each computed in f64 and stored as an f32 as
/// `Float32Array` stores it; `None` for an id 0.1.11 has no shader for. A property that is not a number reads as its
/// default here; the reader refuses such a project first.
pub fn uniforms(
    id: &str,
    progress: f64,
    width: f64,
    height: f64,
    direction: u32,
    properties: &BTreeMap<String, Property>,
) -> Option<Vec<f32>> {
    let number = |name: &str, default: f64| match properties.get(name) {
        Some(Property::Number(v)) => *v,
        _ => default,
    };
    if id == "pixelate" {
        let max_block = number("maxBlockSize", 48.0);
        let pixel_progress = 1.0 - (progress * 2.0 - 1.0).abs();
        let curved = pixel_progress * pixel_progress;
        let block = 1f64.max(curved * max_block);
        let t = 0f64.max(1f64.min((progress - 0.45) / 0.1));
        let crossfade = t * t * (3.0 - 2.0 * t);
        return Some(
            [
                progress,
                block / width,
                block / height,
                crossfade,
                0.0,
                0.0,
                0.0,
                0.0,
            ]
            .map(|v| v as f32)
            .to_vec(),
        );
    }
    let colour = |i: usize| match properties.get("color") {
        Some(Property::List(c)) => c.get(i).copied().flatten().unwrap_or(0.0),
        _ => 0.0,
    };
    Some(
        slots(id)?
            .iter()
            .map(|slot| {
                (match *slot {
                    Progress => progress,
                    Width => width,
                    Height => height,
                    Direction => f64::from(direction),
                    Zero => 0.0,
                    Prop(name, default) => number(name, default),
                    Color(i) => colour(i),
                }) as f32
            })
            .collect(),
    )
}

/// The GPU transitions 0.1.11 has (its registry's ids).
pub const GPU_TRANSITIONS: &[&str] = &[
    "dissolve",
    "additiveDissolve",
    "blurDissolve",
    "dipToColorDissolve",
    "nonAdditiveDissolve",
    "smoothCut",
    "sparkles",
    "glitch",
    "pixelate",
    "chromatic",
    "radialBlur",
    "fade",
    "wipe",
    "slide",
    "flip",
    "clockWipe",
    "iris",
    "liquidDistort",
    "lensWarpZoom",
    "lightLeakBurn",
    "filmGateSlip",
];

/// The 23 mask/aperture transitions 0.1.11 draws with Canvas 2D (`motion.ts`, `wipe.ts`,
/// `iris.ts`, `shape.ts`), drawn natively on GPU in v2 via Vello mask coverage + WGSL composite.
pub const MASK_TRANSITIONS: &[&str] = &[
    // motion.ts (2)
    "barnDoor",
    "split",
    // wipe.ts (7)
    "bandWipe",
    "centerWipe",
    "edgeWipe",
    "radialWipe",
    "spiralWipe",
    "venetianBlindWipe",
    "xWipe",
    // iris.ts (9)
    "arrowIris",
    "crossIris",
    "diamondIris",
    "eyeIris",
    "hexagonIris",
    "ovalIris",
    "pentagonIris",
    "squareIris",
    "triangleIris",
    // shape.ts (5)
    "boxShape",
    "heartShape",
    "starShape",
    "triangleLeftShape",
    "triangleRightShape",
];

/// Whether `id` is any of the 44 built-in transitions (21 WGSL + 23 mask).
pub fn is_supported_transition(id: &str) -> bool {
    GPU_TRANSITIONS.contains(&id) || MASK_TRANSITIONS.contains(&id)
}

/// Geometry and blending parameters for one of the 23 mask transitions (`MASK_TRANSITIONS`).
#[derive(Clone, Debug, PartialEq)]
pub struct MaskTransitionDraw {
    /// Vello paint whose alpha is the mask coverage (or cutout coverage when `invert_mask` is true).
    pub paint: editor_types::text::TextPaint,
    /// Outgoing (`left`) opacity multiplier.
    pub left_alpha: f32,
    /// Incoming (`right`) opacity multiplier.
    pub right_alpha: f32,
    /// When true, `left` is kept outside the painted mask (`destination-out` for spiral/x wipes).
    pub invert_mask: bool,
}

fn push_rect(verbs: &mut Vec<editor_types::text::PathVerb>, x: f64, y: f64, w: f64, h: f64) {
    use editor_types::text::PathVerb;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    verbs.push(PathVerb::Move([x as f32, y as f32]));
    verbs.push(PathVerb::Line([(x + w) as f32, y as f32]));
    verbs.push(PathVerb::Line([(x + w) as f32, (y + h) as f32]));
    verbs.push(PathVerb::Line([x as f32, (y + h) as f32]));
    verbs.push(PathVerb::Close);
}

fn push_polygon(
    verbs: &mut Vec<editor_types::text::PathVerb>,
    cx: f64,
    cy: f64,
    scale: f64,
    pts: &[(f64, f64)],
) {
    use editor_types::text::PathVerb;
    if pts.is_empty() || scale <= 0.0 {
        return;
    }
    for (i, &(px, py)) in pts.iter().enumerate() {
        let p = [(cx + px * scale) as f32, (cy + py * scale) as f32];
        if i == 0 {
            verbs.push(PathVerb::Move(p));
        } else {
            verbs.push(PathVerb::Line(p));
        }
    }
    verbs.push(PathVerb::Close);
}

fn push_ellipse(verbs: &mut Vec<editor_types::text::PathVerb>, cx: f64, cy: f64, rx: f64, ry: f64) {
    use editor_types::text::PathVerb;
    if rx <= 0.0 || ry <= 0.0 {
        return;
    }
    let kx = rx * 0.552_284_749_8;
    let ky = ry * 0.552_284_749_8;
    let p = |x: f64, y: f64| [x as f32, y as f32];
    verbs.push(PathVerb::Move(p(cx + rx, cy)));
    verbs.push(PathVerb::Cubic(
        p(cx + rx, cy + ky),
        p(cx + kx, cy + ry),
        p(cx, cy + ry),
    ));
    verbs.push(PathVerb::Cubic(
        p(cx - kx, cy + ry),
        p(cx - rx, cy + ky),
        p(cx - rx, cy),
    ));
    verbs.push(PathVerb::Cubic(
        p(cx - rx, cy - ky),
        p(cx - kx, cy - ry),
        p(cx, cy - ry),
    ));
    verbs.push(PathVerb::Cubic(
        p(cx + kx, cy - ry),
        p(cx + rx, cy - ky),
        p(cx + rx, cy),
    ));
    verbs.push(PathVerb::Close);
}

/// Build the Vello mask draw for any of the 23 Canvas 2D transitions (`MASK_TRANSITIONS`).
pub fn mask_transition(
    id: &str,
    progress: f64,
    width: f64,
    height: f64,
    direction: u32,
    properties: &BTreeMap<String, Property>,
) -> Option<MaskTransitionDraw> {
    use editor_types::text::{PathVerb, StrokeCap, StrokeJoin, TextDraw, TextPaint, TextShape};
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    if !MASK_TRANSITIONS.contains(&id) {
        return None;
    }
    let p = progress.clamp(0.0, 1.0);
    let w = width;
    let h = height;
    let cx = w / 2.0;
    let cy = h / 2.0;
    let white = [1.0f32, 1.0, 1.0, 1.0];

    let num_prop = |key: &str, default: f64| match properties.get(key) {
        Some(Property::Number(v)) if v.is_finite() => *v,
        _ => default,
    };

    // 1. Cutout stroke transitions (`spiralWipe`, `xWipe`): draw white stroke where left is cut out
    if id == "spiralWipe" {
        let diag = w.hypot(h);
        let spacing = (diag * 0.58) / 3.8;
        let stroke_w = if p == 0.0 {
            0.0
        } else {
            (spacing * (0.04 + p * 1.25)).max(0.0)
        };
        let mut draws = Vec::new();
        if stroke_w > 0.0 {
            let max_r = diag * 0.58;
            let turns = 3.8;
            let steps = 220usize;
            let mut verbs = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let t = i as f64 / steps as f64;
                let a = t * TAU * turns;
                let r = max_r * t;
                let pt = [(cx + a.cos() * r) as f32, (cy + a.sin() * r) as f32];
                if i == 0 {
                    verbs.push(PathVerb::Move(pt));
                } else {
                    verbs.push(PathVerb::Line(pt));
                }
            }
            draws.push(TextDraw {
                shape: TextShape::VectorStroke {
                    path: verbs,
                    width: stroke_w as f32,
                    cap: StrokeCap::Round,
                    join: StrokeJoin::Round,
                    miter_limit: 4.0,
                    dash: None,
                },
                color: white,
                shadow: None,
            });
        }
        return Some(MaskTransitionDraw {
            paint: TextPaint { draws },
            left_alpha: 1.0,
            right_alpha: 1.0,
            invert_mask: true,
        });
    }

    if id == "xWipe" {
        let stroke_w = w.hypot(h) * p * 0.36;
        let mut draws = Vec::new();
        if stroke_w > 0.0 {
            let verbs = vec![
                PathVerb::Move([0.0, 0.0]),
                PathVerb::Line([w as f32, h as f32]),
                PathVerb::Move([w as f32, 0.0]),
                PathVerb::Line([0.0, h as f32]),
            ];
            draws.push(TextDraw {
                shape: TextShape::VectorStroke {
                    path: verbs,
                    width: stroke_w as f32,
                    cap: StrokeCap::Butt,
                    join: StrokeJoin::Miter,
                    miter_limit: 4.0,
                    dash: None,
                },
                color: white,
                shadow: None,
            });
        }
        return Some(MaskTransitionDraw {
            paint: TextPaint { draws },
            left_alpha: 1.0,
            right_alpha: 1.0,
            invert_mask: true,
        });
    }

    // 2. NonZero outgoing mask transitions (`barnDoor`, `split`, `bandWipe`, `centerWipe`, `edgeWipe`, `radialWipe`, `venetianBlindWipe`)
    match id {
        "barnDoor" => {
            let mut verbs = Vec::new();
            let pw = (cx * (1.0 - p)).max(0.0);
            push_rect(&mut verbs, 0.0, 0.0, pw, h);
            push_rect(&mut verbs, w - pw, 0.0, pw, h);
            return Some(MaskTransitionDraw {
                paint: TextPaint {
                    draws: vec![TextDraw {
                        shape: TextShape::Fill(verbs),
                        color: white,
                        shadow: None,
                    }],
                },
                left_alpha: 1.0,
                right_alpha: 1.0,
                invert_mask: false,
            });
        }
        "split" => {
            let mut verbs = Vec::new();
            let pw = (cx * (1.0 - p)).max(0.0);
            let ph = (cy * (1.0 - p)).max(0.0);
            push_rect(&mut verbs, 0.0, 0.0, pw, ph);
            push_rect(&mut verbs, w - pw, 0.0, pw, ph);
            push_rect(&mut verbs, 0.0, h - ph, pw, ph);
            push_rect(&mut verbs, w - pw, h - ph, pw, ph);
            return Some(MaskTransitionDraw {
                paint: TextPaint {
                    draws: vec![TextDraw {
                        shape: TextShape::Fill(verbs),
                        color: white,
                        shadow: None,
                    }],
                },
                left_alpha: 1.0,
                right_alpha: 1.0,
                invert_mask: false,
            });
        }
        "bandWipe" => {
            let mut verbs = Vec::new();
            let count = 10usize;
            let sh = h / count as f64;
            for i in 0..count {
                let stagger = if i % 2 == 1 { 0.18 } else { 0.0 };
                let local = ((p - stagger) / (1.0 - stagger).max(0.2)).clamp(0.0, 1.0);
                let rev = w * local;
                if i % 2 == 0 {
                    push_rect(&mut verbs, rev, i as f64 * sh, w - rev, sh);
                } else {
                    push_rect(&mut verbs, 0.0, i as f64 * sh, w - rev, sh);
                }
            }
            return Some(MaskTransitionDraw {
                paint: TextPaint {
                    draws: vec![TextDraw {
                        shape: TextShape::Fill(verbs),
                        color: white,
                        shadow: None,
                    }],
                },
                left_alpha: 1.0,
                right_alpha: 1.0,
                invert_mask: false,
            });
        }
        "venetianBlindWipe" => {
            let mut verbs = Vec::new();
            let count = 10usize;
            let sh = h / count as f64;
            for i in 0..count {
                push_rect(&mut verbs, 0.0, i as f64 * sh, w, sh * (1.0 - p));
            }
            return Some(MaskTransitionDraw {
                paint: TextPaint {
                    draws: vec![TextDraw {
                        shape: TextShape::Fill(verbs),
                        color: white,
                        shadow: None,
                    }],
                },
                left_alpha: 1.0,
                right_alpha: 1.0,
                invert_mask: false,
            });
        }
        "centerWipe" => {
            let mut verbs = Vec::new();
            let sw = cx * (1.0 - p);
            push_rect(&mut verbs, 0.0, 0.0, sw, h);
            push_rect(&mut verbs, w - sw, 0.0, sw, h);
            return Some(MaskTransitionDraw {
                paint: TextPaint {
                    draws: vec![TextDraw {
                        shape: TextShape::Fill(verbs),
                        color: white,
                        shadow: None,
                    }],
                },
                left_alpha: 1.0,
                right_alpha: 1.0,
                invert_mask: false,
            });
        }
        "edgeWipe" => {
            let mut verbs = Vec::new();
            // edgeWipe default direction in wipe.ts is from-top (2) when absent, but reader maps
            // absent direction to 0 unless set; handle all 4 directions explicitly.
            match direction {
                0 => push_rect(&mut verbs, w * p, 0.0, w * (1.0 - p), h), // from-left
                1 => push_rect(&mut verbs, 0.0, 0.0, w * (1.0 - p), h),   // from-right
                3 => push_rect(&mut verbs, 0.0, 0.0, w, h * (1.0 - p)),   // from-bottom
                _ => push_rect(&mut verbs, 0.0, h * p, w, h * (1.0 - p)), // from-top
            }
            return Some(MaskTransitionDraw {
                paint: TextPaint {
                    draws: vec![TextDraw {
                        shape: TextShape::Fill(verbs),
                        color: white,
                        shadow: None,
                    }],
                },
                left_alpha: 1.0,
                right_alpha: 1.0,
                invert_mask: false,
            });
        }
        "radialWipe" => {
            let mut verbs = Vec::new();
            if p <= 0.0 {
                push_rect(&mut verbs, 0.0, 0.0, w, h);
            } else if p < 1.0 {
                let r = w.hypot(h);
                let seg_count = 4usize;
                let seg_angle = TAU / seg_count as f64;
                for i in 0..seg_count {
                    let seg_start = -FRAC_PI_2 + i as f64 * seg_angle;
                    let a0 = seg_start + p * seg_angle;
                    let a1 = seg_start + seg_angle;
                    verbs.push(PathVerb::Move([cx as f32, cy as f32]));
                    let arc_steps = 24usize;
                    for s in 0..=arc_steps {
                        let a = a0 + (a1 - a0) * (s as f64 / arc_steps as f64);
                        verbs.push(PathVerb::Line([
                            (cx + a.cos() * r) as f32,
                            (cy + a.sin() * r) as f32,
                        ]));
                    }
                    verbs.push(PathVerb::Close);
                }
            }
            return Some(MaskTransitionDraw {
                paint: TextPaint {
                    draws: vec![TextDraw {
                        shape: TextShape::Fill(verbs),
                        color: white,
                        shadow: None,
                    }],
                },
                left_alpha: 1.0,
                right_alpha: 1.0,
                invert_mask: false,
            });
        }
        _ => {}
    }

    // 3. EvenOdd aperture transitions (9 iris + 5 shape): full rect + aperture hole cut out
    let mut verbs = Vec::new();
    push_rect(&mut verbs, 0.0, 0.0, w, h);
    let is_iris = id.ends_with("Iris");
    let (left_alpha, right_alpha) = if is_iris {
        let dim = num_prop("outgoingDim", 0.06).clamp(0.0, 0.12);
        ((1.0 - dim * p) as f32, (0.9 + 0.1 * p) as f32)
    } else {
        (1.0f32, 1.0f32)
    };

    let reg_poly = |sides: usize, rot: f64| -> Vec<(f64, f64)> {
        (0..sides)
            .map(|i| {
                let a = rot + (i as f64 / sides as f64) * TAU;
                (a.cos(), a.sin())
            })
            .collect()
    };

    let iris_scale = p * w.max(h) * 1.45;
    match id {
        "arrowIris" => {
            push_polygon(
                &mut verbs,
                cx,
                cy,
                iris_scale,
                &[(0.0, -1.0), (0.68, 1.0), (0.0, 0.36), (-0.68, 1.0)],
            );
        }
        "crossIris" => {
            push_polygon(
                &mut verbs,
                cx,
                cy,
                iris_scale,
                &[
                    (-0.28, -1.0),
                    (0.28, -1.0),
                    (0.28, -0.28),
                    (1.0, -0.28),
                    (1.0, 0.28),
                    (0.28, 0.28),
                    (0.28, 1.0),
                    (-0.28, 1.0),
                    (-0.28, 0.28),
                    (-1.0, 0.28),
                    (-1.0, -0.28),
                    (-0.28, -0.28),
                ],
            );
        }
        "diamondIris" => push_polygon(&mut verbs, cx, cy, iris_scale, &reg_poly(4, -FRAC_PI_2)),
        "hexagonIris" => push_polygon(&mut verbs, cx, cy, iris_scale, &reg_poly(6, 0.0)),
        "pentagonIris" => push_polygon(&mut verbs, cx, cy, iris_scale, &reg_poly(5, -FRAC_PI_2)),
        "triangleIris" => push_polygon(&mut verbs, cx, cy, iris_scale, &reg_poly(3, -FRAC_PI_2)),
        "squareIris" => {
            push_polygon(
                &mut verbs,
                cx,
                cy,
                iris_scale,
                &[(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)],
            );
        }
        "ovalIris" => {
            let aspect = if w >= h { 1.15 } else { 0.85 };
            push_ellipse(&mut verbs, cx, cy, iris_scale * aspect, iris_scale * 0.72);
        }
        "eyeIris" => {
            let rx = iris_scale * 1.02;
            let ry = iris_scale * 0.42;
            if rx > 0.0 && ry > 0.0 {
                let pt = |x: f64, y: f64| [x as f32, y as f32];
                verbs.push(PathVerb::Move(pt(cx - rx, cy)));
                verbs.push(PathVerb::Cubic(
                    pt(cx - rx * 0.5, cy - ry),
                    pt(cx + rx * 0.5, cy - ry),
                    pt(cx + rx, cy),
                ));
                verbs.push(PathVerb::Cubic(
                    pt(cx + rx * 0.5, cy + ry),
                    pt(cx - rx * 0.5, cy + ry),
                    pt(cx - rx, cy),
                ));
                verbs.push(PathVerb::Close);
            }
        }
        "boxShape" => {
            let s = p * (w / 2.0).max(h / (2.0 * 0.62)) * 1.12;
            push_polygon(
                &mut verbs,
                cx,
                cy,
                s,
                &[(-1.0, -0.62), (1.0, -0.62), (1.0, 0.62), (-1.0, 0.62)],
            );
        }
        "starShape" => {
            let pts: Vec<(f64, f64)> = (0..10)
                .map(|i| {
                    let a = -FRAC_PI_2 + (i as f64 / 10.0) * TAU;
                    let r = if i % 2 == 0 { 1.0 } else { 0.42 };
                    (a.cos() * r, a.sin() * r)
                })
                .collect();
            push_polygon(&mut verbs, cx, cy, iris_scale, &pts);
        }
        "heartShape" => {
            let s = iris_scale;
            if s > 0.0 {
                let pt = |x: f64, y: f64| [x as f32, y as f32];
                verbs.push(PathVerb::Move(pt(cx, cy + 0.78 * s)));
                verbs.push(PathVerb::Cubic(
                    pt(cx - 1.08 * s, cy + 0.12 * s),
                    pt(cx - 0.96 * s, cy - 0.78 * s),
                    pt(cx - 0.36 * s, cy - 0.78 * s),
                ));
                verbs.push(PathVerb::Cubic(
                    pt(cx - 0.12 * s, cy - 0.78 * s),
                    pt(cx, cy - 0.58 * s),
                    pt(cx, cy - 0.42 * s),
                ));
                verbs.push(PathVerb::Cubic(
                    pt(cx, cy - 0.58 * s),
                    pt(cx + 0.12 * s, cy - 0.78 * s),
                    pt(cx + 0.36 * s, cy - 0.78 * s),
                ));
                verbs.push(PathVerb::Cubic(
                    pt(cx + 0.96 * s, cy - 0.78 * s),
                    pt(cx + 1.08 * s, cy + 0.12 * s),
                    pt(cx, cy + 0.78 * s),
                ));
                verbs.push(PathVerb::Close);
            }
        }
        "triangleLeftShape" => {
            let overscan = 2.24;
            if p > 0.0 {
                verbs.push(PathVerb::Move([0.0, 0.0]));
                verbs.push(PathVerb::Line([(w * p * overscan) as f32, 0.0]));
                verbs.push(PathVerb::Line([0.0, (h * p * overscan) as f32]));
                verbs.push(PathVerb::Close);
            }
        }
        "triangleRightShape" => {
            let overscan = 2.24;
            if p > 0.0 {
                verbs.push(PathVerb::Move([w as f32, 0.0]));
                verbs.push(PathVerb::Line([(w - w * p * overscan) as f32, 0.0]));
                verbs.push(PathVerb::Line([w as f32, (h * p * overscan) as f32]));
                verbs.push(PathVerb::Close);
            }
        }
        _ => return None,
    }
    let _ = PI;
    Some(MaskTransitionDraw {
        paint: TextPaint {
            draws: vec![TextDraw {
                shape: TextShape::FillEvenOdd(verbs),
                color: white,
                shadow: None,
            }],
        },
        left_alpha,
        right_alpha,
        invert_mask: false,
    })
}
