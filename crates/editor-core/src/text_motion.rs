use serde_json::{Map, Value};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMotionUnit {
    Character,
    Word,
    Line,
    WholeClip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMotionOrder {
    Forward,
    Backward,
    Center,
    Random,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMotionEasing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Overshoot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMotionSlot {
    In,
    Out,
    Loop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMotionPresetId {
    Typewriter,
    FadeUp,
    Rise,
    Cascade,
    Pop,
    BlurIn,
    SlideMask,
    WaveIn,
    FadeDown,
    Sink,
    PopOut,
    BlurOut,
    TypewriterErase,
    Pulse,
    Wave,
    Shimmer,
    Swing,
}

impl TextMotionPresetId {
    pub fn parse(id: &str) -> Option<Self> {
        Some(match id {
            "typewriter" => Self::Typewriter,
            "fade-up" => Self::FadeUp,
            "rise" => Self::Rise,
            "cascade" => Self::Cascade,
            "pop" => Self::Pop,
            "blur-in" => Self::BlurIn,
            "slide-mask" => Self::SlideMask,
            "wave-in" => Self::WaveIn,
            "fade-down" => Self::FadeDown,
            "sink" => Self::Sink,
            "pop-out" => Self::PopOut,
            "blur-out" => Self::BlurOut,
            "typewriter-erase" => Self::TypewriterErase,
            "pulse" => Self::Pulse,
            "wave" => Self::Wave,
            "shimmer" => Self::Shimmer,
            "swing" => Self::Swing,
            _ => return None,
        })
    }

    pub fn default_unit(self) -> TextMotionUnit {
        match self {
            Self::Typewriter
            | Self::Cascade
            | Self::WaveIn
            | Self::TypewriterErase
            | Self::Wave
            | Self::Swing => TextMotionUnit::Character,
            Self::FadeUp
            | Self::Rise
            | Self::Pop
            | Self::BlurIn
            | Self::FadeDown
            | Self::Sink
            | Self::PopOut
            | Self::BlurOut
            | Self::Pulse
            | Self::Shimmer => TextMotionUnit::Word,
            Self::SlideMask => TextMotionUnit::Line,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextMotionEffect {
    pub preset_id: TextMotionPresetId,
    pub duration_frames: f64,
    pub stagger_frames: f64,
    pub intensity: f64,
    pub order: TextMotionOrder,
    pub easing: TextMotionEasing,
    pub seed: f64,
    pub unit: Option<TextMotionUnit>,
    pub offset_frames: f64,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TextMotionSpec {
    pub r#in: Option<TextMotionEffect>,
    pub out: Option<TextMotionEffect>,
    pub r#loop: Option<TextMotionEffect>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphMotionState {
    pub dx: f64,
    pub dy: f64,
    pub scale: f64,
    pub rotation: f64,
    pub alpha: f64,
    pub soften: f64,
}

impl GlyphMotionState {
    pub const IDENTITY: Self = Self {
        dx: 0.0,
        dy: 0.0,
        scale: 1.0,
        rotation: 0.0,
        alpha: 1.0,
        soften: 0.0,
    };

    pub fn is_identity(&self) -> bool {
        self.dx == 0.0
            && self.dy == 0.0
            && self.scale == 1.0
            && self.rotation == 0.0
            && self.alpha == 1.0
            && self.soften == 0.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GlyphMotionContext {
    pub relative_frame: f64,
    pub fps: f64,
    pub duration_in_frames: f64,
    pub unit_index: usize,
    pub unit_count: usize,
    pub font_size: f64,
    pub box_width: f64,
    pub box_height: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextUnitSegmentation {
    pub line_unit_indices: Vec<Vec<Option<usize>>>,
    pub unit_count: usize,
}

fn clamp01(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

fn overshoot(t: f64) -> f64 {
    let s = 1.70158_f64;
    let u = t - 1.0;
    1.0 + (s + 1.0) * u * u * u + s * u * u
}

fn apply_easing(t: f64, easing: TextMotionEasing) -> f64 {
    match easing {
        TextMotionEasing::Linear => t,
        TextMotionEasing::EaseIn => t * t,
        TextMotionEasing::EaseOut => t * (2.0 - t),
        TextMotionEasing::EaseInOut => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                -1.0 + (4.0 - 2.0 * t) * t
            }
        }
        TextMotionEasing::Overshoot => overshoot(t),
    }
}

fn hash01(seed: f64) -> f64 {
    let wrapped = ((seed % 4096.0) + 4096.0) % 4096.0;
    let x = (wrapped * 12.9898 + 78.233).sin() * 43758.5453;
    x - x.floor()
}

fn random_ranks(unit_count: usize, seed: f64) -> Vec<usize> {
    let mut a = ((seed as i64 as i32) as u32).wrapping_add(0x9e37_79b9);
    let mut next_random = || -> f64 {
        a = a.wrapping_add(0x6d2b_79f5);
        let mut t = (a ^ (a >> 15)).wrapping_mul(1 | a);
        t = (t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t))) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    };
    let mut firing_order: Vec<usize> = (0..unit_count).collect();
    for i in (1..unit_count).rev() {
        let j = (next_random() * (i + 1) as f64).floor() as usize;
        firing_order.swap(i, j.min(i));
    }
    let mut ranks = vec![0usize; unit_count];
    for (rank, &unit) in firing_order.iter().enumerate() {
        ranks[unit] = rank;
    }
    ranks
}

fn order_rank(order: TextMotionOrder, unit_index: usize, unit_count: usize, seed: f64) -> f64 {
    match order {
        TextMotionOrder::Forward => unit_index as f64,
        TextMotionOrder::Backward => (unit_count.saturating_sub(1 + unit_index)) as f64,
        TextMotionOrder::Center => {
            let mid = (unit_count.saturating_sub(1)) as f64 / 2.0;
            (unit_index as f64 - mid).abs().floor()
        }
        TextMotionOrder::Random => {
            let ranks = random_ranks(unit_count, seed);
            ranks.get(unit_index).copied().unwrap_or(unit_index) as f64
        }
    }
}

fn max_order_rank(order: TextMotionOrder, unit_count: f64) -> f64 {
    if order == TextMotionOrder::Center {
        ((unit_count - 1.0) / 2.0).floor().max(0.0)
    } else {
        (unit_count - 1.0).max(0.0)
    }
}

struct ResolvedSlotWindow {
    duration: f64,
    stagger: f64,
    total_window: f64,
}

fn resolve_slot_window(
    effect: &TextMotionEffect,
    unit_count: f64,
    duration_in_frames: f64,
) -> ResolvedSlotWindow {
    let duration = effect.duration_frames.max(0.0);
    let stagger = effect.stagger_frames.max(0.0);
    let total_window = duration + stagger * max_order_rank(effect.order, unit_count);
    let max_window = duration_in_frames / 2.0;
    if total_window > max_window && total_window > 0.0 {
        let k = max_window / total_window;
        ResolvedSlotWindow {
            duration: duration * k,
            stagger: stagger * k,
            total_window: max_window,
        }
    } else {
        ResolvedSlotWindow {
            duration,
            stagger,
            total_window,
        }
    }
}

struct ActiveSlot<'a> {
    slot: TextMotionSlot,
    effect: &'a TextMotionEffect,
    window: Option<ResolvedSlotWindow>,
    start_frame: f64,
}

fn resolve_active_slot<'a>(
    spec: &'a TextMotionSpec,
    relative_frame: f64,
    duration_in_frames: f64,
    unit_count_for: impl Fn(&TextMotionEffect) -> f64,
) -> Option<ActiveSlot<'a>> {
    if duration_in_frames <= 0.0 {
        return None;
    }
    if let Some(out) = &spec.out {
        let out_window = resolve_slot_window(out, unit_count_for(out), duration_in_frames);
        let out_offset = out
            .offset_frames
            .max(0.0)
            .min((duration_in_frames - out_window.total_window).max(0.0));
        let out_start = duration_in_frames - out_offset - out_window.total_window;
        if relative_frame >= out_start {
            return Some(ActiveSlot {
                slot: TextMotionSlot::Out,
                effect: out,
                window: Some(out_window),
                start_frame: out_start,
            });
        }
    }
    let in_window = spec
        .r#in
        .as_ref()
        .map(|eff| resolve_slot_window(eff, unit_count_for(eff), duration_in_frames));
    let in_offset = match (&spec.r#in, &in_window) {
        (Some(eff), Some(win)) => eff
            .offset_frames
            .max(0.0)
            .min((duration_in_frames - win.total_window).max(0.0)),
        _ => 0.0,
    };
    if let (Some(eff), Some(win)) = (&spec.r#in, in_window) {
        if relative_frame < in_offset + win.total_window {
            return Some(ActiveSlot {
                slot: TextMotionSlot::In,
                effect: eff,
                window: Some(win),
                start_frame: in_offset,
            });
        }
        if let Some(loop_eff) = &spec.r#loop {
            return Some(ActiveSlot {
                slot: TextMotionSlot::Loop,
                effect: loop_eff,
                window: None,
                start_frame: in_offset + win.total_window,
            });
        }
        return None;
    }
    if let Some(loop_eff) = &spec.r#loop {
        return Some(ActiveSlot {
            slot: TextMotionSlot::Loop,
            effect: loop_eff,
            window: None,
            start_frame: in_offset,
        });
    }
    None
}

pub fn get_active_slot<'a, S: AsRef<str>>(
    spec: &'a TextMotionSpec,
    relative_frame: f64,
    duration_in_frames: f64,
    line_texts: &[S],
) -> Option<(TextMotionSlot, &'a TextMotionEffect)> {
    let active = resolve_active_slot(spec, relative_frame, duration_in_frames, |eff| {
        let unit = eff.unit.unwrap_or_else(|| eff.preset_id.default_unit());
        segment_text_units(line_texts, unit).unit_count.max(1) as f64
    })?;
    Some((active.slot, active.effect))
}

pub fn get_active_slot_for_unit_count(
    spec: &TextMotionSpec,
    relative_frame: f64,
    duration_in_frames: f64,
    unit_count: usize,
) -> Option<(TextMotionSlot, &TextMotionEffect)> {
    let count = unit_count.max(1) as f64;
    let active = resolve_active_slot(spec, relative_frame, duration_in_frames, |_| count)?;
    Some((active.slot, active.effect))
}

fn eval_preset(
    preset: TextMotionPresetId,
    p: f64,
    ctx: &GlyphMotionContext,
    intensity: f64,
    seed: f64,
) -> GlyphMotionState {
    let mut s = GlyphMotionState::IDENTITY;
    match preset {
        TextMotionPresetId::Typewriter => {
            s.alpha = if p >= 1.0 { 1.0 } else { 0.0 };
        }
        TextMotionPresetId::FadeUp => {
            s.alpha = clamp01(p);
            s.dy = (1.0 - p) * 0.25 * ctx.font_size * intensity;
        }
        TextMotionPresetId::Rise => {
            s.alpha = clamp01(p * 1.5);
            s.dy = (1.0 - p) * 0.6 * ctx.font_size * intensity;
        }
        TextMotionPresetId::Cascade => {
            s.alpha = clamp01(p);
            s.dy = -(1.0 - p) * 0.8 * ctx.font_size * intensity;
        }
        TextMotionPresetId::Pop => {
            s.alpha = clamp01(p * 2.0);
            s.scale = (1.0 + (p - 1.0) * intensity).max(0.0);
        }
        TextMotionPresetId::BlurIn => {
            s.alpha = clamp01(p);
            s.soften = ((1.0 - p) * 0.4 * ctx.font_size * intensity).max(0.0);
        }
        TextMotionPresetId::SlideMask => {
            s.dx = -(1.0 - p) * ctx.box_width * intensity;
        }
        TextMotionPresetId::WaveIn => {
            s.alpha = clamp01(p);
            s.dy =
                (1.0 - p) * (ctx.unit_index as f64 * 0.9).sin() * 0.5 * ctx.font_size * intensity;
        }
        TextMotionPresetId::FadeDown => {
            s.alpha = clamp01(1.0 - p);
            s.dy = p * 0.25 * ctx.font_size * intensity;
        }
        TextMotionPresetId::Sink => {
            s.alpha = clamp01(1.0 - p);
            s.dy = p * 0.6 * ctx.font_size * intensity;
        }
        TextMotionPresetId::PopOut => {
            s.alpha = clamp01(1.0 - p);
            s.scale = (1.0 - p * intensity).max(0.0);
        }
        TextMotionPresetId::BlurOut => {
            s.alpha = clamp01(1.0 - p);
            s.soften = (p * 0.4 * ctx.font_size * intensity).max(0.0);
        }
        TextMotionPresetId::TypewriterErase => {
            s.alpha = if p >= 1.0 { 0.0 } else { 1.0 };
        }
        TextMotionPresetId::Pulse => {
            s.scale = 1.0 + 0.06 * intensity * (TAU * p).sin();
        }
        TextMotionPresetId::Wave => {
            s.dy = 0.18 * ctx.font_size * intensity * (TAU * p).sin();
        }
        TextMotionPresetId::Shimmer => {
            s.alpha = clamp01(
                1.0 - 0.35
                    * intensity
                    * (0.5 + 0.5 * (TAU * (p + hash01(seed * 31.0 + ctx.unit_index as f64))).sin()),
            );
        }
        TextMotionPresetId::Swing => {
            s.rotation = 0.09 * intensity * (TAU * p).sin();
        }
    }
    s
}

pub fn evaluate_glyph_motion(
    spec: &TextMotionSpec,
    ctx: &GlyphMotionContext,
) -> Option<GlyphMotionState> {
    let unit_count = ctx.unit_count.max(1);
    let active = resolve_active_slot(spec, ctx.relative_frame, ctx.duration_in_frames, |_| {
        unit_count as f64
    })?;
    let intensity = active.effect.intensity.clamp(0.0, 2.0);
    let state = if let Some(window) = active.window {
        let local_frame = ctx.relative_frame - active.start_frame;
        let delay = order_rank(
            active.effect.order,
            ctx.unit_index,
            unit_count,
            active.effect.seed,
        ) * window.stagger;
        let progress = if window.duration <= 0.0 {
            if local_frame >= delay { 1.0 } else { 0.0 }
        } else {
            clamp01((local_frame - delay) / window.duration)
        };
        let eased = apply_easing(progress, active.effect.easing);
        eval_preset(
            active.effect.preset_id,
            eased,
            ctx,
            intensity,
            active.effect.seed,
        )
    } else {
        let cycle = active.effect.duration_frames.max(1e-6);
        let delay = order_rank(
            active.effect.order,
            ctx.unit_index,
            unit_count,
            active.effect.seed,
        ) * active.effect.stagger_frames.max(0.0);
        let local = ctx.relative_frame - active.start_frame - delay;
        if local <= 0.0 {
            return None;
        }
        let phase = (local / cycle) % 1.0;
        eval_preset(
            active.effect.preset_id,
            phase,
            ctx,
            intensity,
            active.effect.seed,
        )
    };
    if state.is_identity() {
        None
    } else {
        Some(state)
    }
}

pub fn segment_text_units<S: AsRef<str>>(
    lines: &[S],
    unit: TextMotionUnit,
) -> TextUnitSegmentation {
    let mut line_unit_indices = Vec::with_capacity(lines.len());
    match unit {
        TextMotionUnit::WholeClip => {
            for line in lines {
                line_unit_indices.push(
                    line.as_ref()
                        .chars()
                        .map(|c| if c.is_whitespace() { None } else { Some(0) })
                        .collect(),
                );
            }
            TextUnitSegmentation {
                line_unit_indices,
                unit_count: 1,
            }
        }
        TextMotionUnit::Line => {
            for (line_idx, line) in lines.iter().enumerate() {
                line_unit_indices.push(vec![Some(line_idx); line.as_ref().chars().count()]);
            }
            TextUnitSegmentation {
                line_unit_indices,
                unit_count: lines.len(),
            }
        }
        TextMotionUnit::Character => {
            let mut next_unit = 0usize;
            for line in lines {
                let mut indices = Vec::new();
                for c in line.as_ref().chars() {
                    if c.is_whitespace() {
                        indices.push(None);
                    } else {
                        indices.push(Some(next_unit));
                        next_unit += 1;
                    }
                }
                line_unit_indices.push(indices);
            }
            TextUnitSegmentation {
                line_unit_indices,
                unit_count: next_unit,
            }
        }
        TextMotionUnit::Word => {
            let mut next_unit = 0usize;
            for line in lines {
                let chars: Vec<char> = line.as_ref().chars().collect();
                let mut indices: Vec<Option<usize>> = Vec::with_capacity(chars.len());
                let mut last_unit_on_line: Option<usize> = None;
                let mut pending: Vec<usize> = Vec::new();
                let mut i = 0usize;
                while i < chars.len() {
                    let c = chars[i];
                    if c.is_alphanumeric() {
                        let start = i;
                        i += 1;
                        while i < chars.len() {
                            let ch = chars[i];
                            let inner_apostrophe = (ch == '\'' || ch == '\u{2019}')
                                && i + 1 < chars.len()
                                && chars[i + 1].is_alphanumeric();
                            if ch.is_alphanumeric() || inner_apostrophe {
                                i += 1;
                            } else {
                                break;
                            }
                        }
                        let u = next_unit;
                        next_unit += 1;
                        for pos in pending.drain(..) {
                            indices[pos] = Some(u);
                        }
                        last_unit_on_line = Some(u);
                        for _ in start..i {
                            indices.push(Some(u));
                        }
                    } else if c.is_whitespace() {
                        indices.push(None);
                        i += 1;
                    } else {
                        if let Some(u) = last_unit_on_line {
                            indices.push(Some(u));
                        } else {
                            pending.push(indices.len());
                            indices.push(None);
                        }
                        i += 1;
                    }
                }
                if !pending.is_empty() {
                    let u = next_unit;
                    next_unit += 1;
                    for pos in pending {
                        indices[pos] = Some(u);
                    }
                }
                line_unit_indices.push(indices);
            }
            TextUnitSegmentation {
                line_unit_indices,
                unit_count: next_unit,
            }
        }
    }
}

fn parse_effect(
    value: &Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<TextMotionEffect, String> {
    let map = value
        .as_object()
        .ok_or_else(|| format!("{what}: textMotion slot is not an object"))?;
    const KEYS: &[&str] = &[
        "presetId",
        "durationFrames",
        "staggerFrames",
        "intensity",
        "order",
        "easing",
        "seed",
        "unit",
        "offsetFrames",
    ];
    for k in map.keys() {
        if !KEYS.contains(&k.as_str()) {
            warnings.push(format!(
                "{what}: textMotion slot has unknown field `{k}` (ignored)"
            ));
        }
    }
    let preset_str = map
        .get("presetId")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what}: textMotion slot missing `presetId`"))?;
    let preset_id = TextMotionPresetId::parse(preset_str)
        .ok_or_else(|| format!("{what}: unknown textMotion preset `{preset_str}`"))?;
    let num = |k: &str, default: f64| -> Result<f64, String> {
        match map.get(k) {
            None | Some(Value::Null) => Ok(default),
            Some(v) => v
                .as_f64()
                .ok_or_else(|| format!("{what}: textMotion `{k}` is not a number")),
        }
    };
    let order = match map.get("order") {
        None | Some(Value::Null) => TextMotionOrder::Forward,
        Some(v) => match v.as_str() {
            Some("forward") => TextMotionOrder::Forward,
            Some("backward") => TextMotionOrder::Backward,
            Some("center") => TextMotionOrder::Center,
            Some("random") => TextMotionOrder::Random,
            _ => return Err(format!("{what}: textMotion has unknown `order: {v}`")),
        },
    };
    let easing = match map.get("easing") {
        None | Some(Value::Null) => TextMotionEasing::EaseOut,
        Some(v) => match v.as_str() {
            Some("linear") => TextMotionEasing::Linear,
            Some("ease-in") => TextMotionEasing::EaseIn,
            Some("ease-out") => TextMotionEasing::EaseOut,
            Some("ease-in-out") => TextMotionEasing::EaseInOut,
            Some("overshoot") => TextMotionEasing::Overshoot,
            _ => return Err(format!("{what}: textMotion has unknown `easing: {v}`")),
        },
    };
    let unit = match map.get("unit") {
        None | Some(Value::Null) => None,
        Some(v) => Some(match v.as_str() {
            Some("character") => TextMotionUnit::Character,
            Some("word") => TextMotionUnit::Word,
            Some("line") => TextMotionUnit::Line,
            Some("whole-clip") => TextMotionUnit::WholeClip,
            _ => return Err(format!("{what}: textMotion has unknown `unit: {v}`")),
        }),
    };
    Ok(TextMotionEffect {
        preset_id,
        duration_frames: num("durationFrames", 12.0)?,
        stagger_frames: num("staggerFrames", 3.0)?,
        intensity: num("intensity", 1.0)?,
        order,
        easing,
        seed: num("seed", 0.0)?,
        unit,
        offset_frames: num("offsetFrames", 0.0)?,
    })
}

pub fn parse_text_motion(
    map: &Map<String, Value>,
    what: &str,
) -> Result<Option<TextMotionSpec>, String> {
    parse_text_motion_with_warnings(map, what, &mut Vec::new())
}

pub fn parse_text_motion_with_warnings(
    map: &Map<String, Value>,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<TextMotionSpec>, String> {
    let Some(raw) = map.get("textMotion").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let obj = raw
        .as_object()
        .ok_or_else(|| format!("{what}: `textMotion` is not an object"))?;
    for k in obj.keys() {
        if !matches!(k.as_str(), "in" | "out" | "loop") {
            warnings.push(format!(
                "{what}: `textMotion` has unknown slot `{k}` (ignored)"
            ));
        }
    }
    let mut slot = |k: &str| -> Result<Option<TextMotionEffect>, String> {
        match obj.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => parse_effect(v, what, warnings).map(Some),
        }
    };
    let spec = TextMotionSpec {
        r#in: slot("in")?,
        out: slot("out")?,
        r#loop: slot("loop")?,
    };
    if spec.r#in.is_none() && spec.out.is_none() && spec.r#loop.is_none() {
        Ok(None)
    } else {
        Ok(Some(spec))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion1_get_active_slot_does_not_saturate_to_half_duration() {
        // 2 words -> real `in` window is 12 + 3 * (2 - 1) = 15 frames (NOT 45 from MAX_SAFE_INTEGER!)
        let spec = TextMotionSpec {
            r#in: Some(TextMotionEffect {
                preset_id: TextMotionPresetId::FadeUp,
                duration_frames: 12.0,
                stagger_frames: 3.0,
                intensity: 1.0,
                order: TextMotionOrder::Forward,
                easing: TextMotionEasing::EaseOut,
                seed: 0.0,
                unit: Some(TextMotionUnit::Word),
                offset_frames: 0.0,
            }),
            out: None,
            r#loop: Some(TextMotionEffect {
                preset_id: TextMotionPresetId::Wave,
                duration_frames: 24.0,
                stagger_frames: 2.0,
                intensity: 1.0,
                order: TextMotionOrder::Forward,
                easing: TextMotionEasing::Linear,
                seed: 0.0,
                unit: Some(TextMotionUnit::Character),
                offset_frames: 0.0,
            }),
        };
        let active = get_active_slot(&spec, 20.0, 90.0, &["Hello world"]);
        assert_eq!(
            active.map(|(s, _)| s),
            Some(TextMotionSlot::Loop),
            "at frame 20 (past 15-frame in window), Loop must be active instead of saturated In"
        );

        // Out-only spec with 6 chars -> window = 1 + 2*5 = 11 -> out_start = 79 (NOT 45)
        let out_spec = TextMotionSpec {
            r#in: None,
            out: Some(TextMotionEffect {
                preset_id: TextMotionPresetId::TypewriterErase,
                duration_frames: 1.0,
                stagger_frames: 2.0,
                intensity: 1.0,
                order: TextMotionOrder::Backward,
                easing: TextMotionEasing::Linear,
                seed: 0.0,
                unit: Some(TextMotionUnit::Character),
                offset_frames: 0.0,
            }),
            r#loop: None,
        };
        assert_eq!(get_active_slot(&out_spec, 65.0, 90.0, &["abcdef"]), None);
        assert_eq!(
            get_active_slot(&out_spec, 80.0, 90.0, &["abcdef"]).map(|(s, _)| s),
            Some(TextMotionSlot::Out)
        );
    }
}
