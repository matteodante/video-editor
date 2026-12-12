use std::f64::consts::{FRAC_PI_2, PI};

use crate::keyframes::{UnifiedKeyframe, interpolate};
use crate::transforms::ResolvedTransform;
use editor_types::property::PropertyId;

const TWO_PI: f64 = PI * 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionLayerBlendMode {
    Add,
    Multiply,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MotionLayerTrack {
    pub property: PropertyId,
    pub blend: MotionLayerBlendMode,
    pub keyframes: Vec<UnifiedKeyframe>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MotionAnimationLayer {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub source: Option<String>,
    pub source_preset_id: Option<String>,
    pub tracks: Vec<MotionLayerTrack>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionModifierKind {
    FloatDrift,
    BreathPulse,
    MicroShake,
    Sway,
    Spin,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotionModifierChannelGains {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub rotation: Option<f64>,
    pub opacity: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MotionModifier {
    pub version: Option<u32>,
    pub id: String,
    pub kind: MotionModifierKind,
    pub enabled: bool,
    pub amplitude: f64,
    pub frequency: f64,
    pub phase_frames: f64,
    pub seed: f64,
    pub channel_gains: MotionModifierChannelGains,
}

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
            match &track.property {
                PropertyId::X => out.dx += value,
                PropertyId::Y => out.dy += value,
                PropertyId::Rotation => out.d_rotation += value,
                PropertyId::Opacity => out.d_opacity += value,
                PropertyId::Width => out.scale_width *= value,
                PropertyId::Height => out.scale_height *= value,
                PropertyId::AnchorX | PropertyId::AnchorY | PropertyId::CornerRadius => {}
                _ => {}
            }
        }
    }
    out
}

pub fn apply_motion_layers(
    resolved: ResolvedTransform,
    layers: &[MotionAnimationLayer],
    frame: f64,
) -> ResolvedTransform {
    if layers.is_empty() {
        return resolved;
    }
    let c = evaluate_motion_layers(layers, frame);
    let mut out = ResolvedTransform {
        x: resolved.x + c.dx,
        y: resolved.y + c.dy,
        rotation: resolved.rotation + c.d_rotation,
        width: (resolved.width * c.scale_width).max(1.0),
        height: (resolved.height * c.scale_height).max(1.0),
        opacity: (resolved.opacity + c.d_opacity).clamp(0.0, 1.0),
        ..resolved
    };
    out.rescale_anchor(&resolved, false, false, true, true);
    out
}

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
    let mut out = ResolvedTransform {
        x: resolved.x + c.dx,
        y: resolved.y + c.dy,
        rotation: resolved.rotation + c.d_rotation,
        width: (resolved.width * c.scale_width).max(1.0),
        height: (resolved.height * c.scale_height).max(1.0),
        opacity: (resolved.opacity + c.d_opacity).clamp(0.0, 1.0),
        ..resolved
    };
    out.rescale_anchor(&resolved, false, false, true, true);
    out
}
