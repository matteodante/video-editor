//! A layer's styles at one frame: its enabled styles, with their keyframed numbers applied.
//!
//! Lanes are keyed `layerStyle:<kind>:<styleId>:<param>` ([`PropertyId::LayerStyle`]), `param` being the style's JSON
//! key (`opacity`, `angle`, `distance`, `spread` or `choke`, `size`, `soften`, `depth`, `altitude`), at frames
//! relative to the layer's start. Colours and the stroke's position do not animate. A layer draws at most one style
//! of each kind: past the first enabled one, a kind's later styles are left out.

use crate::keyframes::{ItemKeyframes, interpolate};
use editor_types::layer::{LayerStyle, LayerStyleKind};
use editor_types::property::PropertyId;

/// Whether any of `styles` draws.
pub fn any_enabled(styles: &[LayerStyle]) -> bool {
    styles.iter().any(|s| s.enabled)
}

/// The styles of `styles` a layer draws at `relative_frame` (frames since the layer's start): the first enabled one
/// of each kind, each animated number read from its lane and held to the range the project file allows.
pub fn styles_at(
    styles: &[LayerStyle],
    keyframes: Option<&ItemKeyframes>,
    relative_frame: f64,
) -> Vec<LayerStyle> {
    let mut seen = Vec::with_capacity(styles.len());
    styles
        .iter()
        .filter(|s| s.enabled)
        .filter(|s| {
            let first = !seen.contains(&s.kind);
            seen.push(s.kind);
            first
        })
        .map(|style| {
            let mut s = style.clone();
            let Some(k) = keyframes else {
                return s;
            };
            let read = |param: &str, base: f64| {
                let lane = k.lane(&PropertyId::LayerStyle {
                    style_id: style.id.clone(),
                    kind: style.kind,
                    param: param.to_owned(),
                });
                if lane.is_empty() {
                    base
                } else {
                    interpolate(lane, relative_frame, base)
                }
            };
            let spread_key = match style.kind {
                LayerStyleKind::InnerShadow | LayerStyleKind::InnerGlow => "choke",
                _ => "spread",
            };
            s.opacity = read("opacity", s.opacity).clamp(0.0, 1.0);
            s.angle_deg = read("angle", s.angle_deg);
            s.distance = read("distance", s.distance).max(0.0);
            s.spread_or_choke = read(spread_key, s.spread_or_choke).clamp(0.0, 100.0);
            s.size = read("size", s.size).max(0.0);
            s.soften = read("soften", s.soften).max(0.0);
            s.depth = read("depth", s.depth).max(0.0);
            s.altitude_deg = read("altitude", s.altitude_deg).clamp(0.0, 90.0);
            s
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyframes::{Easing, KeyframeLane, UnifiedKeyframe};

    fn lane(param: &str, frames: &[(f64, f64)]) -> KeyframeLane {
        KeyframeLane {
            property: PropertyId::LayerStyle {
                style_id: "ds".into(),
                kind: LayerStyleKind::DropShadow,
                param: param.into(),
            },
            keyframes: frames
                .iter()
                .map(|&(f, v)| UnifiedKeyframe::scalar(f, v, Easing::Linear, None))
                .collect(),
        }
    }

    #[test]
    fn disabled_styles_drop_out_and_keyframed_numbers_follow_their_lanes_within_range() {
        let mut shadow = LayerStyle::with_defaults("ds", LayerStyleKind::DropShadow);
        shadow.distance = 5.0;
        let mut off = LayerStyle::with_defaults("og", LayerStyleKind::OuterGlow);
        off.enabled = false;
        let keyframes = ItemKeyframes {
            lanes: vec![
                lane("distance", &[(0.0, 0.0), (10.0, 20.0)]),
                lane("opacity", &[(0.0, 2.0)]),
                lane("spread", &[(0.0, 50.0), (10.0, 150.0)]),
            ],
            ..Default::default()
        };
        let at = |f: f64| styles_at(&[shadow.clone(), off.clone()], Some(&keyframes), f);
        assert_eq!(at(0.0).len(), 1, "the disabled glow is gone");
        assert_eq!(at(5.0)[0].distance, 10.0);
        assert_eq!(at(-3.0)[0].distance, 0.0, "held before the first key");
        assert_eq!(at(40.0)[0].distance, 20.0, "held after the last key");
        assert_eq!(at(5.0)[0].opacity, 1.0, "opacity is held to 0..1");
        assert_eq!(
            at(10.0)[0].spread_or_choke,
            100.0,
            "spread is held to 0..100"
        );
        assert_eq!(
            at(5.0)[0].size,
            shadow.size,
            "a number with no lane keeps its value"
        );
        assert_eq!(
            styles_at(&[shadow.clone()], None, 3.0),
            vec![shadow.clone()]
        );
    }

    #[test]
    fn only_the_first_enabled_style_of_a_kind_draws() {
        let mut first_off = LayerStyle::with_defaults("a", LayerStyleKind::DropShadow);
        first_off.enabled = false;
        let second = LayerStyle::with_defaults("b", LayerStyleKind::DropShadow);
        let third = LayerStyle::with_defaults("c", LayerStyleKind::DropShadow);
        let glow = LayerStyle::with_defaults("g", LayerStyleKind::OuterGlow);
        let ids: Vec<String> = styles_at(&[first_off.clone(), second, third, glow], None, 0.0)
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["b", "g"]);
        assert!(!any_enabled(&[first_off]));
    }
}
