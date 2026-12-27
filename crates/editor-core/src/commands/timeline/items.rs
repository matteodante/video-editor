use crate::commands::{
    NewLayerKind, NewLayerSpec, RemovedItemSnapshot, SessionError, TransformPatch,
};
use crate::keyframes::ItemKeyframes;
use crate::project::types::AudioItem;
use crate::project::{AutoOrientMode, Content, EmbeddedAudio, Layer, Timeline, Transform3D};
use crate::text::{HAlign, Span, TextStyle, VAlign};
use crate::time::to_rate;
use crate::timeline::position::ClipTiming;
use crate::timeline::video::VideoClip;
use crate::transforms::TransformProperties;
use crate::transitions::{Transition, resolve_windows};

pub(in crate::commands) fn has_item_id(tl: &Timeline, id: &str) -> bool {
    tl.layers.iter().any(|l| l.id == id)
        || tl.masks.iter().any(|m| m.id == id)
        || tl.controllers.iter().any(|c| c.id == id)
        || tl.adjustments.iter().any(|a| a.id == id)
        || tl.audio.iter().any(|a| a.id == id)
        || tl.cameras.iter().any(|c| c.id == id)
        || tl.lights.iter().any(|l| l.id == id)
}

pub(in crate::commands) fn item_enabled_mut<'a>(
    tl: &'a mut Timeline,
    item_id: &str,
) -> Result<&'a mut bool, SessionError> {
    tl.layers
        .iter_mut()
        .find(|l| l.id == item_id)
        .map(|l| &mut l.enabled)
        .or_else(|| {
            tl.audio
                .iter_mut()
                .find(|a| a.id == item_id)
                .map(|a| &mut a.enabled)
        })
        .or_else(|| {
            tl.adjustments
                .iter_mut()
                .find(|a| a.id == item_id)
                .map(|a| &mut a.enabled)
        })
        .or_else(|| {
            tl.masks
                .iter_mut()
                .find(|m| m.id == item_id)
                .map(|m| &mut m.enabled)
        })
        .or_else(|| {
            tl.controllers
                .iter_mut()
                .find(|c| c.id == item_id)
                .map(|c| &mut c.enabled)
        })
        .or_else(|| {
            tl.cameras
                .iter_mut()
                .find(|c| c.id == item_id)
                .map(|c| &mut c.enabled)
        })
        .or_else(|| {
            tl.lights
                .iter_mut()
                .find(|l| l.id == item_id)
                .map(|l| &mut l.enabled)
        })
        .ok_or_else(|| SessionError::NotFound {
            what: format!("item `{item_id}`"),
        })
}

pub(super) fn insert_new_layer(tl: &mut Timeline, spec: &NewLayerSpec) -> Result<(), SessionError> {
    let base_layer = |content: Content| Layer {
        id: spec.id.clone(),
        track_id: spec.track_id.clone(),
        from: spec.from,
        duration_in_frames: spec.duration_in_frames,
        content,
        source_size: spec.source_size,
        transform: None,
        transform_3d: Transform3D::default(),
        material_3d: None,
        collapse_transformations: false,
        crop: None,
        blend_mode: 0,
        effects: Vec::new(),
        layer_styles: Vec::new(),
        is_guide: spec.is_guide.unwrap_or(false),
        enabled: true,
        auto_orient: AutoOrientMode::Off,
        time_remap: None,
        parent: None,
        motion_layers: Vec::new(),
        motion_modifiers: Vec::new(),
        pin: None,
        live: None,
        live_effects: None,
        fade_in_seconds: 0.0,
        fade_out_seconds: 0.0,
        metadata: None,
        track_matte: None,
        control_overrides: std::collections::BTreeMap::new(),
        linked_group_id: None,
        origin_id: None,
    };
    match &spec.payload {
        NewLayerKind::Image { media_id } => {
            tl.layers.push(base_layer(Content::Image {
                media_id: media_id.clone(),
                speed: None,
                fit: None,
            }));
        }
        NewLayerKind::Null => {
            tl.layers.push(base_layer(Content::Null));
        }
        NewLayerKind::Text {
            text,
            font_size,
            font_family,
        } => {
            let font = crate::text::Font {
                family: font_family.clone(),
                size: *font_size,
                weight: 400,
                italic: false,
            };
            tl.layers.push(base_layer(Content::Text(TextStyle {
                text: text.clone(),
                font_size: *font_size,
                font_family: font_family.clone(),
                font_weight: 400,
                color: [255, 255, 255],
                letter_spacing: 0.0,
                line_height: 1.2,
                align: HAlign::Center,
                vertical: VAlign::Middle,
                padding: 16.0,
                background: None,
                background_radius: 0.0,
                underline: false,
                stroke: None,
                shadow: None,
                spans: vec![Span {
                    text: text.clone(),
                    font,
                    letter_spacing: 0.0,
                    color: [255, 255, 255],
                    underline: false,
                    own_size: false,
                }],
                inline: false,
                preset: false,
                preset_id: None,
                motion: None,
                animators: Vec::new(),
                path: None,
                text_role: None,
                caption_source: None,
            })));
        }
        NewLayerKind::Video {
            media_id,
            source_start,
            source_fps,
            source_duration,
            speed,
            muted,
        } => {
            let spd = if speed.is_finite() && *speed > 0.0 {
                *speed
            } else {
                1.0
            };
            let timing = ClipTiming {
                curve_kind: true,
                source_start: Some(*source_start),
                source_end: None,
                source_rate: source_fps.map(to_rate),
                speed: Some(spd),
                speed_curve: None,
                remainder: None,
                reversed: false,
                duration_in_frames: Some(spec.duration_in_frames as f64),
            };
            tl.layers.push(base_layer(Content::Video {
                media_id: media_id.clone(),
                clip: VideoClip {
                    timing,
                    from: spec.from,
                    span_from: spec.from,
                    span_source_start: *source_start,
                    duration_in_frames: spec.duration_in_frames as f64,
                    source_fps: *source_fps,
                    source_duration: *source_duration,
                },
                speaks: !*muted,
                embedded_audio: Box::new(EmbeddedAudio {
                    muted: *muted,
                    has_src: false,
                    volume: 0.0,
                    fade_in: (0.0, 0.0, 0.0),
                    fade_out: (0.0, 0.0, 0.0),
                    speed: spd,
                    is_reversed: false,
                    pitch_semitones: 0.0,
                    pitch_cents: 0.0,
                    source_start_exact: *source_start,
                    source_fps: *source_fps,
                    eq: None,
                    ducking: None,
                    channel_map: None,
                }),
                input_color: None,
                look: None,
                stabilization: None,
                motion_blur: None,
                shadow_pieces: Vec::new(),
                shadow_ranges: Vec::new(),
                fit: None,
            }));
        }
        NewLayerKind::Composition {
            composition_id,
            width,
            height,
        } => {
            tl.layers.push(base_layer(Content::Composition {
                id: composition_id.clone(),
                width: *width,
                height: *height,
                source_start: 0,
                remainder: None,
                speed: 1.0,
                source_fps: None,
            }));
        }
        NewLayerKind::Adjustment => {
            tl.adjustments.push(crate::project::AdjustmentLayer {
                id: spec.id.clone(),
                track_id: spec.track_id.clone(),
                from: spec.from,
                duration_in_frames: spec.duration_in_frames,
                effects: Vec::new(),
                live_effects: None,
                metadata: None,
                enabled: true,
            });
        }
        NewLayerKind::Audio {
            media_id,
            source_start,
            source_fps,
            volume,
        } => {
            tl.audio.push(AudioItem {
                id: spec.id.clone(),
                track_id: spec.track_id.clone(),
                media_id: media_id.clone(),
                composition_id: None,
                from: spec.from,
                duration_in_frames: spec.duration_in_frames,
                source_start: source_start.floor().max(0.0) as i64,
                source_start_exact: *source_start,
                source_fps: *source_fps,
                volume: *volume,
                fade_in: (0.0, 0.0, 0.0),
                fade_out: (0.0, 0.0, 0.0),
                speed: 1.0,
                is_reversed: false,
                pitch_semitones: 0.0,
                pitch_cents: 0.0,
                eq: None,
                ducking: None,
                metadata: None,
                channel_map: None,
                linked_group_id: None,
                origin_id: None,
                enabled: true,
            });
        }
    }
    Ok(())
}

pub(in crate::commands) type RemovedResult = (
    RemovedItemSnapshot,
    Option<(String, ItemKeyframes)>,
    Vec<(usize, Transition)>,
    (i64, i64),
    Option<crate::project::types::ExtrusionSettings>,
);

pub(in crate::commands) fn remove_item_with_attachments(
    tl: &mut Timeline,
    item_id: &str,
) -> Result<RemovedResult, SessionError> {
    let (snapshot, removed_span) = if let Some(idx) = tl.layers.iter().position(|l| l.id == item_id)
    {
        let l = tl.layers.remove(idx);
        let span = (l.from, l.from + l.duration_in_frames);
        (RemovedItemSnapshot::Layer(idx, Box::new(l)), span)
    } else if let Some(idx) = tl.masks.iter().position(|m| m.id == item_id) {
        let m = tl.masks.remove(idx);
        let span = (m.from, m.from + m.duration_in_frames);
        (RemovedItemSnapshot::Mask(idx, m), span)
    } else if let Some(idx) = tl.controllers.iter().position(|c| c.id == item_id) {
        let c = tl.controllers.remove(idx);
        let span = (c.from, c.from + c.duration_in_frames);
        (RemovedItemSnapshot::Controller(idx, c), span)
    } else if let Some(idx) = tl.adjustments.iter().position(|a| a.id == item_id) {
        let a = tl.adjustments.remove(idx);
        let span = (a.from, a.from + a.duration_in_frames);
        (RemovedItemSnapshot::Adjustment(idx, a), span)
    } else if let Some(idx) = tl.audio.iter().position(|a| a.id == item_id) {
        let a = tl.audio.remove(idx);
        let span = (a.from, a.from + a.duration_in_frames);
        (RemovedItemSnapshot::Audio(idx, a), span)
    } else {
        return Err(SessionError::NotFound {
            what: format!("item `{item_id}`"),
        });
    };
    let old_kf = tl
        .keyframes
        .remove(item_id)
        .map(|k| (item_id.to_owned(), k));
    let mut old_trans = Vec::new();
    let mut i = 0;
    let mut orig = 0;
    while i < tl.transitions.len() {
        if tl.transitions[i].left_clip_id == item_id || tl.transitions[i].right_clip_id == item_id {
            old_trans.push((orig, tl.transitions.remove(i)));
        } else {
            i += 1;
        }
        orig += 1;
    }
    let old_ext = tl.remove_extrusion(item_id);
    Ok((snapshot, old_kf, old_trans, removed_span, old_ext))
}

pub(in crate::commands) fn restore_snapshot_item(
    tl: &mut Timeline,
    item: RemovedItemSnapshot,
) -> String {
    let existing_id = match &item {
        RemovedItemSnapshot::Layer(_, l) => l.id.as_str(),
        RemovedItemSnapshot::Mask(_, m) => m.id.as_str(),
        RemovedItemSnapshot::Controller(_, c) => c.id.as_str(),
        RemovedItemSnapshot::Adjustment(_, a) => a.id.as_str(),
        RemovedItemSnapshot::Audio(_, a) => a.id.as_str(),
    };
    if has_item_id(tl, existing_id) {
        tl.layers.retain(|x| x.id != existing_id);
        tl.masks.retain(|x| x.id != existing_id);
        tl.controllers.retain(|x| x.id != existing_id);
        tl.adjustments.retain(|x| x.id != existing_id);
        tl.audio.retain(|x| x.id != existing_id);
    }
    match item {
        RemovedItemSnapshot::Layer(idx, l) => {
            let id = l.id.clone();
            let pos = idx.min(tl.layers.len());
            tl.layers.insert(pos, *l);
            id
        }
        RemovedItemSnapshot::Mask(idx, m) => {
            let id = m.id.clone();
            let pos = idx.min(tl.masks.len());
            tl.masks.insert(pos, m);
            id
        }
        RemovedItemSnapshot::Controller(idx, c) => {
            let id = c.id.clone();
            let pos = idx.min(tl.controllers.len());
            tl.controllers.insert(pos, c);
            id
        }
        RemovedItemSnapshot::Adjustment(idx, a) => {
            let id = a.id.clone();
            let pos = idx.min(tl.adjustments.len());
            tl.adjustments.insert(pos, a);
            id
        }
        RemovedItemSnapshot::Audio(idx, a) => {
            let id = a.id.clone();
            let pos = idx.min(tl.audio.len());
            tl.audio.insert(pos, a);
            id
        }
    }
}

pub(super) fn item_track_and_span(
    tl: &Timeline,
    item_id: &str,
) -> Result<(String, i64, i64), SessionError> {
    if let Some(l) = tl.layers.iter().find(|l| l.id == item_id) {
        return Ok((l.track_id.clone(), l.from, l.duration_in_frames));
    }
    if let Some(m) = tl.masks.iter().find(|m| m.id == item_id) {
        return Ok((m.track_id.clone(), m.from, m.duration_in_frames));
    }
    if let Some(c) = tl.controllers.iter().find(|c| c.id == item_id) {
        return Ok((c.track_id.clone(), c.from, c.duration_in_frames));
    }
    if let Some(a) = tl.adjustments.iter().find(|a| a.id == item_id) {
        return Ok((a.track_id.clone(), a.from, a.duration_in_frames));
    }
    if let Some(a) = tl.audio.iter().find(|a| a.id == item_id) {
        return Ok((a.track_id.clone(), a.from, a.duration_in_frames));
    }
    Err(SessionError::NotFound {
        what: format!("item `{item_id}`"),
    })
}

pub(in crate::commands) fn set_item_pos(
    tl: &mut Timeline,
    item_id: &str,
    new_from: i64,
    new_track: &Option<String>,
) -> Result<(i64, String, i64), SessionError> {
    if let Some(l) = tl.layers.iter_mut().find(|l| l.id == item_id) {
        let old_from = l.from;
        let old_track = l.track_id.clone();
        l.from = new_from;
        if let Content::Video { clip, .. } = &mut l.content {
            clip.from = new_from;
            clip.span_from = new_from;
        }
        if let Some(t) = new_track {
            l.track_id = t.clone();
        }
        return Ok((old_from, old_track, l.duration_in_frames));
    }
    if let Some(m) = tl.masks.iter_mut().find(|m| m.id == item_id) {
        let old_from = m.from;
        let old_track = m.track_id.clone();
        m.from = new_from;
        if let Some(t) = new_track {
            m.track_id = t.clone();
        }
        return Ok((old_from, old_track, m.duration_in_frames));
    }
    if let Some(c) = tl.controllers.iter_mut().find(|c| c.id == item_id) {
        let old_from = c.from;
        let old_track = c.track_id.clone();
        c.from = new_from;
        if let Some(t) = new_track {
            c.track_id = t.clone();
        }
        return Ok((old_from, old_track, c.duration_in_frames));
    }
    if let Some(a) = tl.adjustments.iter_mut().find(|a| a.id == item_id) {
        let old_from = a.from;
        let old_track = a.track_id.clone();
        a.from = new_from;
        if let Some(t) = new_track {
            a.track_id = t.clone();
        }
        return Ok((old_from, old_track, a.duration_in_frames));
    }
    if let Some(a) = tl.audio.iter_mut().find(|a| a.id == item_id) {
        let old_from = a.from;
        let old_track = a.track_id.clone();
        a.from = new_from;
        if let Some(t) = new_track {
            a.track_id = t.clone();
        }
        return Ok((old_from, old_track, a.duration_in_frames));
    }
    Err(SessionError::NotFound {
        what: format!("item `{item_id}`"),
    })
}

pub(super) fn set_item_from_only(tl: &mut Timeline, item_id: &str, new_from: i64) -> bool {
    if let Some(l) = tl.layers.iter_mut().find(|l| l.id == item_id) {
        l.from = new_from;
        if let Content::Video { clip, .. } = &mut l.content {
            clip.from = new_from;
            clip.span_from = new_from;
        }
        return true;
    }
    if let Some(m) = tl.masks.iter_mut().find(|m| m.id == item_id) {
        m.from = new_from;
        return true;
    }
    if let Some(c) = tl.controllers.iter_mut().find(|c| c.id == item_id) {
        c.from = new_from;
        return true;
    }
    if let Some(a) = tl.adjustments.iter_mut().find(|a| a.id == item_id) {
        a.from = new_from;
        return true;
    }
    if let Some(a) = tl.audio.iter_mut().find(|a| a.id == item_id) {
        a.from = new_from;
        return true;
    }
    false
}

pub(in crate::commands) fn shift_track_items_after(
    tl: &mut Timeline,
    track_id: &str,
    from_threshold: i64,
    delta_frames: i64,
) -> Vec<(String, i64)> {
    let mut shifted = Vec::new();
    for l in &mut tl.layers {
        if l.track_id == track_id && l.from >= from_threshold {
            shifted.push((l.id.clone(), l.from));
            l.from = (l.from + delta_frames).max(0);
            if let Content::Video { clip, .. } = &mut l.content {
                clip.from = l.from;
                clip.span_from = l.from;
            }
        }
    }
    for m in &mut tl.masks {
        if m.track_id == track_id && m.from >= from_threshold {
            shifted.push((m.id.clone(), m.from));
            m.from = (m.from + delta_frames).max(0);
        }
    }
    for c in &mut tl.controllers {
        if c.track_id == track_id && c.from >= from_threshold {
            shifted.push((c.id.clone(), c.from));
            c.from = (c.from + delta_frames).max(0);
        }
    }
    for a in &mut tl.adjustments {
        if a.track_id == track_id && a.from >= from_threshold {
            shifted.push((a.id.clone(), a.from));
            a.from = (a.from + delta_frames).max(0);
        }
    }
    for a in &mut tl.audio {
        if a.track_id == track_id && a.from >= from_threshold {
            shifted.push((a.id.clone(), a.from));
            a.from = (a.from + delta_frames).max(0);
        }
    }
    shifted
}

pub(super) struct TrimUndo {
    pub(super) old_from: i64,
    pub(super) old_duration: i64,
    pub(super) old_clip: Option<Box<VideoClip>>,
    pub(super) old_audio_speed: Option<f64>,
    pub(super) old_embedded_audio_source_start: Option<f64>,
    pub(super) old_audio_source_start: Option<(i64, f64)>,
}

pub(super) fn trim_item(
    tl: &mut Timeline,
    item_id: &str,
    new_from: i64,
    new_duration: i64,
    source_start_delta: f64,
    effective_fps: f64,
) -> Result<TrimUndo, SessionError> {
    if let Some(l) = tl.layers.iter_mut().find(|l| l.id == item_id) {
        let old_from = l.from;
        let old_duration = l.duration_in_frames;
        let mut old_clip = None;
        let mut old_audio_speed = None;
        let mut old_embedded_audio_source_start = None;
        if let Content::Video {
            clip,
            embedded_audio,
            ..
        } = &mut l.content
        {
            let saved_clip = clip.clone();
            let saved_audio_speed = embedded_audio.speed;
            let saved_ea_ss = embedded_audio.source_start_exact;
            crate::commands::nle_trim::trim_video(
                clip,
                embedded_audio,
                item_id,
                effective_fps,
                old_duration,
                new_duration,
                source_start_delta,
            )?;
            clip.from = new_from;
            clip.span_from = new_from;
            old_clip = Some(Box::new(saved_clip));
            old_audio_speed = Some(saved_audio_speed);
            old_embedded_audio_source_start = Some(saved_ea_ss);
        }
        l.from = new_from;
        l.duration_in_frames = new_duration;
        return Ok(TrimUndo {
            old_from,
            old_duration,
            old_clip,
            old_audio_speed,
            old_embedded_audio_source_start,
            old_audio_source_start: None,
        });
    }
    if let Some(a) = tl.audio.iter_mut().find(|a| a.id == item_id) {
        let old_from = a.from;
        let old_duration = a.duration_in_frames;
        let old_audio_ss = (a.source_start, a.source_start_exact);
        if new_duration != old_duration || source_start_delta != 0.0 {
            if new_duration > crate::commands::nle_trim::FRAME_LIMIT {
                return Err(SessionError::Invalid {
                    reason: format!(
                        "audio item `{item_id}` duration {new_duration} exceeds frame limit {}",
                        crate::commands::nle_trim::FRAME_LIMIT
                    ),
                });
            }
            let next_ss = a.source_start_exact + source_start_delta;
            if !next_ss.is_finite() || next_ss.floor() >= i64::MAX as f64 || next_ss < -1e-9 {
                return Err(SessionError::Invalid {
                    reason: format!("audio item `{item_id}` sourceStart is out of range"),
                });
            }
            let clamped = next_ss.max(0.0);
            a.source_start_exact = clamped;
            a.source_start = clamped.floor() as i64;
            a.duration_in_frames = new_duration;
        }
        a.from = new_from;
        return Ok(TrimUndo {
            old_from,
            old_duration,
            old_clip: None,
            old_audio_speed: None,
            old_embedded_audio_source_start: None,
            old_audio_source_start: Some(old_audio_ss),
        });
    }
    Err(SessionError::NotFound {
        what: format!("trimmable item `{item_id}`"),
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn restore_trimmed_item(
    tl: &mut Timeline,
    item_id: &str,
    old_from: i64,
    old_duration: i64,
    old_clip: Option<&VideoClip>,
    old_audio_speed: Option<f64>,
    old_embedded_audio_source_start: Option<f64>,
    old_audio_ss: Option<(i64, f64)>,
) -> Result<(), SessionError> {
    if let Some(l) = tl.layers.iter_mut().find(|l| l.id == item_id) {
        l.from = old_from;
        l.duration_in_frames = old_duration;
        if let Content::Video {
            clip,
            embedded_audio,
            ..
        } = &mut l.content
        {
            if let Some(original) = old_clip {
                clip.clone_from(original);
            }
            if let Some(speed) = old_audio_speed {
                embedded_audio.speed = speed;
            }
            if let Some(ea_ss) = old_embedded_audio_source_start {
                embedded_audio.source_start_exact = ea_ss;
            }
        }
        return Ok(());
    }
    if let Some(a) = tl.audio.iter_mut().find(|a| a.id == item_id) {
        a.from = old_from;
        a.duration_in_frames = old_duration;
        if let Some((ss, exact)) = old_audio_ss {
            a.source_start = ss;
            a.source_start_exact = exact;
        }
        return Ok(());
    }
    Err(SessionError::NotFound {
        what: format!("trimmable item `{item_id}`"),
    })
}

pub(super) fn patch_transform(
    tl: &mut Timeline,
    item_id: &str,
    patch: &TransformPatch,
) -> Result<Option<TransformProperties>, SessionError> {
    for val in [
        patch.x,
        patch.y,
        patch.width,
        patch.height,
        patch.anchor_x,
        patch.anchor_y,
        patch.rotation,
        patch.opacity,
        patch.corner_radius,
    ]
    .into_iter()
    .flatten()
    {
        if !val.is_finite() {
            return Err(SessionError::Invalid {
                reason: "transform patch field must be finite".into(),
            });
        }
    }
    let apply_p = |slot: &mut Option<TransformProperties>| -> Option<TransformProperties> {
        let old = *slot;
        let mut next = slot.unwrap_or_default();
        if let Some(v) = patch.x {
            next.x = Some(v);
        }
        if let Some(v) = patch.y {
            next.y = Some(v);
        }
        if let Some(v) = patch.width {
            next.width = Some(v);
        }
        if let Some(v) = patch.height {
            next.height = Some(v);
        }
        if let Some(v) = patch.anchor_x {
            next.anchor_x = Some(v);
        }
        if let Some(v) = patch.anchor_y {
            next.anchor_y = Some(v);
        }
        if let Some(v) = patch.rotation {
            next.rotation = Some(v);
        }
        if let Some(v) = patch.flip_horizontal {
            next.flip_horizontal = v;
        }
        if let Some(v) = patch.flip_vertical {
            next.flip_vertical = v;
        }
        if let Some(v) = patch.opacity {
            next.opacity = Some(v);
        }
        if let Some(v) = patch.corner_radius {
            next.corner_radius = Some(v);
        }
        if let Some(v) = patch.aspect_ratio_locked {
            next.aspect_ratio_locked = Some(v);
        }
        *slot = Some(next);
        old
    };
    if let Some(l) = tl.layers.iter_mut().find(|l| l.id == item_id) {
        return Ok(apply_p(&mut l.transform));
    }
    if let Some(m) = tl.masks.iter_mut().find(|m| m.id == item_id) {
        return Ok(apply_p(&mut m.transform));
    }
    if let Some(c) = tl.controllers.iter_mut().find(|c| c.id == item_id) {
        return Ok(apply_p(&mut c.transform));
    }
    Err(SessionError::NotFound {
        what: format!("transformable item `{item_id}`"),
    })
}

pub(super) fn set_raw_transform(
    tl: &mut Timeline,
    item_id: &str,
    val: Option<TransformProperties>,
) -> Result<(), SessionError> {
    if let Some(l) = tl.layers.iter_mut().find(|l| l.id == item_id) {
        l.transform = val;
        return Ok(());
    }
    if let Some(m) = tl.masks.iter_mut().find(|m| m.id == item_id) {
        m.transform = val;
        return Ok(());
    }
    if let Some(c) = tl.controllers.iter_mut().find(|c| c.id == item_id) {
        c.transform = val;
        return Ok(());
    }
    Err(SessionError::NotFound {
        what: format!("transformable item `{item_id}`"),
    })
}

pub(crate) fn recompute_timeline_derived(tl: &mut Timeline) {
    let mut end = 0i64;
    for l in &tl.layers {
        end = end.max(l.from.saturating_add(l.duration_in_frames));
    }
    for m in &tl.masks {
        end = end.max(m.from.saturating_add(m.duration_in_frames));
    }
    for c in &tl.controllers {
        end = end.max(c.from.saturating_add(c.duration_in_frames));
    }
    for a in &tl.adjustments {
        end = end.max(a.from.saturating_add(a.duration_in_frames));
    }
    for a in &tl.audio {
        end = end.max(a.from.saturating_add(a.duration_in_frames));
    }
    for c in &tl.cameras {
        end = end.max(c.from.saturating_add(c.duration_in_frames));
    }
    for l in &tl.lights {
        end = end.max(l.from.saturating_add(l.duration_in_frames));
    }
    tl.last_end = end;
    tl.windows = resolve_windows(&tl.transitions, &|id| {
        tl.layers
            .iter()
            .find(|l| l.id == id)
            .map(|l| (l.from as f64, l.duration_in_frames as f64))
            .or_else(|| {
                tl.audio
                    .iter()
                    .find(|a| a.id == id)
                    .map(|a| (a.from as f64, a.duration_in_frames as f64))
            })
    });
}
