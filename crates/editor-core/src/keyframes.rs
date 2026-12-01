//! Keyframes, as 0.1.11 stores and evaluates them (`studio/src/types/keyframe.ts`; `shared/utils/easing.ts`,
//! `features/keyframes/utils/interpolation.ts`, `vector-interpolation.ts`, `animated-transform-resolver.ts`,
//! `animated-crop-resolver.ts`), operation for operation in f64, held to 0.1.11's answers by `tests/keyframes_oracle.rs`.
//! A keyframe's frame is relative to its item's start; a lane holds its first value before it and its last after it;
//! the easing of the keyframe a segment starts from shapes the segment. What the canvas renderer reads: the nine
//! transform properties (scalar lanes, and the coupled position, scale and anchor lanes, which win over the scalar
//! lanes of the properties they set) and the five crop properties. Links and expressions are refused by the reader.

use crate::graph::{Expression, Link, Linkable, is_shape_property};
use crate::transforms::{CropSettings, ResolvedTransform, normalize_crop};
use serde_json::{Map, Value};

/// An easing (`EasingType`).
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

/// A cubic Bézier timing curve's two control points (`BezierControlPoints`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bezier {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

/// `DEFAULT_BEZIER_POINTS`.
const DEFAULT_BEZIER: Bezier = Bezier {
    x1: 0.42,
    y1: 0.0,
    x2: 0.58,
    y2: 1.0,
};

/// A spring's parameters (`SpringParameters`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub tension: f64,
    pub friction: f64,
    pub mass: f64,
}

/// `DEFAULT_SPRING_PARAMS`.
const DEFAULT_SPRING: Spring = Spring {
    tension: 170.0,
    friction: 26.0,
    mass: 1.0,
};

/// An easing with its parameters (`EasingConfig`); when a keyframe has one, it is read instead of the keyframe's easing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EasingConfig {
    pub kind: Easing,
    pub bezier: Option<Bezier>,
    pub spring: Option<Spring>,
}

/// A keyframe of a scalar lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keyframe {
    pub frame: f64,
    pub value: f64,
    pub easing: Easing,
    pub config: Option<EasingConfig>,
}

/// One side of a vector keyframe's temporal ease (`TemporalEaseHandle`): speed in property units a second, influence in
/// percent; an absent side is no handle, a side with neither value is a handle at their defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TemporalHandle {
    pub speed: Option<f64>,
    pub influence: Option<f64>,
}

/// A position keyframe's spatial tangents (offsets from its value); present at all, it makes its segments Bézier paths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spatial {
    pub in_tangent: Option<[f64; 2]>,
    pub out_tangent: Option<[f64; 2]>,
}

/// A keyframe of a coupled lane (`VectorKeyframe`).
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

/// The scalar properties the canvas renderer animates.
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
    /// An audio clip's gain in dB (`runtime/renderer/audio`), not drawn.
    Volume,
    /// A text's own properties (`TEXT_ANIMATABLE_PROPERTIES`): `editor_core::compose::animated_text`.
    TextStyleScale,
    FontSize,
    LineHeight,
    TextPadding,
    BackgroundRadius,
    TextShadowOffsetX,
    TextShadowOffsetY,
    TextShadowBlur,
    StrokeWidth,
    /// A shape's own animatable properties (`SHAPE_ANIMATABLE_PROPERTIES`, M6).
    TrimPathStart,
    TrimPathEnd,
    TrimPathOffset,
    TaperStartWidth,
    TaperEndWidth,
    TaperStartLength,
    TaperEndLength,
    /// Stabilization framing offsets (`framingX`, `framingY`), clamped -1..1 by the stage.
    FramingX,
    FramingY,
}

/// `ANIMATABLE_TRANSFORM_PROPERTIES`.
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

/// `CROP_ANIMATABLE_PROPERTIES`, in the order they are applied.
const CROP_PROPERTIES: [Property; 5] = [
    Property::CropLeft,
    Property::CropRight,
    Property::CropTop,
    Property::CropBottom,
    Property::CropSoftness,
];

/// The coupled lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VectorProperty {
    Position,
    Scale,
    Anchor,
}

/// One component of a path mask vertex (`PathVertexAnimatableComponent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathVertexComponent {
    PositionX,
    PositionY,
    InX,
    InY,
    OutX,
    OutY,
}

/// One animated GPU effect parameter key (`effect:<gpuEffectType>:<effectId>:<paramKey>`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EffectParamKey {
    pub gpu_effect_type: String,
    pub effect_id: String,
    pub param_key: String,
}

/// An item's keyframes (`ItemKeyframes`): its lanes in the order stored (a repeated property: the first is read), its
/// path-vertex and GPU-effect parameter lanes, its direct links (`getDirectPropertyLinks`: `propertyLinks`, then the
/// links stored among `expressions` by older projects) and its expressions, each kept only where 0.1.11's drawing reads
/// it (`crate::graph`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ItemKeyframes {
    pub properties: Vec<(Property, Vec<Keyframe>)>,
    pub vectors: Vec<(VectorProperty, Vec<VectorKeyframe>)>,
    pub path_vertices: Vec<(usize, PathVertexComponent, Vec<Keyframe>)>,
    pub effect_params: Vec<(EffectParamKey, Vec<Keyframe>)>,
    pub links: Vec<Link>,
    pub expressions: Vec<Expression>,
}

// ---- easing (`shared/utils/easing.ts`)

/// `cubicBezier`: x solved for `t` by eight Newton steps (stopping within 1e-6, or on a flat slope), the parameter kept in
/// 0..1 after each step, then y; an overshoot of y is kept.
pub fn cubic_bezier(t: f64, p: Bezier) -> f64 {
    if t == 0.0 {
        return 0.0;
    }
    if t == 1.0 {
        return 1.0;
    }
    let cx = 3.0 * p.x1;
    let bx = 3.0 * (p.x2 - p.x1) - cx;
    let ax = 1.0 - cx - bx;
    let cy = 3.0 * p.y1;
    let by = 3.0 * (p.y2 - p.y1) - cy;
    let ay = 1.0 - cy - by;
    let mut curve = t;
    for _ in 0..8 {
        let x = ((ax * curve + bx) * curve + cx) * curve;
        let dx = x - t;
        if dx.abs() < 1e-6 {
            break;
        }
        let slope = (3.0 * ax * curve + 2.0 * bx) * curve + cx;
        if slope.abs() < 1e-6 {
            break;
        }
        curve -= dx / slope;
        curve = curve.clamp(0.0, 1.0);
    }
    ((ay * curve + by) * curve + cy) * curve
}

/// `springEasing`: a damped spring settled in four time constants, limited to 0..1.2.
pub fn spring(t: f64, s: Spring) -> f64 {
    if t == 0.0 {
        return 0.0;
    }
    if t == 1.0 {
        return 1.0;
    }
    let omega0 = (s.tension / s.mass).sqrt();
    let zeta = s.friction / (2.0 * (s.tension * s.mass).sqrt());
    let settle = 4.0 / (zeta * omega0);
    let st = t * settle;
    let value = if zeta < 1.0 {
        let omega_d = omega0 * (1.0 - zeta * zeta).sqrt();
        1.0 - (-zeta * omega0 * st).exp()
            * ((omega_d * st).cos() + ((zeta * omega0) / omega_d) * (omega_d * st).sin())
    } else if zeta == 1.0 {
        1.0 - (-omega0 * st).exp() * (1.0 + omega0 * st)
    } else {
        let s1 = -omega0 * (zeta - (zeta * zeta - 1.0).sqrt());
        let s2 = -omega0 * (zeta + (zeta * zeta - 1.0).sqrt());
        1.0 - (s2 * (s1 * st).exp() - s1 * (s2 * st).exp()) / (s2 - s1)
    };
    // `Math.max(0, Math.min(1.2, value))`
    value.clamp(0.0, 1.2)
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

/// `Math.max(0, Math.min(1, t))`.
fn clamp_unit(t: f64) -> f64 {
    t.clamp(0.0, 1.0)
}

/// `applyEasing`.
pub fn apply_easing(t: f64, easing: Easing) -> f64 {
    eased(clamp_unit(t), easing)
}

/// `applyEasingConfig`.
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

// ---- scalar lanes (`interpolation.ts`)

/// `interpolatePropertyValue`: the lane's value at `frame` (relative to the item's start), `base` when it is empty.
/// Keyframes are taken in the order stored, as 0.1.11 takes them.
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

// ---- coupled lanes (`vector-interpolation.ts`)

const DEFAULT_INFLUENCE: f64 = 100.0 / 3.0;

/// The timing of a coupled segment: the fallback easing, or, when either side carries a temporal ease, a cubic Bézier
/// built from its speeds and influences against the segment's average speed.
fn temporal_timing(prev: &VectorKeyframe, next: &VectorKeyframe, progress: f64, fps: f64) -> f64 {
    let fallback = || timing(progress, prev.easing, prev.config.as_ref());
    if prev.ease_out.is_none() && next.ease_in.is_none() {
        return fallback();
    }
    let duration = (next.frame - prev.frame) / 1f64.max(fps);
    let distance = (next.value[0] - prev.value[0]).hypot(next.value[1] - prev.value[1]);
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

/// `interpolateVectorPropertyValue`.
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
            // a coupled lane holds on its easing alone, whatever its config says
            if range <= 0.0 || prev.easing == Easing::Hold {
                return prev.value;
            }
            let progress = (frame - prev.frame) / range;
            let p = temporal_timing(prev, next, progress, fps);
            let spatial = property == VectorProperty::Position
                && (prev.spatial.is_some() || next.spatial.is_some());
            if !spatial {
                return [0, 1].map(|k| prev.value[k] + (next.value[k] - prev.value[k]) * p);
            }
            let out = prev.spatial.and_then(|s| s.out_tangent).unwrap_or([0.0; 2]);
            let inn = next.spatial.and_then(|s| s.in_tangent).unwrap_or([0.0; 2]);
            let c1 = [prev.value[0] + out[0], prev.value[1] + out[1]];
            let c2 = [next.value[0] + inn[0], next.value[1] + inn[1]];
            let inverse = 1.0 - p;
            let (w0, w1, w2, w3) = (
                inverse * inverse * inverse,
                3.0 * inverse * inverse * p,
                3.0 * inverse * p * p,
                p * p * p,
            );
            return [0, 1]
                .map(|k| w0 * prev.value[k] + w1 * c1[k] + w2 * c2[k] + w3 * next.value[k]);
        }
    }
    base
}

// ---- an item's transform and crop (`animated-transform-resolver.ts`, `animated-crop-resolver.ts`)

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
    /// `getPropertyKeyframes`: the first lane of `property`.
    pub fn lane(&self, property: Property) -> &[Keyframe] {
        self.properties
            .iter()
            .find(|(p, _)| *p == property)
            .map_or(&[], |(_, k)| k.as_slice())
    }

    /// `getVectorPropertyKeyframes`.
    pub fn vector_lane(&self, property: VectorProperty) -> &[VectorKeyframe] {
        self.vectors
            .iter()
            .find(|(p, _)| *p == property)
            .map_or(&[], |(_, k)| k.as_slice())
    }

    /// The first lane animating component `component` of vertex `index` (`pathVertex:<index>:<component>`).
    pub fn path_vertex_lane(&self, index: usize, component: PathVertexComponent) -> &[Keyframe] {
        self.path_vertices
            .iter()
            .find(|(i, c, _)| *i == index && *c == component)
            .map_or(&[], |(_, _, k)| k.as_slice())
    }

    /// The first lane animating an effect parameter (`effect:<gpuEffectType>:<effectId>:<paramKey>`).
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

    /// Whether any transform lane, coupled vector lane, link or expression animates this item's transform.
    pub fn animates_transform(&self) -> bool {
        self.properties.iter().any(|(_, k)| !k.is_empty())
            || self.vectors.iter().any(|(_, k)| !k.is_empty())
            || self.links.iter().any(|l| l.enabled)
            || self.expressions.iter().any(|e| e.enabled)
    }

    /// Any lane with a keyframe (`hasKeyframeAnimation` counts enabled links and expressions too: `crate::graph::animates`).
    pub fn animates(&self) -> bool {
        self.properties.iter().any(|(_, k)| !k.is_empty())
            || self.vectors.iter().any(|(_, k)| !k.is_empty())
            || self.path_vertices.iter().any(|(_, _, k)| !k.is_empty())
            || self.effect_params.iter().any(|(_, k)| !k.is_empty())
    }

    /// `resolveAnimatedTransform` at `frame` (relative to the item's start) in a project of `fps` frames a second: the
    /// coupled lanes first (position sets x and y, scale the base size times its percentages, anchor the anchor), then
    /// each scalar lane of a property no coupled lane sets. Nothing is limited (an opacity above 1 stays so).
    pub fn transform(&self, base: &ResolvedTransform, frame: f64, fps: f64) -> ResolvedTransform {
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
}

/// `cropRatioToPixels` / `cropSignedRatioToPixels`.
fn ratio_to_pixels(ratio: Option<f64>, dimension: f64, signed: bool) -> f64 {
    if !dimension.is_finite() || dimension <= 0.0 {
        return 0.0;
    }
    let r = ratio.unwrap_or(0.0);
    let r = if signed { signed_unit(r) } else { unit(r) };
    r * dimension
}

/// `cropPixelsToRatio` / `cropSignedPixelsToRatio`.
fn pixels_to_ratio(pixels: f64, dimension: f64, signed: bool) -> f64 {
    if !dimension.is_finite() || dimension <= 0.0 {
        return 0.0;
    }
    let r = pixels / dimension;
    if signed { signed_unit(r) } else { unit(r) }
}

/// `clamp01`.
fn unit(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else if v >= 1.0 {
        1.0
    } else {
        v
    }
}

/// `clampSigned01`.
fn signed_unit(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        v.clamp(-1.0, 1.0)
    }
}

/// `resolveAnimatedCrop` at `frame` for a source of `dims` (width, height): the crop normalized (`normalize_crop`), then
/// each crop lane with a keyframe, in order, its value in source pixels from the crop so far, set back as a ratio and
/// normalized again (so edges driven past each other are scaled back, and all four reaching zero drop the crop and its
/// softness). Without keyframes, the normalized crop.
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
        // `getCropPropertyValue` on the crop so far (none: every edge 0)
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

// ---- reading 0.1.11's JSON (`types/keyframe.ts`)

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
            Some(Spring {
                tension: required(s, "tension", &what)?,
                friction: required(s, "friction", &what)?,
                mass: required(s, "mass", &what)?,
            })
        }
        None => None,
    };
    Ok(Some(EasingConfig {
        kind: easing(map.get("type"), &what)?,
        bezier,
        spring,
    }))
}

/// A link or an expression's `enabled`.
fn enabled(map: &Map<String, Value>, what: &str) -> Result<bool, String> {
    map.get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{what}: a link or an expression has no `enabled`"))
}

/// A property a link or an expression names: a transform's or a vector (`Some`), another animatable property, which
/// 0.1.11's drawing never resolves a link or an expression for (`None`), or a shape's, refused while enabled.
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

/// A direct link (`DirectPropertyLink`), kept when it drives a transform's property (0.1.11 resolves no other); its
/// source may be any property, one a link cannot read making it fall back to the target's own value.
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

/// An expression (`PropertyExpression`), kept when it drives a transform's property; one whose `prop` reads a shape's
/// property is refused while enabled.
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

/// Parses a single scalar keyframe object (`Keyframe` or `MotionLayerKeyframe`).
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

/// One entry of `timeline.keyframes`: its item's id, lanes, links and expressions, refusing by name what v2 does not
/// evaluate (another property's lane, a link or an expression reading a shape's property).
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
