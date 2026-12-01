//! Motion Library live behaviors, as 0.1.11 evaluates them per frame (`types/motion.ts`,
//! `features/keyframes/utils/motion-layer-eval.ts`, `features/keyframes/utils/motion-modifier-eval.ts`):
//!
//! - [`MotionAnimationLayer`]: named additive/multiplicative keyframe tracks applied after base keyframes/links/
//!   expressions and before procedural modifiers.
//! - [`MotionModifier`]: continuous analytic modifiers (`float-drift`, `breath-pulse`, `micro-shake`, `sway`, `spin`)
//!   evaluated from frame, fps and logical canvas dimensions, applied after motion layers and before live preview
//!   overrides and transform parenting.
//!
//! Held to 0.1.11's answers by `tests/motion_oracle.rs`.

use std::f64::consts::{FRAC_PI_2, PI};

use serde_json::{Map, Value};

use crate::keyframes::{Keyframe, Property, interpolate, parse_scalar_keyframe_with_warnings};
use crate::transforms::ResolvedTransform;

const TWO_PI: f64 = PI * 2.0;

/// How a motion-layer track combines with the resolved transform (`MotionLayerBlendMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionLayerBlendMode {
    Add,
    Multiply,
}

/// One animated track inside a [`MotionAnimationLayer`] (`MotionLayerTrack`).
#[derive(Clone, Debug, PartialEq)]
pub struct MotionLayerTrack {
    pub property: Property,
    pub blend: MotionLayerBlendMode,
    pub keyframes: Vec<Keyframe>,
}

/// A non-destructive named motion layer (`MotionAnimationLayer`).
#[derive(Clone, Debug, PartialEq)]
pub struct MotionAnimationLayer {
    pub enabled: bool,
    pub tracks: Vec<MotionLayerTrack>,
}

/// Procedural modifier kind (`MotionModifierType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionModifierKind {
    FloatDrift,
    BreathPulse,
    MicroShake,
    Sway,
    Spin,
}

/// Per-channel gain map (`MotionModifierChannelGains`). `None` means omitted (defaults to 1.0 on supported channels).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotionModifierChannelGains {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub rotation: Option<f64>,
    pub opacity: Option<f64>,
}

/// A live procedural motion modifier (`MotionModifier`).
#[derive(Clone, Debug, PartialEq)]
pub struct MotionModifier {
    pub kind: MotionModifierKind,
    pub enabled: bool,
    pub amplitude: f64,
    pub frequency: f64,
    pub phase_frames: f64,
    pub seed: f64,
    pub channel_gains: MotionModifierChannelGains,
}

/// Combined additive/multiplicative contribution (`MotionContribution`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionContribution {
    pub dx: f64,
    pub dy: f64,
    pub d_rotation: f64,
    pub d_opacity: f64,
    pub scale_width: f64,
    pub scale_height: f64,
}

impl Default for MotionContribution {
    fn default() -> Self {
        Self {
            dx: 0.0,
            dy: 0.0,
            d_rotation: 0.0,
            d_opacity: 0.0,
            scale_width: 1.0,
            scale_height: 1.0,
        }
    }
}

#[derive(Clone, Copy)]
enum Channel {
    X,
    Y,
    Width,
    Height,
    Rotation,
    Opacity,
}

fn supported(kind: MotionModifierKind, ch: Channel) -> bool {
    match kind {
        MotionModifierKind::FloatDrift | MotionModifierKind::MicroShake => {
            matches!(ch, Channel::X | Channel::Y | Channel::Rotation)
        }
        MotionModifierKind::BreathPulse => {
            matches!(ch, Channel::Width | Channel::Height | Channel::Opacity)
        }
        MotionModifierKind::Sway | MotionModifierKind::Spin => matches!(ch, Channel::Rotation),
    }
}

fn channel_gain(m: &MotionModifier, ch: Channel) -> f64 {
    if !supported(m.kind, ch) {
        return 0.0;
    }
    let raw = match ch {
        Channel::X => m.channel_gains.x,
        Channel::Y => m.channel_gains.y,
        Channel::Width => m.channel_gains.width,
        Channel::Height => m.channel_gains.height,
        Channel::Rotation => m.channel_gains.rotation,
        Channel::Opacity => m.channel_gains.opacity,
    };
    match raw {
        Some(v) if v.is_finite() => v.clamp(0.0, 2.0),
        _ => 1.0,
    }
}

fn hash_noise(seed: f64) -> f64 {
    let x = (seed * 12.9898).sin() * 43758.5453;
    (x - x.floor()) * 2.0 - 1.0
}

fn smoothstep(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

fn value_noise(seed: f64, s: f64) -> f64 {
    let i = s.floor();
    let frac = s - i;
    let a = hash_noise(seed + i);
    let b = hash_noise(seed + i + 1.0);
    a + (b - a) * smoothstep(frac)
}

fn timing(m: &MotionModifier, frame: f64, fps: f64) -> (f64, f64) {
    let safe_fps = fps.max(1.0);
    let t = frame / safe_fps;
    let phase = (m.phase_frames / safe_fps) * m.frequency * TWO_PI;
    (t, phase)
}

/// `evaluateMotionAnimationLayers` (`motion-layer-eval.ts`).
pub fn evaluate_motion_layers(layers: &[MotionAnimationLayer], frame: f64) -> MotionContribution {
    let mut out = MotionContribution::default();
    for layer in layers {
        if !layer.enabled {
            continue;
        }
        for track in &layer.tracks {
            if track.keyframes.is_empty() {
                continue;
            }
            let identity = match track.blend {
                MotionLayerBlendMode::Multiply => 1.0,
                MotionLayerBlendMode::Add => 0.0,
            };
            let value = interpolate(&track.keyframes, frame, identity);
            match track.property {
                Property::X => out.dx += value,
                Property::Y => out.dy += value,
                Property::Rotation => out.d_rotation += value,
                Property::Opacity => out.d_opacity += value,
                Property::Width => out.scale_width *= value,
                Property::Height => out.scale_height *= value,
                Property::AnchorX | Property::AnchorY | Property::CornerRadius => {}
                _ => {}
            }
        }
    }
    out
}

/// `applyMotionAnimationLayers` (`motion-layer-eval.ts`).
pub fn apply_motion_layers(
    resolved: ResolvedTransform,
    layers: &[MotionAnimationLayer],
    frame: f64,
) -> ResolvedTransform {
    if layers.is_empty() {
        return resolved;
    }
    let c = evaluate_motion_layers(layers, frame);
    ResolvedTransform {
        x: resolved.x + c.dx,
        y: resolved.y + c.dy,
        rotation: resolved.rotation + c.d_rotation,
        width: (resolved.width * c.scale_width).max(1.0),
        height: (resolved.height * c.scale_height).max(1.0),
        opacity: (resolved.opacity + c.d_opacity).clamp(0.0, 1.0),
        ..resolved
    }
}

/// `evaluateMotionModifiers` (`motion-modifier-eval.ts`).
pub fn evaluate_motion_modifiers(
    modifiers: &[MotionModifier],
    frame: f64,
    fps: f64,
    frame_width: f64,
    frame_height: f64,
) -> MotionContribution {
    let mut out = MotionContribution::default();
    for m in modifiers {
        if !m.enabled || m.amplitude <= 0.0 {
            continue;
        }
        match m.kind {
            MotionModifierKind::FloatDrift => {
                let (t, phase) = timing(m, frame, fps);
                let x_amp = (frame_width * 0.008).clamp(4.0, 18.0) * m.amplitude;
                let y_amp = (frame_height * 0.014).clamp(6.0, 28.0) * m.amplitude;
                let rot_amp = 1.2 * m.amplitude;
                out.dx += channel_gain(m, Channel::X)
                    * x_amp
                    * (TWO_PI * m.frequency * t + phase + FRAC_PI_2).sin();
                out.dy +=
                    channel_gain(m, Channel::Y) * y_amp * (TWO_PI * m.frequency * t + phase).sin();
                out.d_rotation += channel_gain(m, Channel::Rotation)
                    * rot_amp
                    * (PI * m.frequency * t + phase + PI).sin();
            }
            MotionModifierKind::BreathPulse => {
                let (t, phase) = timing(m, frame, fps);
                let scale_amount = 0.035 * m.amplitude;
                let opacity_amount = (0.04 * m.amplitude).min(0.08);
                let wave = (TWO_PI * m.frequency * t + phase).sin();
                out.scale_width *= 1.0 + channel_gain(m, Channel::Width) * scale_amount * wave;
                out.scale_height *= 1.0 + channel_gain(m, Channel::Height) * scale_amount * wave;
                out.d_opacity += channel_gain(m, Channel::Opacity) * opacity_amount * wave;
            }
            MotionModifierKind::MicroShake => {
                let t = frame / fps.max(1.0);
                let s = t * m.frequency;
                let x_amp = (frame_width * 0.004).clamp(2.0, 10.0) * m.amplitude;
                let y_amp = (frame_height * 0.004).clamp(2.0, 10.0) * m.amplitude;
                let rot_amp = 0.55 * m.amplitude;
                let seed = m.seed * 97.0;
                out.dx += channel_gain(m, Channel::X) * value_noise(seed + 11.0, s) * x_amp;
                out.dy += channel_gain(m, Channel::Y) * value_noise(seed + 23.0, s) * y_amp;
                out.d_rotation +=
                    channel_gain(m, Channel::Rotation) * value_noise(seed + 37.0, s) * rot_amp;
            }
            MotionModifierKind::Sway => {
                let (t, phase) = timing(m, frame, fps);
                out.d_rotation += channel_gain(m, Channel::Rotation)
                    * 4.0
                    * m.amplitude
                    * (TWO_PI * m.frequency * t + phase).sin();
            }
            MotionModifierKind::Spin => {
                let t = frame / fps.max(1.0);
                out.d_rotation +=
                    channel_gain(m, Channel::Rotation) * 360.0 * m.frequency * m.amplitude * t;
            }
        }
    }
    out
}

/// `applyMotionModifiers` (`motion-modifier-eval.ts`).
pub fn apply_motion_modifiers(
    resolved: ResolvedTransform,
    modifiers: &[MotionModifier],
    frame: f64,
    fps: f64,
    frame_width: f64,
    frame_height: f64,
) -> ResolvedTransform {
    if modifiers.is_empty() {
        return resolved;
    }
    let c = evaluate_motion_modifiers(modifiers, frame, fps, frame_width, frame_height);
    if c.dx == 0.0
        && c.dy == 0.0
        && c.d_rotation == 0.0
        && c.d_opacity == 0.0
        && c.scale_width == 1.0
        && c.scale_height == 1.0
    {
        return resolved;
    }
    ResolvedTransform {
        x: resolved.x + c.dx,
        y: resolved.y + c.dy,
        rotation: resolved.rotation + c.d_rotation,
        width: (resolved.width * c.scale_width).max(1.0),
        height: (resolved.height * c.scale_height).max(1.0),
        opacity: (resolved.opacity + c.d_opacity).clamp(0.0, 1.0),
        ..resolved
    }
}

// ---- JSON parsing (`types/motion.ts`)

fn object<'a>(v: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| format!("{what} is not an object"))
}

fn warn_unknown(map: &Map<String, Value>, keys: &[&str], what: &str, warnings: &mut Vec<String>) {
    for k in map.keys() {
        if !keys.contains(&k.as_str()) {
            warnings.push(format!("{what} has unknown field `{k}` (ignored)"));
        }
    }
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

fn required_number(map: &Map<String, Value>, key: &str, what: &str) -> Result<f64, String> {
    number(map, key, what)?.ok_or_else(|| format!("{what} has no `{key}`"))
}

fn required_bool(map: &Map<String, Value>, key: &str, what: &str) -> Result<bool, String> {
    map.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("{what} has no `{key}` boolean"))
}

fn transform_property(name: &str) -> Option<Property> {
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
        _ => return None,
    })
}

/// Parses an item's `motionLayers` list (absent or null -> empty).
pub fn parse_motion_layers(
    map: &Map<String, Value>,
    what: &str,
) -> Result<Vec<MotionAnimationLayer>, String> {
    parse_motion_layers_with_warnings(map, what, &mut Vec::new())
}

pub fn parse_motion_layers_with_warnings(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<MotionAnimationLayer>, String> {
    let Some(v) = map.get("motionLayers").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let list = v
        .as_array()
        .ok_or_else(|| format!("{what}'s `motionLayers` is not a list"))?;
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let lw = format!("{what}'s motion layer");
        let layer = object(entry, &lw)?;
        warn_unknown(
            layer,
            &[
                "id",
                "name",
                "enabled",
                "source",
                "sourcePresetId",
                "tracks",
            ],
            &lw,
            warnings,
        );
        let enabled = required_bool(layer, "enabled", &lw)?;
        let tracks_val = layer
            .get("tracks")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{lw} has no `tracks` list"))?;
        let mut tracks = Vec::with_capacity(tracks_val.len());
        for tv in tracks_val {
            let tw = format!("{lw}'s track");
            let t = object(tv, &tw)?;
            warn_unknown(t, &["property", "blend", "keyframes"], &tw, warnings);
            let prop_name = t
                .get("property")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let property = transform_property(prop_name).ok_or_else(|| {
                format!("{tw} animates `{prop_name}`, which v2 does not draw yet")
            })?;
            let blend = match t.get("blend").and_then(Value::as_str) {
                Some("add") => MotionLayerBlendMode::Add,
                Some("multiply") => MotionLayerBlendMode::Multiply,
                other => {
                    return Err(format!("{tw} has unknown blend mode {other:?}"));
                }
            };
            let kfs_val = t
                .get("keyframes")
                .and_then(Value::as_array)
                .ok_or_else(|| format!("{tw} has no `keyframes` list"))?;
            let mut keyframes = Vec::with_capacity(kfs_val.len());
            for kv in kfs_val {
                keyframes.push(parse_scalar_keyframe_with_warnings(kv, &tw, warnings)?);
            }
            tracks.push(MotionLayerTrack {
                property,
                blend,
                keyframes,
            });
        }
        out.push(MotionAnimationLayer { enabled, tracks });
    }
    Ok(out)
}

/// Parses an item's `motionModifiers` list (absent or null -> empty).
pub fn parse_motion_modifiers(
    map: &Map<String, Value>,
    what: &str,
) -> Result<Vec<MotionModifier>, String> {
    parse_motion_modifiers_with_warnings(map, what, &mut Vec::new())
}

pub fn parse_motion_modifiers_with_warnings(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<MotionModifier>, String> {
    let Some(v) = map.get("motionModifiers").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let list = v
        .as_array()
        .ok_or_else(|| format!("{what}'s `motionModifiers` is not a list"))?;
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let mw = format!("{what}'s motion modifier");
        let m = object(entry, &mw)?;
        warn_unknown(
            m,
            &[
                "version",
                "id",
                "type",
                "enabled",
                "amplitude",
                "frequency",
                "phaseFrames",
                "seed",
                "channelGains",
            ],
            &mw,
            warnings,
        );
        let kind = match m.get("type").and_then(Value::as_str) {
            Some("float-drift") => MotionModifierKind::FloatDrift,
            Some("breath-pulse") => MotionModifierKind::BreathPulse,
            Some("micro-shake") => MotionModifierKind::MicroShake,
            Some("sway") => MotionModifierKind::Sway,
            Some("spin") => MotionModifierKind::Spin,
            other => {
                return Err(format!(
                    "{mw} has type {other:?}, which v2 does not draw yet"
                ));
            }
        };
        let channel_gains = match m.get("channelGains").filter(|v| !v.is_null()) {
            None => MotionModifierChannelGains::default(),
            Some(cg) => {
                let cgw = format!("{mw}'s channelGains");
                let cgm = object(cg, &cgw)?;
                warn_unknown(
                    cgm,
                    &["x", "y", "width", "height", "rotation", "opacity"],
                    &cgw,
                    warnings,
                );
                MotionModifierChannelGains {
                    x: number(cgm, "x", &cgw)?,
                    y: number(cgm, "y", &cgw)?,
                    width: number(cgm, "width", &cgw)?,
                    height: number(cgm, "height", &cgw)?,
                    rotation: number(cgm, "rotation", &cgw)?,
                    opacity: number(cgm, "opacity", &cgw)?,
                }
            }
        };
        out.push(MotionModifier {
            kind,
            enabled: required_bool(m, "enabled", &mw)?,
            amplitude: required_number(m, "amplitude", &mw)?,
            frequency: required_number(m, "frequency", &mw)?,
            phase_frames: required_number(m, "phaseFrames", &mw)?,
            seed: required_number(m, "seed", &mw)?,
            channel_gains,
        });
    }
    Ok(out)
}
