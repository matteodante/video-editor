//! Atomic undoable Session commands for multicam workflows:
//! - `createMulticamSequence`: creates a synced multicam composition & timeline clip.
//! - `switchMulticamAngle`: records a live angle cut or refines a cut point via roll edit.
//! - `flattenMulticam`: losslessly expands every cut segment onto standard timeline tracks
//!   with frame-exact `sourceStart`/`sourceEnd` adjusted by `sync_offset_frames` and
//!   continuous audio preservation.

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::multicam::{MulticamAngle, MulticamAudioMode, MulticamSequence, MulticamSyncMethod};
use crate::project::types::{AudioItem, Track};
use crate::project::{
    AutoOrientMode, Composition, Content, EmbeddedAudio, Layer, MetadataValue, Project, Timeline,
    Transform3D,
};
use crate::time::to_rate;
use crate::timeline::position::ClipTiming;
use crate::timeline::video::VideoClip;
use std::collections::BTreeMap;

/// Snapshot restoring timeline & backing composition state for atomic multicam undo.
#[derive(Clone, Debug)]
pub(crate) struct MulticamUndoSnapshot {
    pub composition_id: Option<String>,
    pub old_timeline: Timeline,
    pub removed_compositions: Vec<(String, Option<Composition>)>,
}

/// Compact undo snapshot for `switchMulticamAngle` (restoring exact previous layer metadata).
#[derive(Clone, Debug)]
pub(crate) struct MulticamSwitchSnapshot {
    pub composition_id: Option<String>,
    pub item_id: String,
    pub old_metadata: Option<MetadataValue>,
}

fn recompute_last_end(tl: &mut Timeline) {
    let mut last = 0_i64;
    for l in &tl.layers {
        last = last.max(l.from.saturating_add(l.duration_in_frames));
    }
    for m in &tl.masks {
        last = last.max(m.from.saturating_add(m.duration_in_frames));
    }
    for c in &tl.controllers {
        last = last.max(c.from.saturating_add(c.duration_in_frames));
    }
    for a in &tl.adjustments {
        last = last.max(a.from.saturating_add(a.duration_in_frames));
    }
    for a in &tl.audio {
        last = last.max(a.from.saturating_add(a.duration_in_frames));
    }
    for c in &tl.cameras {
        last = last.max(c.from.saturating_add(c.duration_in_frames));
    }
    for l in &tl.lights {
        last = last.max(l.from.saturating_add(l.duration_in_frames));
    }
    tl.last_end = last;
}

fn has_item_id(tl: &Timeline, id: &str) -> bool {
    super::timeline::has_item_id(tl, id)
}

#[allow(clippy::too_many_arguments)]
fn build_video_layer(
    id: String,
    track_id: String,
    from: i64,
    duration_in_frames: i64,
    media_id: String,
    source_start_frames: i64,
    source_end_frames: i64,
    source_fps: Option<f64>,
    source_duration_frames: Option<i64>,
    muted: bool,
    source_size: Option<(f64, f64)>,
) -> Layer {
    let source_start = source_start_frames as f64;
    let source_end = source_end_frames as f64;
    let timing = ClipTiming {
        curve_kind: true,
        source_start: Some(source_start),
        source_end: Some(source_end),
        source_rate: source_fps.map(to_rate),
        speed: Some(1.0),
        speed_curve: None,
        remainder: None,
        reversed: false,
        duration_in_frames: Some(duration_in_frames as f64),
    };
    Layer {
        id,
        track_id,
        from,
        duration_in_frames,
        content: Content::Video {
            media_id,
            clip: VideoClip {
                timing,
                from,
                span_from: from,
                span_source_start: source_start,
                duration_in_frames: duration_in_frames as f64,
                source_fps,
                source_duration: source_duration_frames.map(|d| d as f64),
            },
            speaks: !muted,
            embedded_audio: Box::new(EmbeddedAudio {
                muted,
                has_src: false,
                volume: 0.0,
                fade_in: (0.0, 0.0, 0.0),
                fade_out: (0.0, 0.0, 0.0),
                speed: 1.0,
                is_reversed: false,
                pitch_semitones: 0.0,
                pitch_cents: 0.0,
                source_start_exact: source_start,
                source_fps,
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
        },
        source_size,
        transform: None,
        transform_3d: Transform3D::default(),
        crop: None,
        blend_mode: 0,
        effects: Vec::new(),
        layer_styles: Vec::new(),
        is_guide: false,
        collapse_transformations: false,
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
        control_overrides: BTreeMap::new(),
        linked_group_id: None,
        origin_id: None,
    }
}

fn build_audio_item(
    id: String,
    track_id: String,
    media_id: String,
    from: i64,
    duration_in_frames: i64,
    source_start_frames: i64,
    source_fps: Option<f64>,
) -> AudioItem {
    let clamped_start = source_start_frames.max(0);
    AudioItem {
        id,
        track_id,
        media_id,
        composition_id: None,
        from,
        duration_in_frames,
        source_start: clamped_start,
        source_start_exact: clamped_start as f64,
        source_fps,
        volume: 0.0,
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
    }
}

fn build_multicam_composition(
    seq: &MulticamSequence,
    fps: f64,
    width: f64,
    height: f64,
    duration_in_frames: i64,
) -> Composition {
    let mut tl = Timeline::default();
    for (idx, angle) in seq.angles.iter().enumerate() {
        let track_id = format!("{}-angle-track-{}", seq.id, idx);
        tl.tracks.push(Track {
            id: track_id.clone(),
            order: idx as f64,
            visible: idx == seq.active_angle,
            solo: false,
            muted: !angle.audio_enabled,
            volume: 0.0,
            locked: false,
            sync_locked: true,
            routing: Default::default(),
            audio_eq: None,
        });
        let source_start = angle
            .source_start_frames
            .saturating_add(angle.sync_offset_frames)
            .max(0);
        let source_end = source_start.saturating_add(duration_in_frames);
        tl.layers.push(build_video_layer(
            format!("{}-angle-{}", seq.id, idx),
            track_id,
            0,
            duration_in_frames,
            angle.media_id.clone(),
            source_start,
            source_end,
            angle.source_fps,
            angle.source_duration_frames,
            !angle.audio_enabled,
            Some((width, height)),
        ));
    }
    recompute_last_end(&mut tl);
    Composition {
        timeline: tl,
        fps,
        duration_in_frames,
        width,
        height,
        background: None,
        bus_audio_eq: None,
        controls: Vec::new(),
    }
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::CreateMulticamSequence {
            composition_id,
            sequence_id,
            item_id,
            track_id,
            name,
            from,
            duration_in_frames,
            angles,
            audio_mode,
            sync_method,
            active_angle,
            replace_item_ids,
        } => exec_create(
            project,
            composition_id,
            sequence_id,
            item_id,
            track_id,
            name,
            *from,
            *duration_in_frames,
            angles,
            *audio_mode,
            *sync_method,
            *active_angle,
            replace_item_ids,
            delta,
        ),
        Command::SwitchMulticamAngle {
            composition_id,
            item_id,
            timeline_frame,
            angle_index,
            roll_cut_index,
            audio_mode,
        } => exec_switch(
            project,
            composition_id,
            item_id,
            *timeline_frame,
            *angle_index,
            *roll_cut_index,
            *audio_mode,
            delta,
        ),
        Command::FlattenMulticam {
            composition_id,
            item_id,
            video_track_id,
            audio_track_id,
            id_prefix,
        } => exec_flatten(
            project,
            composition_id,
            item_id,
            video_track_id.as_deref(),
            audio_track_id.as_deref(),
            id_prefix.as_deref(),
            delta,
        ),
        _ => Err(SessionError::Invalid {
            reason: "unsupported multicam command".into(),
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn exec_create(
    project: &mut Project,
    composition_id: &Option<String>,
    sequence_id: &str,
    item_id: &str,
    track_id: &str,
    name: &str,
    from: i64,
    duration_in_frames: i64,
    angles: &[MulticamAngle],
    audio_mode: MulticamAudioMode,
    sync_method: MulticamSyncMethod,
    active_angle: usize,
    replace_item_ids: &[String],
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    if from < 0 || duration_in_frames <= 0 {
        return Err(SessionError::Invalid {
            reason:
                "multicam sequence requires non-negative `from` and positive `durationInFrames`"
                    .into(),
        });
    }
    let end_frame = from
        .checked_add(duration_in_frames)
        .ok_or_else(|| SessionError::Invalid {
            reason: "multicam frame range overflows i64".into(),
        })?;
    if project.compositions.contains_key(sequence_id) {
        return Err(SessionError::Invalid {
            reason: format!("composition `{sequence_id}` already exists"),
        });
    }

    let seq = MulticamSequence {
        id: sequence_id.to_owned(),
        name: if name.trim().is_empty() {
            sequence_id.to_owned()
        } else {
            name.to_owned()
        },
        angles: angles.to_vec(),
        cuts: Vec::new(),
        audio_mode,
        sync_method,
        active_angle,
    };
    seq.validate()
        .map_err(|reason| SessionError::Invalid { reason })?;

    let (comp_fps, comp_w, comp_h) = match composition_id.as_deref() {
        None => (
            project.fps,
            f64::from(project.width),
            f64::from(project.height),
        ),
        Some(cid) => {
            let c = project
                .compositions
                .get(cid)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("composition `{cid}`"),
                })?;
            (c.fps, c.width, c.height)
        }
    };

    let old_timeline = {
        let tl = timeline_mut(project, composition_id.as_deref())?;
        if !tl.tracks.iter().any(|t| t.id == track_id) {
            return Err(SessionError::NotFound {
                what: format!("track `{track_id}`"),
            });
        }
        if has_item_id(tl, item_id) && !replace_item_ids.iter().any(|r| r == item_id) {
            return Err(SessionError::Invalid {
                reason: format!("item `{item_id}` already exists"),
            });
        }
        tl.clone()
    };

    let nested = build_multicam_composition(&seq, comp_fps, comp_w, comp_h, duration_in_frames);
    project.compositions.insert(sequence_id.to_owned(), nested);

    let tl = timeline_mut(project, composition_id.as_deref())?;
    if !replace_item_ids.is_empty() {
        tl.layers
            .retain(|l| !replace_item_ids.iter().any(|id| id == &l.id));
        tl.masks
            .retain(|m| !replace_item_ids.iter().any(|id| id == &m.id));
        tl.controllers
            .retain(|c| !replace_item_ids.iter().any(|id| id == &c.id));
        tl.adjustments
            .retain(|a| !replace_item_ids.iter().any(|id| id == &a.id));
        tl.audio
            .retain(|a| !replace_item_ids.iter().any(|id| id == &a.id));
        tl.cameras
            .retain(|c| !replace_item_ids.iter().any(|id| id == &c.id));
        tl.lights
            .retain(|l| !replace_item_ids.iter().any(|id| id == &l.id));
        for id in replace_item_ids {
            tl.keyframes.remove(id);
            tl.extrusions.remove(id);
        }
        tl.transitions.retain(|t| {
            !replace_item_ids
                .iter()
                .any(|id| id == &t.left_clip_id || id == &t.right_clip_id)
        });
    }

    let mut metadata = None;
    seq.write_to_layer_metadata(&mut metadata);
    tl.layers.push(Layer {
        id: item_id.to_owned(),
        track_id: track_id.to_owned(),
        from,
        duration_in_frames,
        content: Content::Composition {
            id: sequence_id.to_owned(),
            width: comp_w,
            height: comp_h,
            source_start: 0,
            speed: 1.0,
            source_fps: Some(comp_fps),
        },
        source_size: Some((comp_w, comp_h)),
        transform: None,
        transform_3d: Transform3D::default(),
        crop: None,
        blend_mode: 0,
        effects: Vec::new(),
        layer_styles: Vec::new(),
        is_guide: false,
        collapse_transformations: false,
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
        metadata,
        track_matte: None,
        control_overrides: BTreeMap::new(),
        linked_group_id: None,
        origin_id: None,
    });
    super::timeline::recompute_timeline_derived(tl);

    delta.changes.push(ChangeKind::Composition);
    delta.changes.push(ChangeKind::Items);
    delta.affected_item_ids.push(item_id.to_owned());
    delta.affected_frame_ranges.push((from, end_frame));

    Ok(InverseOp::RestoreMulticam(Box::new(MulticamUndoSnapshot {
        composition_id: composition_id.clone(),
        old_timeline,
        removed_compositions: vec![(sequence_id.to_owned(), None)],
    })))
}

#[allow(clippy::too_many_arguments)]
fn exec_switch(
    project: &mut Project,
    composition_id: &Option<String>,
    item_id: &str,
    timeline_frame: i64,
    angle_index: Option<usize>,
    roll_cut_index: Option<usize>,
    audio_mode: Option<MulticamAudioMode>,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let tl = timeline_mut(project, composition_id.as_deref())?;
    let layer = tl
        .layers
        .iter_mut()
        .find(|l| l.id == item_id)
        .ok_or_else(|| SessionError::NotFound {
            what: format!("multicam layer `{item_id}`"),
        })?;
    let clip_from = layer.from;
    let clip_end = layer
        .from
        .checked_add(layer.duration_in_frames)
        .ok_or_else(|| SessionError::Invalid {
            reason: "multicam layer frame range overflows i64".into(),
        })?;

    let mut seq = MulticamSequence::from_layer_metadata(layer.metadata.as_ref())
        .map_err(|reason| SessionError::Invalid { reason })?
        .ok_or_else(|| SessionError::Invalid {
            reason: format!("layer `{item_id}` is not a multicam clip"),
        })?;

    let old_metadata = layer.metadata.clone();

    if let Some(mode) = audio_mode {
        seq.audio_mode = mode;
        seq.validate()
            .map_err(|reason| SessionError::Invalid { reason })?;
    }

    if let Some(cut_idx) = roll_cut_index {
        seq.roll_cut(cut_idx, timeline_frame, clip_from, clip_end)
            .map_err(|reason| SessionError::Invalid { reason })?;
    } else if let Some(target_angle) = angle_index {
        if timeline_frame < clip_from || timeline_frame >= clip_end {
            return Err(SessionError::Invalid {
                reason: format!(
                    "cut frame {timeline_frame} outside multicam clip span [{clip_from}, {clip_end})"
                ),
            });
        }
        seq.record_cut(timeline_frame, target_angle)
            .map_err(|reason| SessionError::Invalid { reason })?;
    } else if audio_mode.is_none() {
        return Err(SessionError::Invalid {
            reason: "switchMulticamAngle requires `angleIndex`, `rollCutIndex`, or `audioMode`"
                .into(),
        });
    }

    seq.write_to_layer_metadata(&mut layer.metadata);

    delta.changes.push(ChangeKind::Items);
    delta.affected_item_ids.push(item_id.to_owned());
    delta.affected_frame_ranges.push((clip_from, clip_end));

    Ok(InverseOp::RestoreMulticamSwitch(Box::new(
        MulticamSwitchSnapshot {
            composition_id: composition_id.clone(),
            item_id: item_id.to_owned(),
            old_metadata,
        },
    )))
}

fn exec_flatten(
    project: &mut Project,
    composition_id: &Option<String>,
    item_id: &str,
    video_track_id: Option<&str>,
    audio_track_id: Option<&str>,
    id_prefix: Option<&str>,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let old_timeline = {
        let tl = timeline_mut(project, composition_id.as_deref())?;
        tl.clone()
    };

    let (layer, seq, backing_comp_id) = {
        let tl = timeline_mut(project, composition_id.as_deref())?;
        let layer = tl
            .layers
            .iter()
            .find(|l| l.id == item_id)
            .ok_or_else(|| SessionError::NotFound {
                what: format!("multicam layer `{item_id}`"),
            })?
            .clone();
        let seq = MulticamSequence::from_layer_metadata(layer.metadata.as_ref())
            .map_err(|reason| SessionError::Invalid { reason })?
            .ok_or_else(|| SessionError::Invalid {
                reason: format!("layer `{item_id}` is not a multicam clip"),
            })?;
        let backing_comp_id = match &layer.content {
            Content::Composition { id, .. } => Some(id.clone()),
            _ => None,
        };
        (layer, seq, backing_comp_id)
    };

    let target_video_track = video_track_id
        .map(str::to_owned)
        .unwrap_or_else(|| layer.track_id.clone());
    let segments = seq
        .segments(layer.from, layer.duration_in_frames)
        .map_err(|reason| SessionError::Invalid { reason })?;
    let prefix = id_prefix.unwrap_or(item_id);

    let tl = timeline_mut(project, composition_id.as_deref())?;
    if !tl.tracks.iter().any(|t| t.id == target_video_track) {
        return Err(SessionError::NotFound {
            what: format!("video track `{target_video_track}`"),
        });
    }
    if let Some(atid) = audio_track_id
        && !tl.tracks.iter().any(|t| t.id == atid)
    {
        return Err(SessionError::NotFound {
            what: format!("audio track `{atid}`"),
        });
    }

    // Validate all generated flattened item IDs before mutating the timeline.
    let mut planned_ids = Vec::with_capacity(segments.len() * 2 + 1);
    for (idx, seg) in segments.iter().enumerate() {
        planned_ids.push(format!("{prefix}-flat-v{idx}"));
        if matches!(seq.audio_mode, MulticamAudioMode::FollowVideo)
            && audio_track_id.is_some()
            && seq.angles[seg.angle_index].audio_enabled
        {
            planned_ids.push(format!("{prefix}-flat-a{idx}"));
        }
    }
    if let MulticamAudioMode::LockedAngle { angle_index } = seq.audio_mode
        && seq.angles[angle_index].audio_enabled
    {
        planned_ids.push(format!("{prefix}-flat-a-locked"));
    }
    for cand in &planned_ids {
        if cand != item_id && has_item_id(tl, cand) {
            return Err(SessionError::Invalid {
                reason: format!("flattened item id `{cand}` collides with an existing item"),
            });
        }
    }

    // Remove the multicam composition layer itself and its associated keyframes/transitions/extrusions.
    tl.layers.retain(|l| l.id != item_id);
    tl.keyframes.remove(item_id);
    tl.extrusions.remove(item_id);
    tl.transitions
        .retain(|t| t.left_clip_id != item_id && t.right_clip_id != item_id);

    let mut created_ids = Vec::with_capacity(segments.len() + 1);
    let separate_audio = audio_track_id.is_some();

    match seq.audio_mode {
        MulticamAudioMode::FollowVideo => {
            for (idx, seg) in segments.iter().enumerate() {
                let angle = &seq.angles[seg.angle_index];
                let seg_id = format!("{prefix}-flat-v{idx}");
                let mute_embedded = separate_audio || !angle.audio_enabled;
                tl.layers.push(build_video_layer(
                    seg_id.clone(),
                    target_video_track.clone(),
                    seg.from,
                    seg.duration_in_frames,
                    angle.media_id.clone(),
                    seg.source_start_frames,
                    seg.source_end_frames,
                    angle.source_fps,
                    angle.source_duration_frames,
                    mute_embedded,
                    layer.source_size,
                ));
                created_ids.push(seg_id);

                if let Some(atid) = audio_track_id
                    && angle.audio_enabled
                {
                    let aud_id = format!("{prefix}-flat-a{idx}");
                    tl.audio.push(build_audio_item(
                        aud_id.clone(),
                        atid.to_owned(),
                        angle.media_id.clone(),
                        seg.from,
                        seg.duration_in_frames,
                        seg.source_start_frames,
                        angle.source_fps,
                    ));
                    created_ids.push(aud_id);
                }
            }
        }
        MulticamAudioMode::LockedAngle { angle_index } => {
            // All flattened video segments have embedded audio muted; a single continuous
            // AudioItem carries uninterrupted sound from the locked master camera angle.
            for (idx, seg) in segments.iter().enumerate() {
                let angle = &seq.angles[seg.angle_index];
                let seg_id = format!("{prefix}-flat-v{idx}");
                tl.layers.push(build_video_layer(
                    seg_id.clone(),
                    target_video_track.clone(),
                    seg.from,
                    seg.duration_in_frames,
                    angle.media_id.clone(),
                    seg.source_start_frames,
                    seg.source_end_frames,
                    angle.source_fps,
                    angle.source_duration_frames,
                    true,
                    layer.source_size,
                ));
                created_ids.push(seg_id);
            }

            let locked = &seq.angles[angle_index];
            if locked.audio_enabled {
                let resolved_audio_track = match audio_track_id {
                    Some(atid) => atid.to_owned(),
                    None => {
                        let auto_track_id = format!("{prefix}-flat-audio");
                        if !tl.tracks.iter().any(|t| t.id == auto_track_id) {
                            let next_order =
                                tl.tracks.iter().map(|t| t.order).fold(0.0_f64, f64::max) + 1.0;
                            tl.tracks.push(Track {
                                id: auto_track_id.clone(),
                                order: next_order,
                                visible: true,
                                solo: false,
                                muted: false,
                                volume: 0.0,
                                locked: false,
                                sync_locked: true,
                                routing: Default::default(),
                                audio_eq: None,
                            });
                            delta.changes.push(ChangeKind::Tracks);
                        }
                        auto_track_id
                    }
                };
                let aud_id = format!("{prefix}-flat-a-locked");
                let locked_source_start = locked
                    .source_start_frames
                    .saturating_add(locked.sync_offset_frames)
                    .max(0);
                tl.audio.push(build_audio_item(
                    aud_id.clone(),
                    resolved_audio_track,
                    locked.media_id.clone(),
                    layer.from,
                    layer.duration_in_frames,
                    locked_source_start,
                    locked.source_fps,
                ));
                created_ids.push(aud_id);
            }
        }
    }
    super::timeline::recompute_timeline_derived(tl);

    // Drop the backing multicam composition if no remaining layer references it.
    let mut removed_compositions = Vec::new();
    if let Some(cid) = backing_comp_id {
        let refs_comp = |tl: &Timeline| {
            tl.layers
                .iter()
                .any(|l| matches!(&l.content, Content::Composition { id, .. } if id == &cid))
                || tl
                    .audio
                    .iter()
                    .any(|a| a.composition_id.as_deref() == Some(cid.as_str()))
        };
        let still_referenced = refs_comp(&project.timeline)
            || project
                .compositions
                .iter()
                .any(|(other_id, c)| other_id != &cid && refs_comp(&c.timeline));
        if !still_referenced && let Some(comp) = project.compositions.remove(&cid) {
            removed_compositions.push((cid, Some(comp)));
            delta.changes.push(ChangeKind::Composition);
        }
    }

    delta.changes.push(ChangeKind::Items);
    delta.affected_item_ids.push(item_id.to_owned());
    delta.affected_item_ids.extend(created_ids);
    delta.affected_frame_ranges.push((
        layer.from,
        layer.from.saturating_add(layer.duration_in_frames),
    ));

    Ok(InverseOp::RestoreMulticam(Box::new(MulticamUndoSnapshot {
        composition_id: composition_id.clone(),
        old_timeline,
        removed_compositions,
    })))
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    match inv {
        InverseOp::RestoreMulticam(snap) => {
            let tl = timeline_mut(project, snap.composition_id.as_deref())?;
            *tl = snap.old_timeline.clone();
            let mut changes = vec![ChangeKind::Items, ChangeKind::Tracks];
            if !snap.removed_compositions.is_empty() {
                changes.push(ChangeKind::Composition);
            }
            for (cid, maybe_comp) in &snap.removed_compositions {
                match maybe_comp {
                    Some(comp) => {
                        project.compositions.insert(cid.clone(), comp.clone());
                    }
                    None => {
                        project.compositions.remove(cid);
                    }
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: format!("undo:{delta_command}"),
                composition_id: snap.composition_id.clone(),
                changes,
                affected_item_ids: Vec::new(),
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        InverseOp::RestoreMulticamSwitch(snap) => {
            let tl = timeline_mut(project, snap.composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == snap.item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("multicam layer `{}`", snap.item_id),
                })?;
            layer.metadata = snap.old_metadata.clone();
            Ok(SessionDelta {
                revision: 0,
                command: format!("undo:{delta_command}"),
                composition_id: snap.composition_id.clone(),
                changes: vec![ChangeKind::Items],
                affected_item_ids: vec![snap.item_id.clone()],
                affected_frame_ranges: vec![(
                    layer.from,
                    layer.from.saturating_add(layer.duration_in_frames),
                )],
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported multicam inverse op".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::normalize_command_json;
    use crate::project::SCHEMA_VERSION;
    use crate::session::Session;

    fn base_project_json() -> String {
        format!(
            r##"{{
              "schemaVersion": "{SCHEMA_VERSION}",
              "id": "proj-mc",
              "name": "Multicam Test",
              "metadata": {{ "width": 1920, "height": 1080, "fps": 59.94, "backgroundColor": "#000000" }},
              "media": {{
                "cam-1": "/media/cam1.mp4",
                "cam-2": "/media/cam2.mp4",
                "cam-3": "/media/cam3.mp4",
                "cam-4": "/media/cam4.mp4"
              }},
              "timeline": {{
                "tracks": [
                  {{ "id": "v1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }},
                  {{ "id": "a1", "name": "A1", "kind": "audio", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": [] }}
                ],
                "items": [],
                "transitions": [],
                "keyframes": [],
                "compositions": []
              }}
            }}"##
        )
    }

    fn four_angles() -> Vec<MulticamAngle> {
        vec![
            MulticamAngle {
                angle_index: 0,
                label: "Cam 1".into(),
                media_id: "cam-1".into(),
                sync_offset_frames: 0,
                source_start_frames: 0,
                source_duration_frames: Some(3600),
                source_fps: Some(59.94),
                audio_enabled: true,
                confidence: Some(1.0),
            },
            MulticamAngle {
                angle_index: 1,
                label: "Cam 2".into(),
                media_id: "cam-2".into(),
                sync_offset_frames: 47,
                source_start_frames: 0,
                source_duration_frames: Some(3600),
                source_fps: Some(59.94),
                audio_enabled: true,
                confidence: Some(0.99),
            },
            MulticamAngle {
                angle_index: 2,
                label: "Cam 3".into(),
                media_id: "cam-3".into(),
                sync_offset_frames: -83,
                source_start_frames: 100,
                source_duration_frames: Some(3600),
                source_fps: Some(59.94),
                audio_enabled: true,
                confidence: Some(0.97),
            },
            MulticamAngle {
                angle_index: 3,
                label: "Cam 4".into(),
                media_id: "cam-4".into(),
                sync_offset_frames: 211,
                source_start_frames: 0,
                source_duration_frames: Some(3600),
                source_fps: Some(59.94),
                audio_enabled: false,
                confidence: Some(0.96),
            },
        ]
    }

    #[test]
    fn multicam_create_cut_roll_flatten_and_byte_exact_undo_redo() {
        let mut session = Session::from_json(&base_project_json(), 1).expect("open session");

        // Verify all 3 commands are registered in COMMAND_CATALOG.
        let names: Vec<&str> = Session::catalog().iter().map(|m| m.name).collect();
        assert!(names.contains(&"createMulticamSequence"));
        assert!(names.contains(&"switchMulticamAngle"));
        assert!(names.contains(&"flattenMulticam"));

        session
            .apply(
                Command::CreateMulticamSequence {
                    composition_id: None,
                    sequence_id: "mc-seq-1".into(),
                    item_id: "mc-clip-1".into(),
                    track_id: "v1".into(),
                    name: "Live Shoot".into(),
                    from: 10,
                    duration_in_frames: 600,
                    angles: four_angles(),
                    audio_mode: MulticamAudioMode::LockedAngle { angle_index: 0 },
                    sync_method: MulticamSyncMethod::Audio,
                    active_angle: 0,
                    replace_item_ids: Vec::new(),
                },
                None,
            )
            .expect("create multicam");

        assert!(session.project().compositions.contains_key("mc-seq-1"));
        assert_eq!(session.project().timeline.layers.len(), 1);

        // Record cuts out of order + coalesce duplicate frame.
        session
            .apply(
                Command::SwitchMulticamAngle {
                    composition_id: None,
                    item_id: "mc-clip-1".into(),
                    timeline_frame: 310,
                    angle_index: Some(2),
                    roll_cut_index: None,
                    audio_mode: None,
                },
                None,
            )
            .expect("cut 310 -> 2");
        session
            .apply(
                Command::SwitchMulticamAngle {
                    composition_id: None,
                    item_id: "mc-clip-1".into(),
                    timeline_frame: 110,
                    angle_index: Some(1),
                    roll_cut_index: None,
                    audio_mode: None,
                },
                None,
            )
            .expect("cut 110 -> 1");
        session
            .apply(
                Command::SwitchMulticamAngle {
                    composition_id: None,
                    item_id: "mc-clip-1".into(),
                    timeline_frame: 110,
                    angle_index: Some(3),
                    roll_cut_index: None,
                    audio_mode: None,
                },
                None,
            )
            .expect("coalesce 110 -> 3");
        session
            .apply(
                Command::SwitchMulticamAngle {
                    composition_id: None,
                    item_id: "mc-clip-1".into(),
                    timeline_frame: 460,
                    angle_index: Some(1),
                    roll_cut_index: None,
                    audio_mode: None,
                },
                None,
            )
            .expect("cut 460 -> 1");

        // Roll edit first cut from 110 -> 130.
        session
            .apply(
                Command::SwitchMulticamAngle {
                    composition_id: None,
                    item_id: "mc-clip-1".into(),
                    timeline_frame: 130,
                    angle_index: None,
                    roll_cut_index: Some(0),
                    audio_mode: None,
                },
                None,
            )
            .expect("roll cut 0 -> 130");

        let pre_flatten_json = session.to_json().expect("json before flatten");
        let pre_flatten_project = session.project().clone();

        // Flatten to tracks with continuous locked audio on track a1.
        session
            .apply(
                Command::FlattenMulticam {
                    composition_id: None,
                    item_id: "mc-clip-1".into(),
                    video_track_id: Some("v1".into()),
                    audio_track_id: Some("a1".into()),
                    id_prefix: Some("shoot".into()),
                },
                None,
            )
            .expect("flatten multicam");

        // Expect 4 video segments: [10,130) cam-1, [130,310) cam-4, [310,460) cam-3, [460,610) cam-2
        assert_eq!(session.project().timeline.layers.len(), 4);
        assert_eq!(session.project().timeline.audio.len(), 1);
        assert!(!session.project().compositions.contains_key("mc-seq-1"));

        let expected = [
            ("cam-1", 10_i64, 120_i64, 0.0_f64, 120.0_f64),
            ("cam-4", 130, 180, 120.0 + 211.0, 300.0 + 211.0),
            (
                "cam-3",
                310,
                150,
                100.0 + 300.0 - 83.0,
                100.0 + 450.0 - 83.0,
            ),
            ("cam-2", 460, 150, 450.0 + 47.0, 600.0 + 47.0),
        ];
        for (layer, (media_id, from, dur, src_start, src_end)) in
            session.project().timeline.layers.iter().zip(expected)
        {
            assert_eq!(layer.from, from);
            assert_eq!(layer.duration_in_frames, dur);
            match &layer.content {
                Content::Video {
                    media_id: m,
                    clip,
                    embedded_audio,
                    ..
                } => {
                    assert_eq!(m, media_id);
                    assert_eq!(clip.timing.source_start, Some(src_start));
                    assert_eq!(clip.timing.source_end, Some(src_end));
                    assert!(
                        embedded_audio.muted,
                        "locked audio mutes embedded clip audio"
                    );
                }
                other => panic!("expected video layer, got {other:?}"),
            }
        }

        // Continuous locked audio spans the entire multicam clip.
        let aud = &session.project().timeline.audio[0];
        assert_eq!(aud.track_id, "a1");
        assert_eq!(aud.media_id, "cam-1");
        assert_eq!(aud.from, 10);
        assert_eq!(aud.duration_in_frames, 600);
        assert_eq!(aud.source_start, 0);

        let flattened_json = session.to_json().expect("json after flatten");

        // Undo flatten -> restores original multicam clip & composition byte-for-byte.
        session.undo(None).expect("undo flatten");
        assert_eq!(session.project(), &pre_flatten_project);
        assert_eq!(
            session.to_json().expect("json after undo"),
            pre_flatten_json
        );

        // Redo flatten -> reproduces flattened timeline byte-for-byte.
        session.redo(None).expect("redo flatten");
        assert_eq!(session.to_json().expect("json after redo"), flattened_json);
    }

    #[test]
    fn follow_video_flatten_preserves_per_angle_audio_enable_state() {
        let mut session = Session::from_json(&base_project_json(), 1).expect("open session");
        session
            .apply(
                Command::CreateMulticamSequence {
                    composition_id: None,
                    sequence_id: "mc-fv".into(),
                    item_id: "mc-fv-clip".into(),
                    track_id: "v1".into(),
                    name: "Follow Video".into(),
                    from: 0,
                    duration_in_frames: 300,
                    angles: four_angles(),
                    audio_mode: MulticamAudioMode::FollowVideo,
                    sync_method: MulticamSyncMethod::Timecode,
                    active_angle: 0,
                    replace_item_ids: Vec::new(),
                },
                None,
            )
            .expect("create");
        session
            .apply(
                Command::SwitchMulticamAngle {
                    composition_id: None,
                    item_id: "mc-fv-clip".into(),
                    timeline_frame: 150,
                    angle_index: Some(3), // audio_enabled == false
                    roll_cut_index: None,
                    audio_mode: None,
                },
                None,
            )
            .expect("cut");
        session
            .apply(
                Command::FlattenMulticam {
                    composition_id: None,
                    item_id: "mc-fv-clip".into(),
                    video_track_id: None,
                    audio_track_id: None,
                    id_prefix: None,
                },
                None,
            )
            .expect("flatten");

        assert_eq!(session.project().timeline.layers.len(), 2);
        match &session.project().timeline.layers[0].content {
            Content::Video { embedded_audio, .. } => assert!(!embedded_audio.muted),
            other => panic!("expected video, got {other:?}"),
        }
        match &session.project().timeline.layers[1].content {
            Content::Video { embedded_audio, .. } => assert!(embedded_audio.muted),
            other => panic!("expected video, got {other:?}"),
        }
    }

    #[test]
    fn camel_case_command_json_normalizes_for_all_multicam_commands() {
        let create_val = normalize_command_json(serde_json::json!({
            "op": "createMulticamSequence",
            "sequenceId": "mc-1",
            "itemId": "item-1",
            "trackId": "v1",
            "name": "Shoot",
            "from": 0,
            "durationInFrames": 120,
            "angles": four_angles(),
            "activeAngle": 0
        }));
        let cmd: Command = serde_json::from_value(create_val).expect("parse create");
        assert_eq!(cmd.catalog_name(), "createMulticamSequence");

        let switch_val = normalize_command_json(serde_json::json!({
            "op": "switchMulticamAngle",
            "itemId": "item-1",
            "timelineFrame": 45,
            "angleIndex": 2
        }));
        let cmd: Command = serde_json::from_value(switch_val).expect("parse switch");
        assert_eq!(cmd.catalog_name(), "switchMulticamAngle");

        let flatten_val = normalize_command_json(serde_json::json!({
            "op": "flattenMulticam",
            "itemId": "item-1",
            "videoTrackId": "v1",
            "audioTrackId": "a1",
            "idPrefix": "flat"
        }));
        let cmd: Command = serde_json::from_value(flatten_val).expect("parse flatten");
        assert_eq!(cmd.catalog_name(), "flattenMulticam");
    }
}
