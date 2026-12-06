use crate::graph::{Expression, Link, Linkable, is_shape_property};
use crate::transforms::{CropSettings, ResolvedTransform, normalize_crop};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Hold,
    CubicBezier,
    Spring,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bezier {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

const DEFAULT_BEZIER: Bezier = Bezier {
    x1: 0.42,
    y1: 0.0,
    x2: 0.58,
    y2: 1.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub tension: f64,
    pub friction: f64,
    pub mass: f64,
}

const DEFAULT_SPRING: Spring = Spring {
    tension: 170.0,
    friction: 26.0,
    mass: 1.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EasingConfig {
    pub kind: Easing,
    pub bezier: Option<Bezier>,
    pub spring: Option<Spring>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keyframe {
    pub frame: f64,
    pub value: f64,
    pub easing: Easing,
    pub config: Option<EasingConfig>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TemporalHandle {
    pub speed: Option<f64>,
    pub influence: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spatial {
    pub in_tangent: Option<[f64; 2]>,
    pub out_tangent: Option<[f64; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorKeyframe {
    pub frame: f64,
    pub value: [f64; 2],
    pub easing: Easing,
    pub config: Option<EasingConfig>,
    pub ease_in: Option<TemporalHandle>,
    pub ease_out: Option<TemporalHandle>,
    pub spatial: Option<Spatial>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Property {
    X,
    Y,
    Width,
    Height,
    AnchorX,
    AnchorY,
    Rotation,
    Opacity,
    CornerRadius,
    CropLeft,
    CropRight,
    CropTop,
    CropBottom,
    CropSoftness,
    Volume,
    TextStyleScale,
    FontSize,
    LineHeight,
    TextPadding,
    BackgroundRadius,
    TextShadowOffsetX,
    TextShadowOffsetY,
    TextShadowBlur,
    StrokeWidth,
    TrimPathStart,
    TrimPathEnd,
    TrimPathOffset,
    TaperStartWidth,
    TaperEndWidth,
    TaperStartLength,
    TaperEndLength,
    FramingX,
    FramingY,
}

const TRANSFORM_PROPERTIES: [Property; 9] = [
    Property::X,
    Property::Y,
    Property::Width,
    Property::Height,
    Property::AnchorX,
    Property::AnchorY,
    Property::Rotation,
    Property::Opacity,
    Property::CornerRadius,
];

const CROP_PROPERTIES: [Property; 5] = [
    Property::CropLeft,
    Property::CropRight,
    Property::CropTop,
    Property::CropBottom,
    Property::CropSoftness,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VectorProperty {
    Position,
    Scale,
    Anchor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathVertexComponent {
    PositionX,
    PositionY,
    InX,
    InY,
    OutX,
    OutY,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EffectParamKey {
    pub gpu_effect_type: String,
    pub effect_id: String,
    pub param_key: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ItemKeyframes {
    pub properties: Vec<(Property, Vec<Keyframe>)>,
    pub vectors: Vec<(VectorProperty, Vec<VectorKeyframe>)>,
    pub path_vertices: Vec<(usize, PathVertexComponent, Vec<Keyframe>)>,
    pub effect_params: Vec<(EffectParamKey, Vec<Keyframe>)>,
    pub links: Vec<Link>,
    pub expressions: Vec<Expression>,
}

pub fn cubic_bezier(t: f64, p: Bezier) -> f64 {
    if !t.is_finite() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let x1 = p.x1.clamp(0.0, 1.0);
    let x2 = p.x2.clamp(0.0, 1.0);
    let cx = 3.0 * x1;
    let bx = 3.0 * (x2 - x1) - cx;
    let ax = 1.0 - cx - bx;
    let cy = 3.0 * p.y1;
    let by = 3.0 * (p.y2 - p.y1) - cy;
    let ay = 1.0 - cy - by;

    let sample_x = |u: f64| ((ax * u + bx) * u + cx) * u;
    let sample_dx = |u: f64| (3.0 * ax * u + 2.0 * bx) * u + cx;

    let mut lo = 0.0;
    let mut hi = 1.0;
    let mut curve = t;
    let mut converged = false;
    for _ in 0..8 {
        let x = sample_x(curve);
        let dx = x - t;
        let slope = sample_dx(curve);
        if dx.abs() < 1e-6 && slope.abs() >= 1e-2 {
            converged = true;
            break;
        }
        if dx < 0.0 {
            lo = curve;
        } else {
            hi = curve;
        }
        if slope.abs() < 1e-6 {
            break;
        }
        let next = curve - dx / slope;
        if next <= lo || next >= hi {
            break;
        }
        curve = next;
    }
    if !converged {
        curve = 0.5 * (lo + hi);
        for _ in 0..64 {
            let x = sample_x(curve);
            let dx = x - t;
            let slope = sample_dx(curve);
            if (dx.abs() < 1e-12 && slope.abs() >= 1e-2) || hi - lo < 1e-12 {
                break;
            }
            if dx < 0.0 {
                lo = curve;
            } else {
                hi = curve;
            }
            if hi - lo < 1e-12 {
                curve = 0.5 * (lo + hi);
                break;
            }
            curve = if slope.abs() >= 1e-6 {
                let next = curve - dx / slope;
                if next > lo && next < hi {
                    next
                } else {
                    0.5 * (lo + hi)
                }
            } else {
                0.5 * (lo + hi)
            };
        }
    }
    ((ay * curve + by) * curve + cy) * curve
}

const MIN_SPRING_PARAM: f64 = 1e-4;

fn sanitize_spring(s: Spring) -> Spring {
    Spring {
        tension: if s.tension.is_finite() {
            s.tension.max(MIN_SPRING_PARAM)
        } else {
            DEFAULT_SPRING.tension
        },
        friction: if s.friction.is_finite() {
            s.friction.max(0.0)
        } else {
            DEFAULT_SPRING.friction
        },
        mass: if s.mass.is_finite() {
            s.mass.max(MIN_SPRING_PARAM)
        } else {
            DEFAULT_SPRING.mass
        },
    }
}

pub fn spring(t: f64, s: Spring) -> f64 {
    if !t.is_finite() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let s = sanitize_spring(s);
    let omega0 = (s.tension / s.mass).sqrt();
    let zeta = s.friction / (2.0 * (s.tension * s.mass).sqrt());
    let value = if zeta < 1e-6 {
        // Undamped harmonic oscillator (friction == 0): smooth finite oscillation ending at 1.0.
        1.0 - (2.5 * std::f64::consts::PI * t).cos()
    } else if (zeta - 1.0).abs() < 1e-6 {
        let settle = 4.0 / omega0;
        let st = t * settle;
        1.0 - (-omega0 * st).exp() * (1.0 + omega0 * st)
    } else if zeta < 1.0 {
        let settle = 4.0 / (zeta * omega0);
        let st = t * settle;
        let omega_d = omega0 * (1.0 - zeta * zeta).sqrt();
        1.0 - (-zeta * omega0 * st).exp()
            * ((omega_d * st).cos() + ((zeta * omega0) / omega_d) * (omega_d * st).sin())
    } else {
        let root = (zeta * zeta - 1.0).sqrt();
        let s1 = -omega0 * (zeta - root);
        let s2 = -omega0 * (zeta + root);
        // Settling time is governed by the slow pole `-s1`, not `zeta * omega0`.
        let settle = 4.0 / (-s1);
        let st = t * settle;
        1.0 - (s2 * (s1 * st).exp() - s1 * (s2 * st).exp()) / (s2 - s1)
    };
    if value.is_finite() { value } else { 1.0 }
}

fn eased(t: f64, easing: Easing) -> f64 {
    match easing {
        Easing::Linear => t,
        Easing::EaseIn => t * t,
        Easing::EaseOut => t * (2.0 - t),
        Easing::EaseInOut => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                -1.0 + (4.0 - 2.0 * t) * t
            }
        }
        Easing::Hold => 0.0,
        Easing::CubicBezier => cubic_bezier(t, DEFAULT_BEZIER),
        Easing::Spring => spring(t, DEFAULT_SPRING),
    }
}

fn clamp_unit(t: f64) -> f64 {
    t.clamp(0.0, 1.0)
}

pub fn apply_easing(t: f64, easing: Easing) -> f64 {
    eased(clamp_unit(t), easing)
}

pub fn apply_easing_config(t: f64, config: &EasingConfig) -> f64 {
    let t = clamp_unit(t);
    match config.kind {
        Easing::CubicBezier => cubic_bezier(t, config.bezier.unwrap_or(DEFAULT_BEZIER)),
        Easing::Spring => spring(t, config.spring.unwrap_or(DEFAULT_SPRING)),
        other => eased(t, other),
    }
}

fn timing(progress: f64, easing: Easing, config: Option<&EasingConfig>) -> f64 {
    match config {
        Some(c) => apply_easing_config(progress, c),
        None => apply_easing(progress, easing),
    }
}

pub fn interpolate(keyframes: &[Keyframe], frame: f64, base: f64) -> f64 {
    let (Some(first), Some(last)) = (keyframes.first(), keyframes.last()) else {
        return base;
    };
    if keyframes.len() == 1 || frame <= first.frame {
        return first.value;
    }
    if frame >= last.frame {
        return last.value;
    }
    for pair in keyframes.windows(2) {
        let (prev, next) = (&pair[0], &pair[1]);
        if prev.frame <= frame && next.frame > frame {
            let range = next.frame - prev.frame;
            if range <= 0.0 {
                return prev.value;
            }
            let progress = (frame - prev.frame) / range;
            return prev.value
                + (next.value - prev.value) * timing(progress, prev.easing, prev.config.as_ref());
        }
    }
    base
}

const DEFAULT_INFLUENCE: f64 = 100.0 / 3.0;

const GL5_NODES: [f64; 5] = [
    -0.906_179_845_938_664,
    -0.538_469_310_105_683_1,
    0.0,
    0.538_469_310_105_683_1,
    0.906_179_845_938_664,
];
const GL5_WEIGHTS: [f64; 5] = [
    0.236_926_885_056_189_1,
    0.478_628_670_499_366_5,
    0.568_888_888_888_888_9,
    0.478_628_670_499_366_5,
    0.236_926_885_056_189_1,
];
const SPATIAL_LUT_SEGMENTS: usize = 64;

struct SpatialBezier {
    p0: [f64; 2],
    c1: [f64; 2],
    c2: [f64; 2],
    p3: [f64; 2],
    cum_s: [f64; SPATIAL_LUT_SEGMENTS + 1],
}

impl SpatialBezier {
    fn new(p0: [f64; 2], c1: [f64; 2], c2: [f64; 2], p3: [f64; 2]) -> Self {
        let mut s = Self {
            p0,
            c1,
            c2,
            p3,
            cum_s: [0.0; SPATIAL_LUT_SEGMENTS + 1],
        };
        let mut total = 0.0;
        let inv_n = 1.0 / SPATIAL_LUT_SEGMENTS as f64;
        for i in 0..SPATIAL_LUT_SEGMENTS {
            let a = i as f64 * inv_n;
            let b = (i + 1) as f64 * inv_n;
            total += s.segment_arc_length(a, b);
            s.cum_s[i + 1] = total;
        }
        s
    }

    fn total_length(&self) -> f64 {
        self.cum_s[SPATIAL_LUT_SEGMENTS]
    }

    fn speed(&self, u: f64) -> f64 {
        let inv = 1.0 - u;
        let w0 = 3.0 * inv * inv;
        let w1 = 6.0 * inv * u;
        let w2 = 3.0 * u * u;
        let dx = w0 * (self.c1[0] - self.p0[0])
            + w1 * (self.c2[0] - self.c1[0])
            + w2 * (self.p3[0] - self.c2[0]);
        let dy = w0 * (self.c1[1] - self.p0[1])
            + w1 * (self.c2[1] - self.c1[1])
            + w2 * (self.p3[1] - self.c2[1]);
        dx.hypot(dy)
    }

    fn segment_arc_length(&self, a: f64, b: f64) -> f64 {
        let half = 0.5 * (b - a);
        let mid = 0.5 * (a + b);
        let mut sum = 0.0;
        for k in 0..5 {
            sum += GL5_WEIGHTS[k] * self.speed(mid + half * GL5_NODES[k]);
        }
        half * sum
    }

    fn point(&self, u: f64) -> [f64; 2] {
        let inv = 1.0 - u;
        let (w0, w1, w2, w3) = (
            inv * inv * inv,
            3.0 * inv * inv * u,
            3.0 * inv * u * u,
            u * u * u,
        );
        [0, 1].map(|k| w0 * self.p0[k] + w1 * self.c1[k] + w2 * self.c2[k] + w3 * self.p3[k])
    }

    fn parameter_at_arc_fraction(&self, p: f64) -> f64 {
        let total = self.total_length();
        if total <= f64::EPSILON || p <= 0.0 {
            return 0.0;
        }
        if p >= 1.0 {
            return 1.0;
        }
        let target = p * total;
        // Binary search cumulative LUT for segment i with cum_s[i] <= target <= cum_s[i + 1].
        let mut lo_i = 0usize;
        let mut hi_i = SPATIAL_LUT_SEGMENTS;
        while lo_i + 1 < hi_i {
            let mid = (lo_i + hi_i) / 2;
            if self.cum_s[mid] <= target {
                lo_i = mid;
            } else {
                hi_i = mid;
            }
        }
        let inv_n = 1.0 / SPATIAL_LUT_SEGMENTS as f64;
        let seg_start = lo_i as f64 * inv_n;
        let mut lo = seg_start;
        let mut hi = (lo_i + 1) as f64 * inv_n;
        let s0 = self.cum_s[lo_i];
        let seg_len = self.cum_s[lo_i + 1] - s0;
        if seg_len <= f64::EPSILON {
            return lo;
        }
        let local_target = target - s0;
        let mut u = lo + (local_target / seg_len) * (hi - lo);
        for _ in 0..16 {
            let s = self.segment_arc_length(seg_start, u);
            let err = s - local_target;
            if err.abs() <= 1e-9 * total.max(1.0) {
                break;
            }
            if err < 0.0 {
                lo = u;
            } else {
                hi = u;
            }
            if hi - lo < 1e-12 {
                u = 0.5 * (lo + hi);
                break;
            }
            let spd = self.speed(u);
            u = if spd >= 1e-6 {
                let next = u - err / spd;
                if next > lo && next < hi {
                    next
                } else {
                    0.5 * (lo + hi)
                }
            } else {
                0.5 * (lo + hi)
            };
        }
        u
    }
}

fn temporal_timing(
    prev: &VectorKeyframe,
    next: &VectorKeyframe,
    progress: f64,
    fps: f64,
    distance: f64,
) -> f64 {
    let fallback = || timing(progress, prev.easing, prev.config.as_ref());
    if prev.ease_out.is_none() && next.ease_in.is_none() {
        return fallback();
    }
    let duration = (next.frame - prev.frame) / 1f64.max(fps);
    if duration <= 0.0 || distance <= f64::EPSILON {
        return fallback();
    }
    let average = distance / duration;
    let handle = |h: Option<TemporalHandle>| {
        let influence = (h
            .and_then(|h| h.influence)
            .unwrap_or(DEFAULT_INFLUENCE)
            .clamp(0.0, 100.0))
            / 100.0;
        let speed = 0f64.max(h.and_then(|h| h.speed).unwrap_or(average));
        (influence, speed)
    };
    let (out_influence, out_speed) = handle(prev.ease_out);
    let (in_influence, in_speed) = handle(next.ease_in);
    cubic_bezier(
        progress,
        Bezier {
            x1: out_influence,
            y1: out_influence * (out_speed / average),
            x2: 1.0 - in_influence,
            y2: 1.0 - in_influence * (in_speed / average),
        },
    )
}

pub fn interpolate_vector(
    property: VectorProperty,
    keyframes: &[VectorKeyframe],
    frame: f64,
    base: [f64; 2],
    fps: f64,
) -> [f64; 2] {
    let (Some(first), Some(last)) = (keyframes.first(), keyframes.last()) else {
        return base;
    };
    if keyframes.len() == 1 || frame <= first.frame {
        return first.value;
    }
    if frame >= last.frame {
        return last.value;
    }
    for pair in keyframes.windows(2) {
        let (prev, next) = (&pair[0], &pair[1]);
        if prev.frame <= frame && next.frame > frame {
            let range = next.frame - prev.frame;
            if range <= 0.0 || prev.easing == Easing::Hold {
                return prev.value;
            }
            let progress = (frame - prev.frame) / range;
            let spatial = property == VectorProperty::Position
                && (prev.spatial.is_some() || next.spatial.is_some());
            if !spatial {
                let chord = (next.value[0] - prev.value[0]).hypot(next.value[1] - prev.value[1]);
                let p = temporal_timing(prev, next, progress, fps, chord);
                return [0, 1].map(|k| prev.value[k] + (next.value[k] - prev.value[k]) * p);
            }
            let out = prev.spatial.and_then(|s| s.out_tangent).unwrap_or([0.0; 2]);
            let inn = next.spatial.and_then(|s| s.in_tangent).unwrap_or([0.0; 2]);
            if out == [0.0, 0.0] && inn == [0.0, 0.0] {
                let chord = (next.value[0] - prev.value[0]).hypot(next.value[1] - prev.value[1]);
                let p = temporal_timing(prev, next, progress, fps, chord);
                return [0, 1].map(|k| prev.value[k] + (next.value[k] - prev.value[k]) * p);
            }
            let c1 = [prev.value[0] + out[0], prev.value[1] + out[1]];
            let c2 = [next.value[0] + inn[0], next.value[1] + inn[1]];
            let curve = SpatialBezier::new(prev.value, c1, c2, next.value);
            let p = temporal_timing(prev, next, progress, fps, curve.total_length());
            let u = curve.parameter_at_arc_fraction(p);
            return curve.point(u);
        }
    }
    base
}

fn get(t: &ResolvedTransform, p: Property) -> f64 {
    match p {
        Property::X => t.x,
        Property::Y => t.y,
        Property::Width => t.width,
        Property::Height => t.height,
        Property::AnchorX => t.anchor_x,
        Property::AnchorY => t.anchor_y,
        Property::Rotation => t.rotation,
        Property::Opacity => t.opacity,
        Property::CornerRadius => t.corner_radius,
        _ => unreachable!("a crop property is not a transform's"),
    }
}

fn set(t: &mut ResolvedTransform, p: Property, v: f64) {
    match p {
        Property::X => t.x = v,
        Property::Y => t.y = v,
        Property::Width => t.width = v,
        Property::Height => t.height = v,
        Property::AnchorX => t.anchor_x = v,
        Property::AnchorY => t.anchor_y = v,
        Property::Rotation => t.rotation = v,
        Property::Opacity => t.opacity = v,
        Property::CornerRadius => t.corner_radius = v,
        _ => unreachable!("a crop property is not a transform's"),
    }
}

impl ItemKeyframes {
    pub fn lane(&self, property: Property) -> &[Keyframe] {
        self.properties
            .iter()
            .find(|(p, _)| *p == property)
            .map_or(&[], |(_, k)| k.as_slice())
    }

    pub fn vector_lane(&self, property: VectorProperty) -> &[VectorKeyframe] {
        self.vectors
            .iter()
            .find(|(p, _)| *p == property)
            .map_or(&[], |(_, k)| k.as_slice())
    }

    pub fn path_vertex_lane(&self, index: usize, component: PathVertexComponent) -> &[Keyframe] {
        self.path_vertices
            .iter()
            .find(|(i, c, _)| *i == index && *c == component)
            .map_or(&[], |(_, _, k)| k.as_slice())
    }

    pub fn effect_param_lane(
        &self,
        gpu_effect_type: &str,
        effect_id: &str,
        param_key: &str,
    ) -> &[Keyframe] {
        self.effect_params
            .iter()
            .find(|(key, _)| {
                key.gpu_effect_type == gpu_effect_type
                    && key.effect_id == effect_id
                    && key.param_key == param_key
            })
            .map_or(&[], |(_, k)| k.as_slice())
    }

    pub fn animates_transform(&self) -> bool {
        self.properties.iter().any(|(_, k)| !k.is_empty())
            || self.vectors.iter().any(|(_, k)| !k.is_empty())
            || self.links.iter().any(|l| l.enabled)
            || self.expressions.iter().any(|e| e.enabled)
    }

    pub fn animates(&self) -> bool {
        self.properties.iter().any(|(_, k)| !k.is_empty())
            || self.vectors.iter().any(|(_, k)| !k.is_empty())
            || self.path_vertices.iter().any(|(_, _, k)| !k.is_empty())
            || self.effect_params.iter().any(|(_, k)| !k.is_empty())
    }

    pub(crate) fn transform_raw(
        &self,
        base: &ResolvedTransform,
        frame: f64,
        fps: f64,
    ) -> ResolvedTransform {
        let mut result = *base;
        let position = self.vector_lane(VectorProperty::Position);
        let scale = self.vector_lane(VectorProperty::Scale);
        let anchor = self.vector_lane(VectorProperty::Anchor);
        if !position.is_empty() {
            let [x, y] = interpolate_vector(
                VectorProperty::Position,
                position,
                frame,
                [base.x, base.y],
                fps,
            );
            (result.x, result.y) = (x, y);
        }
        if !scale.is_empty() {
            let [sx, sy] =
                interpolate_vector(VectorProperty::Scale, scale, frame, [100.0, 100.0], fps);
            result.width = base.width * (sx / 100.0);
            result.height = base.height * (sy / 100.0);
        }
        if !anchor.is_empty() {
            let [ax, ay] = interpolate_vector(
                VectorProperty::Anchor,
                anchor,
                frame,
                [base.anchor_x, base.anchor_y],
                fps,
            );
            (result.anchor_x, result.anchor_y) = (ax, ay);
        }
        for property in TRANSFORM_PROPERTIES {
            let controlled = match property {
                Property::X | Property::Y => !position.is_empty(),
                Property::Width | Property::Height => !scale.is_empty(),
                Property::AnchorX | Property::AnchorY => !anchor.is_empty(),
                _ => false,
            };
            if !controlled {
                let v = interpolate(self.lane(property), frame, get(base, property));
                set(&mut result, property, v);
            }
        }
        result
    }

    pub fn transform(&self, base: &ResolvedTransform, frame: f64, fps: f64) -> ResolvedTransform {
        let mut result = self.transform_raw(base, frame, fps);
        let anchor = self.vector_lane(VectorProperty::Anchor);
        let anchor_x_explicit = !anchor.is_empty() || !self.lane(Property::AnchorX).is_empty();
        let anchor_y_explicit = !anchor.is_empty() || !self.lane(Property::AnchorY).is_empty();
        result.rescale_anchor(base, anchor_x_explicit, anchor_y_explicit, true, true);
        result
    }
}

fn ratio_to_pixels(ratio: Option<f64>, dimension: f64, signed: bool) -> f64 {
    if !dimension.is_finite() || dimension <= 0.0 {
        return 0.0;
    }
    let r = ratio.unwrap_or(0.0);
    let r = if signed { signed_unit(r) } else { unit(r) };
    r * dimension
}

fn pixels_to_ratio(pixels: f64, dimension: f64, signed: bool) -> f64 {
    if !dimension.is_finite() || dimension <= 0.0 {
        return 0.0;
    }
    let r = pixels / dimension;
    if signed { signed_unit(r) } else { unit(r) }
}

fn unit(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else if v >= 1.0 {
        1.0
    } else {
        v
    }
}

fn signed_unit(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        v.clamp(-1.0, 1.0)
    }
}

pub fn animated_crop(
    crop: Option<&CropSettings>,
    keyframes: Option<&ItemKeyframes>,
    frame: f64,
    dims: (f64, f64),
) -> Option<CropSettings> {
    let mut resolved = normalize_crop(crop);
    let Some(keyframes) = keyframes else {
        return resolved;
    };
    let width = 1f64.max(dims.0);
    let height = 1f64.max(dims.1);
    let reference = 1f64.max(dims.0.min(dims.1));
    for property in CROP_PROPERTIES {
        let lane = keyframes.lane(property);
        if lane.is_empty() {
            continue;
        }
        let c = resolved.unwrap_or_default();
        let (ratio, dimension, signed) = match property {
            Property::CropLeft => (c.left, width, false),
            Property::CropRight => (c.right, width, false),
            Property::CropTop => (c.top, height, false),
            Property::CropBottom => (c.bottom, height, false),
            _ => (c.softness, reference, true),
        };
        let base = ratio_to_pixels(ratio, dimension, signed);
        let value = pixels_to_ratio(interpolate(lane, frame, base), dimension, signed);
        let mut next = resolved.unwrap_or_default();
        match property {
            Property::CropLeft => next.left = Some(value),
            Property::CropRight => next.right = Some(value),
            Property::CropTop => next.top = Some(value),
            Property::CropBottom => next.bottom = Some(value),
            _ => next.softness = Some(value),
        }
        resolved = normalize_crop(Some(&next));
    }
    resolved
}

fn number(map: &Map<String, Value>, key: &str, what: &str) -> Result<Option<f64>, String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("{what}: `{key}` is not a number")),
    }
}

fn required(map: &Map<String, Value>, key: &str, what: &str) -> Result<f64, String> {
    number(map, key, what)?.ok_or_else(|| format!("{what} has no `{key}`"))
}

fn object<'a>(v: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| format!("{what} is not an object"))
}

fn list<'a>(map: &'a Map<String, Value>, key: &str, what: &str) -> Result<&'a [Value], String> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(l)) => Ok(l),
        Some(_) => Err(format!("{what}: `{key}` is not a list")),
    }
}

fn warn_unknown(map: &Map<String, Value>, keys: &[&str], what: &str, warnings: &mut Vec<String>) {
    for k in map.keys() {
        if !keys.contains(&k.as_str()) {
            warnings.push(format!("{what} has unknown field `{k}` (ignored)"));
        }
    }
}

fn easing(v: Option<&Value>, what: &str) -> Result<Easing, String> {
    Ok(match v.and_then(Value::as_str) {
        Some("linear") => Easing::Linear,
        Some("ease-in") => Easing::EaseIn,
        Some("ease-out") => Easing::EaseOut,
        Some("ease-in-out") => Easing::EaseInOut,
        Some("hold") => Easing::Hold,
        Some("cubic-bezier") => Easing::CubicBezier,
        Some("spring") => Easing::Spring,
        _ => {
            return Err(format!(
                "{what} has the easing {v:?}, which v2 does not know"
            ));
        }
    })
}

fn easing_config(
    v: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<EasingConfig>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let what = format!("{what}'s easing config");
    let map = object(v, &what)?;
    warn_unknown(map, &["type", "bezier", "spring"], &what, warnings);
    let bezier = match map.get("bezier").filter(|v| !v.is_null()) {
        Some(b) => {
            let b = object(b, &what)?;
            Some(Bezier {
                x1: required(b, "x1", &what)?,
                y1: required(b, "y1", &what)?,
                x2: required(b, "x2", &what)?,
                y2: required(b, "y2", &what)?,
            })
        }
        None => None,
    };
    let spring = match map.get("spring").filter(|v| !v.is_null()) {
        Some(s) => {
            let s = object(s, &what)?;
            Some(sanitize_spring(Spring {
                tension: required(s, "tension", &what)?,
                friction: required(s, "friction", &what)?,
                mass: required(s, "mass", &what)?,
            }))
        }
        None => None,
    };
    Ok(Some(EasingConfig {
        kind: easing(map.get("type"), &what)?,
        bezier,
        spring,
    }))
}

fn enabled(map: &Map<String, Value>, what: &str) -> Result<bool, String> {
    map.get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{what}: a link or an expression has no `enabled`"))
}

fn linkable(name: &str, enabled: bool, what: &str) -> Result<Option<Linkable>, String> {
    if let Some(l) = Linkable::parse(name) {
        return Ok(Some(l));
    }
    if is_shape_property(name) && enabled {
        return Err(format!(
            "{what} link or express a shape's `{name}`, which v2 does not evaluate yet"
        ));
    }
    if property(name).is_some() || is_shape_property(name) {
        return Ok(None);
    }
    Err(format!(
        "{what} name the property `{name}`, which v2 does not know"
    ))
}

fn link(v: &Value, what: &str, warnings: &mut Vec<String>) -> Result<Option<Link>, String> {
    let map = object(v, what)?;
    warn_unknown(
        map,
        &[
            "type",
            "targetProperty",
            "sourceItemId",
            "sourceProperty",
            "enabled",
            "timeOffsetFrames",
        ],
        what,
        warnings,
    );
    let on = enabled(map, what)?;
    let name = |key: &str| map.get(key).and_then(Value::as_str).unwrap_or_default();
    let target = linkable(name("targetProperty"), on, what)?;
    let source = linkable(name("sourceProperty"), on, what)?;
    let source_item = map
        .get("sourceItemId")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what}: a link has no `sourceItemId`"))?;
    Ok(target.map(|target| Link {
        target,
        source_item: source_item.to_owned(),
        source,
        enabled: on,
        offset: required(map, "timeOffsetFrames", what).unwrap_or(0.0),
    }))
}

fn expression(
    v: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<Expression>, String> {
    let map = object(v, what)?;
    warn_unknown(
        map,
        &["type", "targetProperty", "source", "enabled"],
        what,
        warnings,
    );
    if map.get("type").and_then(Value::as_str) != Some("expression") {
        return Err(format!("{what}: an expression of an unknown type"));
    }
    let on = enabled(map, what)?;
    let source = map
        .get("source")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what}: an expression has no `source`"))?;
    if on {
        for (_, name) in crate::expression::referenced_properties(source) {
            if is_shape_property(&name) {
                return Err(format!(
                    "{what} read a shape's `{name}` in an expression, which v2 does not evaluate yet"
                ));
            }
        }
    }
    let target = linkable(
        map.get("targetProperty")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        on,
        what,
    )?;
    Ok(target.map(|target| Expression {
        target,
        source: source.to_owned(),
        enabled: on,
    }))
}

fn property(name: &str) -> Option<Property> {
    Some(match name {
        "x" => Property::X,
        "y" => Property::Y,
        "width" => Property::Width,
        "height" => Property::Height,
        "anchorX" => Property::AnchorX,
        "anchorY" => Property::AnchorY,
        "rotation" => Property::Rotation,
        "opacity" => Property::Opacity,
        "cornerRadius" => Property::CornerRadius,
        "cropLeft" => Property::CropLeft,
        "cropRight" => Property::CropRight,
        "cropTop" => Property::CropTop,
        "cropBottom" => Property::CropBottom,
        "cropSoftness" => Property::CropSoftness,
        "volume" => Property::Volume,
        "textStyleScale" => Property::TextStyleScale,
        "fontSize" => Property::FontSize,
        "lineHeight" => Property::LineHeight,
        "textPadding" => Property::TextPadding,
        "backgroundRadius" => Property::BackgroundRadius,
        "textShadowOffsetX" => Property::TextShadowOffsetX,
        "textShadowOffsetY" => Property::TextShadowOffsetY,
        "textShadowBlur" => Property::TextShadowBlur,
        "strokeWidth" => Property::StrokeWidth,
        "trimPathStart" => Property::TrimPathStart,
        "trimPathEnd" => Property::TrimPathEnd,
        "trimPathOffset" => Property::TrimPathOffset,
        "taperStartWidth" => Property::TaperStartWidth,
        "taperEndWidth" => Property::TaperEndWidth,
        "taperStartLength" => Property::TaperStartLength,
        "taperEndLength" => Property::TaperEndLength,
        "framingX" => Property::FramingX,
        "framingY" => Property::FramingY,
        _ => return None,
    })
}

fn pair(v: Option<&Value>, what: &str) -> Result<Option<[f64; 2]>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let m = object(v, what)?;
    Ok(Some([required(m, "x", what)?, required(m, "y", what)?]))
}

fn temporal(
    v: Option<&Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<TemporalHandle>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let m = object(v, what)?;
    warn_unknown(m, &["speed", "influence"], what, warnings);
    Ok(Some(TemporalHandle {
        speed: number(m, "speed", what)?,
        influence: number(m, "influence", what)?,
    }))
}

pub(crate) fn parse_scalar_keyframe_with_warnings(
    v: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Keyframe, String> {
    let k = object(v, what)?;
    warn_unknown(
        k,
        &["id", "frame", "value", "easing", "easingConfig", "source"],
        what,
        warnings,
    );
    Ok(Keyframe {
        frame: required(k, "frame", what)?,
        value: required(k, "value", what)?,
        easing: easing(k.get("easing"), what)?,
        config: easing_config(k.get("easingConfig"), what, warnings)?,
    })
}

fn parse_path_vertex_property(name: &str) -> Option<(usize, PathVertexComponent)> {
    let rest = name.strip_prefix("pathVertex:")?;
    let (idx_str, comp_str) = rest.split_once(':')?;
    if idx_str.is_empty() || !idx_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let idx: usize = idx_str.parse().ok()?;
    let comp = match comp_str {
        "positionX" => PathVertexComponent::PositionX,
        "positionY" => PathVertexComponent::PositionY,
        "inX" => PathVertexComponent::InX,
        "inY" => PathVertexComponent::InY,
        "outX" => PathVertexComponent::OutX,
        "outY" => PathVertexComponent::OutY,
        _ => return None,
    };
    Some((idx, comp))
}

fn parse_effect_property(name: &str) -> Option<EffectParamKey> {
    let rest = name.strip_prefix("effect:")?;
    let mut parts = rest.split(':');
    let gpu_effect_type = parts.next()?;
    let effect_id = parts.next()?;
    let param_key = parts.next()?;
    if parts.next().is_some()
        || gpu_effect_type.is_empty()
        || effect_id.is_empty()
        || param_key.is_empty()
    {
        return None;
    }
    Some(EffectParamKey {
        gpu_effect_type: gpu_effect_type.to_owned(),
        effect_id: effect_id.to_owned(),
        param_key: param_key.to_owned(),
    })
}

pub fn parse_item_keyframes(v: &Value) -> Result<(String, ItemKeyframes), String> {
    parse_item_keyframes_with_warnings(v, &mut Vec::new())
}

pub fn parse_item_keyframes_with_warnings(
    v: &Value,
    warnings: &mut Vec<String>,
) -> Result<(String, ItemKeyframes), String> {
    let map = object(v, "a keyframes entry")?;
    let id = map
        .get("itemId")
        .and_then(Value::as_str)
        .ok_or("a keyframes entry has no `itemId`")?
        .to_owned();
    let what = format!("the keyframes of `{id}`");
    warn_unknown(
        map,
        &[
            "itemId",
            "animationVersion",
            "properties",
            "vectorProperties",
            "separatedVectorProperties",
            "propertyLinks",
            "expressions",
        ],
        &what,
        warnings,
    );
    let mut out = ItemKeyframes::default();
    for entry in list(map, "propertyLinks", &what)? {
        out.links.extend(link(entry, &what, warnings)?);
    }
    let mut legacy = Vec::new();
    for entry in list(map, "expressions", &what)? {
        match object(entry, &what)?.get("type").and_then(Value::as_str) {
            Some("link") => legacy.extend(link(entry, &what, warnings)?),
            _ => out.expressions.extend(expression(entry, &what, warnings)?),
        }
    }
    out.links.extend(legacy);
    for lane in list(map, "properties", &what)? {
        let lane = object(lane, &what)?;
        warn_unknown(lane, &["property", "keyframes"], &what, warnings);
        let name = lane
            .get("property")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut keyframes = Vec::new();
        for k in list(lane, "keyframes", &what)? {
            keyframes.push(parse_scalar_keyframe_with_warnings(k, &what, warnings)?);
        }
        if let Some(p) = property(name) {
            out.properties.push((p, keyframes));
        } else if let Some((idx, comp)) = parse_path_vertex_property(name) {
            out.path_vertices.push((idx, comp, keyframes));
        } else if let Some(key) = parse_effect_property(name) {
            out.effect_params.push((key, keyframes));
        } else {
            return Err(format!(
                "{what} animate `{name}`, which v2 does not draw yet"
            ));
        }
    }
    for lane in list(map, "vectorProperties", &what)? {
        let lane = object(lane, &what)?;
        warn_unknown(lane, &["property", "keyframes"], &what, warnings);
        let p = match lane.get("property").and_then(Value::as_str) {
            Some("position") => VectorProperty::Position,
            Some("scale") => VectorProperty::Scale,
            Some("anchor") => VectorProperty::Anchor,
            other => {
                return Err(format!(
                    "{what} have the coupled lane {other:?}, which v2 does not know"
                ));
            }
        };
        let mut keyframes = Vec::new();
        for k in list(lane, "keyframes", &what)? {
            let k = object(k, &what)?;
            warn_unknown(
                k,
                &[
                    "id",
                    "frame",
                    "value",
                    "easing",
                    "easingConfig",
                    "temporalEase",
                    "spatial",
                    "source",
                ],
                &what,
                warnings,
            );
            let ease = match k.get("temporalEase").filter(|v| !v.is_null()) {
                Some(t) => {
                    let t = object(t, &what)?;
                    warn_unknown(t, &["in", "out"], &what, warnings);
                    (
                        temporal(t.get("in"), &what, warnings)?,
                        temporal(t.get("out"), &what, warnings)?,
                    )
                }
                None => (None, None),
            };
            let spatial = match k.get("spatial").filter(|v| !v.is_null()) {
                Some(s) => {
                    let s = object(s, &what)?;
                    warn_unknown(
                        s,
                        &["inTangent", "outTangent", "continuous"],
                        &what,
                        warnings,
                    );
                    Some(Spatial {
                        in_tangent: pair(s.get("inTangent"), &what)?,
                        out_tangent: pair(s.get("outTangent"), &what)?,
                    })
                }
                None => None,
            };
            keyframes.push(VectorKeyframe {
                frame: required(k, "frame", &what)?,
                value: pair(k.get("value"), &what)?
                    .ok_or_else(|| format!("{what}: a keyframe has no value"))?,
                easing: easing(k.get("easing"), &what)?,
                config: easing_config(k.get("easingConfig"), &what, warnings)?,
                ease_in: ease.0,
                ease_out: ease.1,
                spatial,
            });
        }
        out.vectors.push((p, keyframes));
    }
    Ok((id, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_holds_outside_its_keyframes() {
        let k = |frame, value| Keyframe {
            frame,
            value,
            easing: Easing::Linear,
            config: None,
        };
        let lane = [k(10.0, 0.0), k(20.0, 100.0)];
        assert_eq!(interpolate(&lane, 0.0, 7.0), 0.0);
        assert_eq!(interpolate(&lane, 15.0, 7.0), 50.0);
        assert_eq!(interpolate(&lane, 25.0, 7.0), 100.0);
        assert_eq!(interpolate(&[], 25.0, 7.0), 7.0);
    }

    #[test]
    fn the_bezier_keeps_its_overshoot() {
        let over = Bezier {
            x1: 0.1,
            y1: 4.0,
            x2: 0.3,
            y2: 2.0,
        };
        assert!(cubic_bezier(0.2, over) > 1.0);
        assert_eq!(cubic_bezier(0.0, over), 0.0);
        assert_eq!(cubic_bezier(1.0, over), 1.0);
    }
}
