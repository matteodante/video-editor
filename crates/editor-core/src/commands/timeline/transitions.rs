use crate::commands::{NewTransitionSpec, SessionError, TransitionPropertySpec};
use crate::transitions::{
    Property as TransitionProperty, Timing, Transition, is_supported_transition,
};
use std::collections::BTreeMap;

pub(in crate::commands) fn parse_transition_timing(
    timing: Option<&str>,
    bezier: Option<crate::keyframes::Bezier>,
) -> Result<Timing, SessionError> {
    match timing {
        None | Some("linear") | Some("spring") => Ok(Timing::Linear),
        Some("ease-in") => Ok(Timing::EaseIn),
        Some("ease-out") => Ok(Timing::EaseOut),
        Some("ease-in-out") => Ok(Timing::EaseInOut),
        Some("cubic-bezier") => Ok(Timing::CubicBezier(bezier)),
        Some(other) => Err(SessionError::Invalid {
            reason: format!(
                "invalid transition `timing`: `{other}` (allowed: linear, spring, ease-in, ease-out, ease-in-out, cubic-bezier)"
            ),
        }),
    }
}

pub(in crate::commands) fn parse_transition_direction(
    direction: Option<&str>,
    presentation: &str,
) -> Result<u32, SessionError> {
    match direction {
        None => Ok(if presentation == "edgeWipe" { 2 } else { 0 }),
        Some("from-left") => Ok(0),
        Some("from-right") => Ok(1),
        Some("from-top") => Ok(2),
        Some("from-bottom") => Ok(3),
        Some(other) => Err(SessionError::Invalid {
            reason: format!(
                "invalid transition `direction`: `{other}` (allowed: from-left, from-right, from-top, from-bottom)"
            ),
        }),
    }
}

pub(in crate::commands) fn parse_transition_properties(
    raw_props: &BTreeMap<String, TransitionPropertySpec>,
) -> Result<BTreeMap<String, TransitionProperty>, SessionError> {
    let mut properties = BTreeMap::new();
    for (key, val) in raw_props {
        let prop = match val {
            TransitionPropertySpec::Number(n) => {
                if !n.is_finite() {
                    return Err(SessionError::Invalid {
                        reason: format!("transition property `{key}` must be finite"),
                    });
                }
                TransitionProperty::Number(*n)
            }
            TransitionPropertySpec::List(list) => {
                if list.iter().flatten().any(|n| !n.is_finite()) {
                    return Err(SessionError::Invalid {
                        reason: format!("transition property `{key}` list must be finite"),
                    });
                }
                TransitionProperty::List(list.clone())
            }
        };
        properties.insert(key.clone(), prop);
    }
    Ok(properties)
}

pub(super) fn build_transition(spec: &NewTransitionSpec) -> Result<Transition, SessionError> {
    if !is_supported_transition(&spec.presentation) {
        return Err(SessionError::Invalid {
            reason: format!("unsupported transition `{}`", spec.presentation),
        });
    }
    if !spec.duration_in_frames.is_finite() || spec.duration_in_frames <= 0.0 {
        return Err(SessionError::Invalid {
            reason: "transition duration must be positive".into(),
        });
    }
    let bezier = match spec.bezier_points {
        None => None,
        Some([x1, y1, x2, y2]) => {
            if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
                return Err(SessionError::Invalid {
                    reason: "transition bezierPoints must be finite".into(),
                });
            }
            Some(crate::keyframes::Bezier { x1, y1, x2, y2 })
        }
    };
    let timing = parse_transition_timing(spec.timing.as_deref(), bezier)?;
    let direction = parse_transition_direction(spec.direction.as_deref(), &spec.presentation)?;
    let properties = match &spec.properties {
        Some(raw_props) => parse_transition_properties(raw_props)?,
        None => BTreeMap::new(),
    };
    Ok(Transition {
        id: spec.id.clone(),
        presentation: spec.presentation.clone(),
        timing,
        left_clip_id: spec.left_clip_id.clone(),
        right_clip_id: spec.right_clip_id.clone(),
        track_id: spec.track_id.clone(),
        duration_in_frames: spec.duration_in_frames,
        direction,
        alignment: spec.alignment,
        properties,
    })
}
