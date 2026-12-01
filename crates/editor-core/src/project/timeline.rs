use super::{
    ProjectError,
    items::item,
    parse::{
        COMPOSITION_KEYS, TRACK_KEYS, empty_overrides, flag, number, object, required_number,
        string, warn_unknown_keys, whole_frames,
    },
    refuse,
    types::{
        AdjustmentLayer, AudioItem, Composition, Controller, Draw, Item, Layer, MaskLayer, Project,
        ReadMemo, Timeline, Track, TransitionDraw,
    },
};
use crate::audio::project_length;
use crate::effects::{Effect, resolve_animated_effects};
use crate::keyframes::{ItemKeyframes, parse_item_keyframes_with_warnings};
use crate::transitions::{
    Property, Timing, Transition, Window, is_supported_transition, participant_span, progress,
    resolve_windows,
};
use serde_json::{Map, Value};
use std::collections::HashMap;

const TRANSITION_KEYS: &[&str] = &[
    "id",
    "type",
    "presentation",
    "timing",
    "bezierPoints",
    "leftClipId",
    "rightClipId",
    "trackId",
    "durationInFrames",
    "direction",
    "alignment",
    "properties",
    "presetId",
    "createdAt",
    "lastModifiedAt",
];

pub(super) fn timeline_body(
    map: &Map<String, Value>,
    what: &str,
    nested: bool,
    mut memo: Option<&mut ReadMemo>,
    warnings: &mut Vec<String>,
) -> Result<Timeline, ProjectError> {
    let list = |key: &str| -> Result<&Vec<Value>, ProjectError> {
        map.get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| refuse(format!("{what} has no `{key}` list")))
    };
    let mut keyframes = HashMap::new();
    if let Some(entries) = map.get("keyframes").filter(|v| !v.is_null()) {
        let mut seen = std::collections::HashSet::new();
        for entry in entries
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `keyframes` is not a list")))?
        {
            let kept = entry
                .get("itemId")
                .and_then(Value::as_str)
                .and_then(|id| memo.as_ref()?.keyframes.get(id))
                .filter(|(json, _, _)| json == entry)
                .map(|(_, lanes, w)| (lanes.clone(), w.clone()));
            let (id, lanes) = match kept {
                Some((lanes, cached_warnings)) => {
                    warnings.extend(cached_warnings);
                    (
                        entry["itemId"].as_str().unwrap_or_default().to_owned(),
                        lanes,
                    )
                }
                None => {
                    let mut entry_warnings = Vec::new();
                    let (id, lanes) =
                        parse_item_keyframes_with_warnings(entry, &mut entry_warnings)
                            .map_err(refuse)?;
                    warnings.extend(entry_warnings.iter().cloned());
                    if let Some(m) = memo.as_deref_mut() {
                        m.keyframes
                            .insert(id.clone(), (entry.clone(), lanes.clone(), entry_warnings));
                    }
                    (id, lanes)
                }
            };
            seen.insert(id.clone());
            keyframes.insert(id, lanes);
        }
        if let Some(m) = memo.as_deref_mut() {
            m.keyframes.retain(|id, _| seen.contains(id));
        }
    }
    let tracks = list("tracks")?
        .iter()
        .map(|v| track(v, warnings))
        .collect::<Result<Vec<_>, _>>()?;
    let mut layers = Vec::new();
    let mut masks = Vec::new();
    let mut controllers = Vec::new();
    let mut adjustments = Vec::new();
    let mut audio = Vec::new();
    let mut last_end = 0;
    let mut seen = std::collections::HashSet::new();
    for value in list("items")? {
        let id = value.get("id").and_then(Value::as_str);
        let kept = id
            .and_then(|id| memo.as_ref()?.items.get(id))
            .filter(|(json, _, _)| json == value)
            .map(|(_, item, w)| (item.clone(), w.clone()));
        let read = match kept {
            Some((item, cached_warnings)) => {
                warnings.extend(cached_warnings);
                item
            }
            None => {
                let mut item_warnings = Vec::new();
                let read = item(value, nested, &mut item_warnings)?;
                warnings.extend(item_warnings.iter().cloned());
                if let (Some(m), Some(id)) = (memo.as_deref_mut(), id) {
                    m.items
                        .insert(id.to_owned(), (value.clone(), read.clone(), item_warnings));
                }
                read
            }
        };
        if let Some(id) = id {
            seen.insert(id.to_owned());
        }
        let (from, duration) = match read {
            Item::Image(layer) => {
                let span = (layer.from, layer.duration_in_frames);
                layers.push(*layer);
                span
            }
            Item::Mask(mask) => {
                let span = (mask.from, mask.duration_in_frames);
                masks.push(mask);
                span
            }
            Item::Controller(c) => {
                let span = (c.from, c.duration_in_frames);
                controllers.push(c);
                span
            }
            Item::Adjustment(a) => {
                let span = (a.from, a.duration_in_frames);
                adjustments.push(a);
                span
            }
            Item::Audio(a) => {
                let span = (a.from, a.duration_in_frames);
                audio.push(a);
                span
            }
        };
        last_end = last_end.max(from + duration);
    }
    if let Some(m) = memo {
        m.items.retain(|id, _| seen.contains(id));
    }
    let placed = layers
        .iter()
        .map(|l| (&l.id, &l.track_id))
        .chain(masks.iter().map(|m| (&m.id, &m.track_id)))
        .chain(controllers.iter().map(|c| (&c.id, &c.track_id)))
        .chain(adjustments.iter().map(|a| (&a.id, &a.track_id)))
        .chain(audio.iter().map(|a| (&a.id, &a.track_id)));
    for (id, track_id) in placed {
        if !tracks.iter().any(|t| &t.id == track_id) {
            return Err(refuse(format!(
                "the item `{id}` is on a track {what} does not have"
            )));
        }
    }
    let transitions = match map.get("transitions").filter(|v| !v.is_null()) {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .ok_or_else(|| refuse(format!("{what}'s `transitions` is not a list")))?
            .iter()
            .map(|entry| transition(entry, warnings))
            .collect::<Result<Vec<_>, _>>()?,
    };
    for t in &transitions {
        for id in [&t.left_clip_id, &t.right_clip_id] {
            if masks.iter().any(|m| &m.id == id) {
                return Err(refuse(format!(
                    "the transition `{}` has the mask `{id}` as a clip",
                    t.id
                )));
            }
        }
    }
    let windows = resolve_windows(&transitions, &|id: &str| {
        layers
            .iter()
            .find(|l| l.id == id)
            .map(|l| (l.from as f64, l.duration_in_frames as f64))
            .or_else(|| {
                audio
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| (a.from as f64, a.duration_in_frames as f64))
            })
    });
    graph_references(
        &layers,
        &masks,
        &controllers,
        &adjustments,
        &audio,
        &keyframes,
        what,
    )?;
    for layer in &layers {
        if let super::types::Content::Video {
            clip,
            embedded_audio,
            ..
        } = &layer.content
            && let Some(curve) = &clip.timing.speed_curve
        {
            let non_constant = curve.keys.len() > 1
                || (curve.keys[0].speed - clip.timing.speed.unwrap_or(1.0)).abs() > 1e-6;
            if non_constant {
                let track = tracks.iter().find(|t| t.id == layer.track_id);
                let track_vol = track.map_or(0.0, |t| t.volume);
                let track_muted = track.is_some_and(|t| t.muted);
                let has_vol_kf = keyframes
                    .get(&layer.id)
                    .is_some_and(|k| !k.lane(crate::keyframes::Property::Volume).is_empty());
                let is_muted = track_muted
                    || embedded_audio.muted
                    || (!has_vol_kf && embedded_audio.volume + track_vol <= -59.9);
                if !is_muted {
                    return Err(refuse(format!(
                        "the video item `{}` {what} has `speedCurve` with unmuted audio, which v2 does not mix yet",
                        layer.id
                    )));
                }
            }
        }
    }
    Ok(Timeline {
        tracks,
        layers,
        masks,
        controllers,
        keyframes,
        transitions,
        windows,
        adjustments,
        audio,
        last_end,
    })
}

fn graph_references(
    layers: &[Layer],
    masks: &[MaskLayer],
    controllers: &[Controller],
    adjustments: &[AdjustmentLayer],
    audio: &[AudioItem],
    keyframes: &HashMap<String, ItemKeyframes>,
    what: &str,
) -> Result<(), ProjectError> {
    let untracked =
        |id: &str| adjustments.iter().any(|a| a.id == id) || audio.iter().any(|a| a.id == id);
    let parents = layers
        .iter()
        .map(|l| (&l.id, &l.parent))
        .chain(masks.iter().map(|m| (&m.id, &m.parent)))
        .chain(controllers.iter().map(|c| (&c.id, &c.parent)));
    for (child, binding) in parents {
        let Some(parent) = binding.as_ref().and_then(|b| b.parent.as_deref()) else {
            continue;
        };
        if untracked(parent) {
            return Err(refuse(format!(
                "the item `{child}` {what} has the parent `{parent}`, an item whose transform v2 does not read yet"
            )));
        }
    }
    for (id, k) in keyframes {
        let read = k
            .links
            .iter()
            .filter(|l| l.enabled)
            .map(|l| l.source_item.clone())
            .chain(
                k.expressions
                    .iter()
                    .filter(|e| e.enabled)
                    .flat_map(|e| crate::expression::referenced_properties(&e.source))
                    .map(|(item, _)| item),
            );
        for source in read {
            if untracked(&source) {
                return Err(refuse(format!(
                    "the item `{id}` {what} reads the item `{source}` by a link or an expression, an item whose transform v2 does not read yet"
                )));
            }
        }
    }
    Ok(())
}

fn transition(value: &Value, warnings: &mut Vec<String>) -> Result<Transition, ProjectError> {
    let map = object(value, "a transition")?;
    let id = string(map, "id", "a transition")?.to_string();
    let what = format!("the transition `{id}`");
    warn_unknown_keys(map, TRANSITION_KEYS, &what, warnings);
    let presentation = string(map, "presentation", &what)?.to_string();
    if !is_supported_transition(&presentation) {
        return Err(refuse(format!(
            "{what} is an unknown transition `{presentation}`"
        )));
    }
    let bezier = match map.get("bezierPoints") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let b = object(v, &what)?;
            let n = |k: &str| required_number(b, k, &what);
            Some(crate::keyframes::Bezier {
                x1: n("x1")?,
                y1: n("y1")?,
                x2: n("x2")?,
                y2: n("y2")?,
            })
        }
    };
    let timing = match map.get("timing").and_then(Value::as_str) {
        None | Some("linear") | Some("spring") => Timing::Linear,
        Some("ease-in") => Timing::EaseIn,
        Some("ease-out") => Timing::EaseOut,
        Some("ease-in-out") => Timing::EaseInOut,
        Some("cubic-bezier") => Timing::CubicBezier(bezier),
        Some(other) => {
            return Err(refuse(format!(
                "{what} has the timing `{other}`, which 0.1.11 does not have"
            )));
        }
    };
    let direction = match map.get("direction") {
        None | Some(Value::Null) => {
            if presentation == "edgeWipe" {
                2
            } else {
                0
            }
        }
        Some(v) => match v.as_str() {
            Some("from-left") => 0,
            Some("from-right") => 1,
            Some("from-top") => 2,
            Some("from-bottom") => 3,
            _ => {
                return Err(refuse(format!(
                    "{what} has the direction {v}, which 0.1.11 does not have"
                )));
            }
        },
    };
    let mut properties = std::collections::BTreeMap::new();
    if let Some(p) = map.get("properties").filter(|v| !v.is_null()) {
        for (key, v) in object(p, &what)? {
            let property = match v {
                Value::Null => continue,
                Value::Number(n) => Property::Number(n.as_f64().unwrap_or_default()),
                Value::Array(list) if list.iter().all(|e| e.is_number() || e.is_null()) => {
                    Property::List(list.iter().map(Value::as_f64).collect())
                }
                v => {
                    return Err(refuse(format!(
                        "{what} has the property `{key}: {v}`, which v2 does not read yet"
                    )));
                }
            };
            properties.insert(key.clone(), property);
        }
    }
    Ok(Transition {
        presentation,
        timing,
        left_clip_id: string(map, "leftClipId", &what)?.to_string(),
        right_clip_id: string(map, "rightClipId", &what)?.to_string(),
        track_id: string(map, "trackId", &what)?.to_string(),
        duration_in_frames: required_number(map, "durationInFrames", &what)?,
        direction,
        alignment: number(map, "alignment", &what)?,
        properties,
        id,
    })
}

pub(super) fn composition(
    value: &Value,
    warnings: &mut Vec<String>,
) -> Result<(String, Composition), ProjectError> {
    let map = object(value, "a composition")?;
    let id = string(map, "id", "a composition")?.to_string();
    let what = format!("the composition `{id}`");
    warn_unknown_keys(map, COMPOSITION_KEYS, &what, warnings);
    if !empty_overrides(map.get("compositionControls")) {
        return Err(refuse(format!(
            "{what} has controls, which v2 does not draw yet"
        )));
    }
    let timeline = timeline_body(map, &what, true, None, warnings)?;
    Ok((
        id,
        Composition {
            timeline,
            fps: required_number(map, "fps", &what)?,
            duration_in_frames: whole_frames(map, "durationInFrames", &what)?,
            width: required_number(map, "width", &what)?,
            height: required_number(map, "height", &what)?,
        },
    ))
}

fn track(value: &Value, warnings: &mut Vec<String>) -> Result<Track, ProjectError> {
    let map = object(value, "a track")?;
    let id = string(map, "id", "a track")?.to_string();
    let what = format!("the track `{id}`");
    warn_unknown_keys(map, TRACK_KEYS, &what, warnings);
    Ok(Track {
        order: number(map, "order", &what)?.unwrap_or(0.0),
        visible: flag(map, "visible", &what)?.unwrap_or(true),
        solo: flag(map, "solo", &what)?.unwrap_or(false),
        muted: flag(map, "muted", &what)?.unwrap_or(false),
        volume: number(map, "volume", &what)?.unwrap_or(0.0),
        id,
    })
}

impl Project {
    /// The keyframes of the root timeline's item `id` (`Timeline::keyframes`).
    pub fn keyframes(&self, id: &str) -> Option<&ItemKeyframes> {
        self.timeline.keyframes(id)
    }

    /// The root timeline's masks over `layer` (`Timeline::masks_over`).
    pub fn masks_over(&self, layer: &Layer, frame: i64) -> Vec<&MaskLayer> {
        self.timeline.masks_over(layer, frame)
    }

    /// The root timeline's layers shown at `frame` (`Timeline::layers_at`).
    pub fn layers_at(&self, frame: i64) -> Vec<&Layer> {
        self.timeline.layers_at(frame)
    }

    /// The root timeline's layers.
    pub fn layers(&self) -> &[Layer] {
        self.timeline.layers()
    }

    /// The project's length in frames: the end of its last item, at least a second.
    pub fn length_in_frames(&self) -> i64 {
        project_length(self.timeline.last_end, self.fps).unwrap_or(self.timeline.last_end)
    }
}

impl Timeline {
    /// The keyframes of the item `id`, when they animate it.
    pub fn keyframes(&self, id: &str) -> Option<&ItemKeyframes> {
        self.keyframes.get(id).filter(|k| crate::graph::animates(k))
    }

    /// The layer `id`.
    pub fn layer(&self, id: &str) -> Option<&Layer> {
        self.layers.iter().find(|l| l.id == id)
    }

    /// The mask `id`.
    pub fn mask(&self, id: &str) -> Option<&MaskLayer> {
        self.masks.iter().find(|m| m.id == id)
    }

    /// The null `id`.
    pub fn controller(&self, id: &str) -> Option<&Controller> {
        self.controllers.iter().find(|c| c.id == id)
    }

    /// The masks shown at `frame` that cut `layer`.
    pub fn masks_over(&self, layer: &Layer, frame: i64) -> Vec<&MaskLayer> {
        let order = |track_id: &str| {
            self.tracks
                .iter()
                .find(|t| t.id == track_id)
                .map_or(0.0, |t| t.order)
        };
        let below = order(&layer.track_id);
        let mut masks: Vec<&MaskLayer> = self
            .masks
            .iter()
            .filter(|m| {
                order(&m.track_id) < below
                    && frame >= m.from
                    && frame < m.from + m.duration_in_frames
            })
            .collect();
        masks.sort_by(|a, b| order(&a.track_id).total_cmp(&order(&b.track_id)));
        masks
    }

    /// The layers shown at `frame`, bottom first.
    pub fn layers_at(&self, frame: i64) -> Vec<&Layer> {
        let mut tracks: Vec<&Track> = self.tracks.iter().filter(|t| t.visible).collect();
        tracks.sort_by(|a, b| b.order.total_cmp(&a.order));
        tracks
            .into_iter()
            .flat_map(|t| {
                self.layers.iter().filter(move |l| {
                    l.track_id == t.id && frame >= l.from && frame < l.from + l.duration_in_frames
                })
            })
            .collect()
    }

    /// Every layer of the timeline.
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// The timeline's adjustment layers.
    pub fn adjustments(&self) -> &[AdjustmentLayer] {
        &self.adjustments
    }

    /// The `order` of the track `id` (0 when the timeline has no such track).
    pub fn track_order(&self, id: &str) -> f64 {
        self.tracks
            .iter()
            .find(|t| t.id == id)
            .map_or(0.0, |t| t.order)
    }

    /// The effects run on `layer` at `frame` (adjustment layers above first, topmost first, then the layer's own).
    pub fn effects_for(&self, layer: &Layer, frame: i64) -> Vec<Effect> {
        let order = |track_id: &str| {
            self.tracks
                .iter()
                .find(|t| t.id == track_id)
                .map_or(0.0, |t| t.order)
        };
        let below = order(&layer.track_id);
        let mut active: Vec<&AdjustmentLayer> = self
            .adjustments
            .iter()
            .filter(|a| {
                below > order(&a.track_id)
                    && frame >= a.from
                    && frame < a.from + a.duration_in_frames
            })
            .collect();
        active.sort_by(|a, b| order(&a.track_id).total_cmp(&order(&b.track_id)));
        let mut out = Vec::new();
        for a in active {
            if let Some(live) = &a.live_effects {
                out.extend(live.iter().cloned());
            } else {
                out.extend(resolve_animated_effects(
                    &a.effects,
                    self.keyframes(&a.id),
                    (frame - a.from) as f64,
                ));
            }
        }
        if let Some(live) = &layer.live_effects {
            out.extend(live.iter().cloned());
        } else {
            out.extend(resolve_animated_effects(
                &layer.effects,
                self.keyframes(&layer.id),
                (frame - layer.from) as f64,
            ));
        }
        out
    }

    /// What `frame` draws, bottom first.
    pub fn draws_at(&self, frame: i64) -> Vec<Draw<'_>> {
        let f = frame as f64;
        let active: Vec<&Window> = self
            .windows
            .iter()
            .filter(|w| f >= w.start_frame && f < w.end_frame)
            .collect();
        let taken = |id: &str| {
            active.iter().any(|w| {
                let t = &self.transitions[w.transition];
                t.left_clip_id == id || t.right_clip_id == id
            })
        };
        let order_of = |track_id: &str| {
            self.tracks
                .iter()
                .find(|t| t.id == track_id)
                .map_or(0.0, |t| t.order)
        };
        let mut tracks: Vec<&Track> = self.tracks.iter().filter(|t| t.visible).collect();
        tracks.sort_by(|a, b| b.order.total_cmp(&a.order));
        let mut draws = Vec::new();
        for track in tracks {
            draws.extend(
                self.layers
                    .iter()
                    .filter(|l| {
                        l.track_id == track.id
                            && frame >= l.from
                            && frame < l.from + l.duration_in_frames
                            && !taken(&l.id)
                    })
                    .map(Draw::Layer),
            );
            for w in &active {
                let t = &self.transitions[w.transition];
                if order_of(&t.track_id) != track.order {
                    continue;
                }
                let stretched = |id: &str| {
                    let clip = self.layers.iter().find(|l| l.id == id)?;
                    let (from, duration) =
                        participant_span((clip.from as f64, clip.duration_in_frames as f64), w);
                    let mut layer = clip.clone();
                    layer.from = from as i64;
                    layer.duration_in_frames = duration as i64;
                    Some(layer)
                };
                let (Some(left), Some(right)) =
                    (stretched(&t.left_clip_id), stretched(&t.right_clip_id))
                else {
                    continue;
                };
                draws.push(Draw::Transition(Box::new(TransitionDraw {
                    transition: t,
                    window: w,
                    left,
                    right,
                    progress: progress(f - w.start_frame, w.duration_in_frames, t.timing),
                })));
            }
        }
        draws
    }
}
