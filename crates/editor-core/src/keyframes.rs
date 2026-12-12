use crate::graph::{Control, Expression, Link};
use crate::transforms::{CropSettings, ResolvedTransform, normalize_crop};
use editor_types::layer::PathVertex;
use editor_types::property::{PropertyId, PropertyValue};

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
pub struct TemporalHandle {
    pub speed: Option<f64>,
    pub influence: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spatial {
    pub in_tangent: Option<[f64; 2]>,
    pub out_tangent: Option<[f64; 2]>,
    pub continuous: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnifiedKeyframe {
    pub id: Option<String>,
    pub frame: f64,
    pub value: PropertyValue,
    pub easing: Easing,
    pub config: Option<EasingConfig>,
    pub ease_in: Option<TemporalHandle>,
    pub ease_out: Option<TemporalHandle>,
    pub spatial: Option<Spatial>,
    pub source: Option<crate::project::MetadataValue>,
}

impl UnifiedKeyframe {
    pub fn scalar(frame: f64, value: f64, easing: Easing, config: Option<EasingConfig>) -> Self {
        Self {
            id: None,
            frame,
            value: PropertyValue::Scalar(value),
            easing,
            config,
            ease_in: None,
            ease_out: None,
            spatial: None,
            source: None,
        }
    }

    pub fn vec2(
        frame: f64,
        value: [f64; 2],
        easing: Easing,
        config: Option<EasingConfig>,
        ease_in: Option<TemporalHandle>,
        ease_out: Option<TemporalHandle>,
        spatial: Option<Spatial>,
    ) -> Self {
        Self {
            id: None,
            frame,
            value: PropertyValue::Vec2(value),
            easing,
            config,
            ease_in,
            ease_out,
            spatial,
            source: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyframeLane {
    pub property: PropertyId,
    pub keyframes: Vec<UnifiedKeyframe>,
}

const TRANSFORM_PROPERTIES: [PropertyId; 9] = [
    PropertyId::X,
    PropertyId::Y,
    PropertyId::Width,
    PropertyId::Height,
    PropertyId::AnchorX,
    PropertyId::AnchorY,
    PropertyId::Rotation,
    PropertyId::Opacity,
    PropertyId::CornerRadius,
];

const CROP_PROPERTIES: [PropertyId; 5] = [
    PropertyId::CropLeft,
    PropertyId::CropRight,
    PropertyId::CropTop,
    PropertyId::CropBottom,
    PropertyId::CropSoftness,
];

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ItemKeyframes {
    pub lanes: Vec<KeyframeLane>,
    pub links: Vec<Link>,
    pub expressions: Vec<Expression>,
    pub controls: Vec<Control>,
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

pub fn sanitize_spring_params(s: Spring) -> Spring {
    sanitize_spring(s)
}

pub fn interpolate(keyframes: &[UnifiedKeyframe], frame: f64, base: f64) -> f64 {
    let (Some(first), Some(last)) = (keyframes.first(), keyframes.last()) else {
        return base;
    };
    if keyframes.len() == 1 || frame <= first.frame {
        return first.value.as_scalar().unwrap_or(base);
    }
    if frame >= last.frame {
        return last.value.as_scalar().unwrap_or(base);
    }
    for pair in keyframes.windows(2) {
        let (prev, next) = (&pair[0], &pair[1]);
        if prev.frame <= frame && next.frame > frame {
            let pv = prev.value.as_scalar().unwrap_or(base);
            let nv = next.value.as_scalar().unwrap_or(pv);
            let range = next.frame - prev.frame;
            if range <= 0.0 {
                return pv;
            }
            let progress = (frame - prev.frame) / range;
            return pv + (nv - pv) * timing(progress, prev.easing, prev.config.as_ref());
        }
    }
    base
}

pub fn interpolate_path(
    keyframes: &[UnifiedKeyframe],
    frame: f64,
    base: &[PathVertex],
) -> Vec<PathVertex> {
    let (Some(first), Some(last)) = (keyframes.first(), keyframes.last()) else {
        return base.to_vec();
    };
    if keyframes.len() == 1 || frame <= first.frame {
        return first.value.as_path().unwrap_or(base).to_vec();
    }
    if frame >= last.frame {
        return last.value.as_path().unwrap_or(base).to_vec();
    }
    for pair in keyframes.windows(2) {
        let (prev, next) = (&pair[0], &pair[1]);
        if prev.frame <= frame && next.frame > frame {
            let p_verts = prev.value.as_path().unwrap_or(base);
            let n_verts = next.value.as_path().unwrap_or(p_verts);
            let range = next.frame - prev.frame;
            if range <= 0.0 || prev.easing == Easing::Hold || p_verts.len() != n_verts.len() {
                return p_verts.to_vec();
            }
            let t = timing(
                (frame - prev.frame) / range,
                prev.easing,
                prev.config.as_ref(),
            );
            let lerp = |a: f64, b: f64| a + (b - a) * t;
            return p_verts
                .iter()
                .zip(n_verts.iter())
                .map(|(a, b)| PathVertex {
                    position: [
                        lerp(a.position[0], b.position[0]),
                        lerp(a.position[1], b.position[1]),
                    ],
                    in_handle: [
                        lerp(a.in_handle[0], b.in_handle[0]),
                        lerp(a.in_handle[1], b.in_handle[1]),
                    ],
                    out_handle: [
                        lerp(a.out_handle[0], b.out_handle[0]),
                        lerp(a.out_handle[1], b.out_handle[1]),
                    ],
                })
                .collect();
        }
    }
    base.to_vec()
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
    prev: &UnifiedKeyframe,
    next: &UnifiedKeyframe,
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
    property: &PropertyId,
    keyframes: &[UnifiedKeyframe],
    frame: f64,
    base: [f64; 2],
    fps: f64,
) -> [f64; 2] {
    let (Some(first), Some(last)) = (keyframes.first(), keyframes.last()) else {
        return base;
    };
    if keyframes.len() == 1 || frame <= first.frame {
        return first.value.as_vec2().unwrap_or(base);
    }
    if frame >= last.frame {
        return last.value.as_vec2().unwrap_or(base);
    }
    for pair in keyframes.windows(2) {
        let (prev, next) = (&pair[0], &pair[1]);
        if prev.frame <= frame && next.frame > frame {
            let pv = prev.value.as_vec2().unwrap_or(base);
            let nv = next.value.as_vec2().unwrap_or(pv);
            let range = next.frame - prev.frame;
            if range <= 0.0 || prev.easing == Easing::Hold {
                return pv;
            }
            let progress = (frame - prev.frame) / range;
            let spatial = *property == PropertyId::Position
                && (prev.spatial.is_some() || next.spatial.is_some());
            if !spatial {
                let chord = (nv[0] - pv[0]).hypot(nv[1] - pv[1]);
                let p = temporal_timing(prev, next, progress, fps, chord);
                return [0, 1].map(|k| pv[k] + (nv[k] - pv[k]) * p);
            }
            let out = prev.spatial.and_then(|s| s.out_tangent).unwrap_or([0.0; 2]);
            let inn = next.spatial.and_then(|s| s.in_tangent).unwrap_or([0.0; 2]);
            if out == [0.0, 0.0] && inn == [0.0, 0.0] {
                let chord = (nv[0] - pv[0]).hypot(nv[1] - pv[1]);
                let p = temporal_timing(prev, next, progress, fps, chord);
                return [0, 1].map(|k| pv[k] + (nv[k] - pv[k]) * p);
            }
            let c1 = [pv[0] + out[0], pv[1] + out[1]];
            let c2 = [nv[0] + inn[0], nv[1] + inn[1]];
            let curve = SpatialBezier::new(pv, c1, c2, nv);
            let p = temporal_timing(prev, next, progress, fps, curve.total_length());
            let u = curve.parameter_at_arc_fraction(p);
            return curve.point(u);
        }
    }
    base
}

fn get(t: &ResolvedTransform, p: &PropertyId) -> f64 {
    match p {
        PropertyId::X => t.x,
        PropertyId::Y => t.y,
        PropertyId::Width => t.width,
        PropertyId::Height => t.height,
        PropertyId::AnchorX => t.anchor_x,
        PropertyId::AnchorY => t.anchor_y,
        PropertyId::Rotation => t.rotation,
        PropertyId::Opacity => t.opacity,
        PropertyId::CornerRadius => t.corner_radius,
        _ => unreachable!("only transform scalar properties are accessed via transform get"),
    }
}

fn set(t: &mut ResolvedTransform, p: &PropertyId, v: f64) {
    match p {
        PropertyId::X => t.x = v,
        PropertyId::Y => t.y = v,
        PropertyId::Width => t.width = v,
        PropertyId::Height => t.height = v,
        PropertyId::AnchorX => t.anchor_x = v,
        PropertyId::AnchorY => t.anchor_y = v,
        PropertyId::Rotation => t.rotation = v,
        PropertyId::Opacity => t.opacity = v,
        PropertyId::CornerRadius => t.corner_radius = v,
        _ => unreachable!("only transform scalar properties are set via transform set"),
    }
}

impl ItemKeyframes {
    pub fn lane(&self, property: &PropertyId) -> &[UnifiedKeyframe] {
        self.lanes
            .iter()
            .find(|l| &l.property == property)
            .map_or(&[], |l| l.keyframes.as_slice())
    }

    pub fn has_path_vertex_lanes(&self) -> bool {
        self.lanes.iter().any(|l| {
            !l.keyframes.is_empty()
                && matches!(
                    l.property,
                    PropertyId::MaskVertexPositionX(_)
                        | PropertyId::MaskVertexPositionY(_)
                        | PropertyId::MaskVertexInX(_)
                        | PropertyId::MaskVertexInY(_)
                        | PropertyId::MaskVertexOutX(_)
                        | PropertyId::MaskVertexOutY(_)
                )
        })
    }

    pub fn has_effect_lanes(&self) -> bool {
        self.lanes
            .iter()
            .any(|l| !l.keyframes.is_empty() && matches!(l.property, PropertyId::Effect { .. }))
    }

    pub fn effect_param_lane(
        &self,
        gpu_effect_type: &str,
        effect_id: &str,
        param_key: &str,
    ) -> &[UnifiedKeyframe] {
        self.lanes
            .iter()
            .find(|l| match &l.property {
                PropertyId::Effect {
                    gpu_effect_type: t,
                    effect_id: id,
                    param_key: k,
                } => t == gpu_effect_type && id == effect_id && k == param_key,
                _ => false,
            })
            .map_or(&[], |l| l.keyframes.as_slice())
    }

    pub fn animates_transform(&self) -> bool {
        self.lanes.iter().any(|l| {
            !l.keyframes.is_empty()
                && (l.property.is_transform_scalar()
                    || matches!(
                        l.property,
                        PropertyId::Position | PropertyId::Scale | PropertyId::Anchor
                    ))
        }) || self.links.iter().any(|l| l.enabled)
            || self.expressions.iter().any(|e| e.enabled)
    }

    pub fn animates(&self) -> bool {
        self.lanes.iter().any(|l| !l.keyframes.is_empty())
    }

    pub(crate) fn transform_raw(
        &self,
        base: &ResolvedTransform,
        frame: f64,
        fps: f64,
    ) -> ResolvedTransform {
        let mut result = *base;
        let position = self.lane(&PropertyId::Position);
        let scale = self.lane(&PropertyId::Scale);
        let anchor = self.lane(&PropertyId::Anchor);
        if !position.is_empty() {
            let [x, y] = interpolate_vector(
                &PropertyId::Position,
                position,
                frame,
                [base.x, base.y],
                fps,
            );
            (result.x, result.y) = (x, y);
        }
        if !scale.is_empty() {
            let [sx, sy] =
                interpolate_vector(&PropertyId::Scale, scale, frame, [100.0, 100.0], fps);
            result.width = base.width * (sx / 100.0);
            result.height = base.height * (sy / 100.0);
        }
        if !anchor.is_empty() {
            let [ax, ay] = interpolate_vector(
                &PropertyId::Anchor,
                anchor,
                frame,
                [base.anchor_x, base.anchor_y],
                fps,
            );
            (result.anchor_x, result.anchor_y) = (ax, ay);
        }
        for property in &TRANSFORM_PROPERTIES {
            let controlled = match property {
                PropertyId::X | PropertyId::Y => !position.is_empty(),
                PropertyId::Width | PropertyId::Height => !scale.is_empty(),
                PropertyId::AnchorX | PropertyId::AnchorY => !anchor.is_empty(),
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
        let anchor = self.lane(&PropertyId::Anchor);
        let anchor_x_explicit = !anchor.is_empty() || !self.lane(&PropertyId::AnchorX).is_empty();
        let anchor_y_explicit = !anchor.is_empty() || !self.lane(&PropertyId::AnchorY).is_empty();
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

pub(crate) fn crop_property_pixels(
    crop: Option<&CropSettings>,
    property: &PropertyId,
    dims: (f64, f64),
) -> Option<f64> {
    let resolved = normalize_crop(crop).unwrap_or_default();
    let width = 1f64.max(dims.0);
    let height = 1f64.max(dims.1);
    let reference = 1f64.max(dims.0.min(dims.1));
    let (ratio, dimension, signed) = match property {
        PropertyId::CropLeft => (resolved.left, width, false),
        PropertyId::CropRight => (resolved.right, width, false),
        PropertyId::CropTop => (resolved.top, height, false),
        PropertyId::CropBottom => (resolved.bottom, height, false),
        PropertyId::CropSoftness => (resolved.softness, reference, true),
        _ => return None,
    };
    Some(ratio_to_pixels(ratio, dimension, signed))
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
    for property in &CROP_PROPERTIES {
        let lane = keyframes.lane(property);
        if lane.is_empty() {
            continue;
        }
        let c = resolved.unwrap_or_default();
        let (ratio, dimension, signed) = match property {
            PropertyId::CropLeft => (c.left, width, false),
            PropertyId::CropRight => (c.right, width, false),
            PropertyId::CropTop => (c.top, height, false),
            PropertyId::CropBottom => (c.bottom, height, false),
            _ => (c.softness, reference, true),
        };
        let base = ratio_to_pixels(ratio, dimension, signed);
        let value = pixels_to_ratio(interpolate(lane, frame, base), dimension, signed);
        let mut next = resolved.unwrap_or_default();
        match property {
            PropertyId::CropLeft => next.left = Some(value),
            PropertyId::CropRight => next.right = Some(value),
            PropertyId::CropTop => next.top = Some(value),
            PropertyId::CropBottom => next.bottom = Some(value),
            _ => next.softness = Some(value),
        }
        resolved = normalize_crop(Some(&next));
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_holds_outside_its_keyframes() {
        let k = |frame, value| UnifiedKeyframe::scalar(frame, value, Easing::Linear, None);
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

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    fn cubic_bezier_is_bounded_at_endpoints_and_finite() {
        let x1: f64 = kani::any();
        let y1: f64 = kani::any();
        let x2: f64 = kani::any();
        let y2: f64 = kani::any();
        let t: f64 = kani::any();
        kani::assume(x1.is_finite() && x2.is_finite());
        kani::assume(y1.is_finite() && y2.is_finite() && y1.abs() <= 10.0 && y2.abs() <= 10.0);
        let b = Bezier { x1, y1, x2, y2 };
        assert!(cubic_bezier(0.0, b) == 0.0);
        assert!(cubic_bezier(1.0, b) == 1.0);
        if t.is_finite() && t >= 0.0 && t <= 1.0 {
            assert!(cubic_bezier(t, b).is_finite());
        }
    }

    #[kani::proof]
    fn scalar_interpolate_two_keys_never_panics() {
        let f0: f64 = kani::any();
        let f1: f64 = kani::any();
        let v0: f64 = kani::any();
        let v1: f64 = kani::any();
        let frame: f64 = kani::any();
        kani::assume(f0.is_finite() && f1.is_finite() && f0 < f1 && f1 - f0 <= 10_000.0);
        kani::assume(v0.is_finite() && v1.is_finite() && v0.abs() <= 1e6 && v1.abs() <= 1e6);
        kani::assume(frame.is_finite() && frame.abs() <= 1e6);
        let lane = [
            UnifiedKeyframe::scalar(f0, v0, Easing::Linear, None),
            UnifiedKeyframe::scalar(f1, v1, Easing::Linear, None),
        ];
        let out = interpolate(&lane, frame, v0);
        assert!(out.is_finite());
    }
}
