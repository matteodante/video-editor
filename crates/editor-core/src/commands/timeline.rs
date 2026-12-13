use super::{
    ChangeKind, Command, InverseOp, NewLayerKind, NewLayerSpec, NewTransitionSpec,
    RemovedItemSnapshot, SessionDelta, SessionError, TrackSnapshot, TransformPatch,
    TransitionPropertySpec, timeline_mut,
};
use crate::keyframes::ItemKeyframes;
use crate::project::types::{AudioItem, Track};
use crate::project::{
    AutoOrientMode, Content, EmbeddedAudio, Layer, MotionBlurSpec, Project, Timeline, Transform3D,
};
use crate::text::{HAlign, Span, TextStyle, VAlign};
use crate::time::to_rate;
use crate::timeline::motion_blur::SmoothSlowMotion;
use crate::timeline::position::ClipTiming;
use crate::timeline::video::VideoClip;
use crate::transforms::{CropSettings, TransformProperties};
use crate::transitions::{
    Property as TransitionProperty, Timing, Transition, is_supported_transition, resolve_windows,
};
use std::collections::BTreeMap;

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let project_fps = project.fps;
    match cmd {
        Command::AddTrack {
            composition_id,
            id,
            order,
            visible,
            solo,
            muted,
            volume,
        } => {
            if !order.is_finite() || !volume.is_finite() {
                return Err(SessionError::Invalid {
                    reason: "track order and volume must be finite".into(),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if tl.tracks.iter().any(|t| t.id == *id) {
                return Err(SessionError::Invalid {
                    reason: format!("track `{id}` already exists"),
                });
            }
            tl.tracks.push(Track {
                id: id.clone(),
                order: *order,
                visible: *visible,
                solo: *solo,
                muted: *muted,
                volume: *volume,
                locked: false,
                sync_locked: true,
                routing: Default::default(),
                audio_eq: None,
            });
            delta.changes.push(ChangeKind::Tracks);
            delta.affected_item_ids.push(id.clone());
            Ok(InverseOp::RemoveTrack {
                composition_id: composition_id.clone(),
                id: id.clone(),
            })
        }
        Command::RemoveTrack { composition_id, id } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let in_use = tl.layers.iter().any(|l| l.track_id == *id)
                || tl.masks.iter().any(|m| m.track_id == *id)
                || tl.controllers.iter().any(|c| c.track_id == *id)
                || tl.adjustments.iter().any(|a| a.track_id == *id)
                || tl.audio.iter().any(|a| a.track_id == *id);
            if in_use {
                return Err(SessionError::Invalid {
                    reason: format!("track `{id}` still contains items"),
                });
            }
            let index = tl.tracks.iter().position(|t| t.id == *id).ok_or_else(|| {
                SessionError::NotFound {
                    what: format!("track `{id}`"),
                }
            })?;
            let removed = tl.tracks.remove(index);
            delta.changes.push(ChangeKind::Tracks);
            delta.affected_item_ids.push(id.clone());
            Ok(InverseOp::RestoreTrack {
                composition_id: composition_id.clone(),
                index,
                track: TrackSnapshot {
                    id: removed.id,
                    order: removed.order,
                    visible: removed.visible,
                    solo: removed.solo,
                    muted: removed.muted,
                    volume: removed.volume,
                    locked: removed.locked,
                    sync_locked: removed.sync_locked,
                    routing: removed.routing,
                    audio_eq: removed.audio_eq,
                },
            })
        }
        Command::UpdateTrack {
            composition_id,
            id,
            order,
            visible,
            solo,
            muted,
            volume,
            locked,
            sync_locked,
        } => {
            if let Some(o) = order
                && !o.is_finite()
            {
                return Err(SessionError::Invalid {
                    reason: "track order must be finite".into(),
                });
            }
            if let Some(vol) = volume
                && !vol.is_finite()
            {
                return Err(SessionError::Invalid {
                    reason: "track volume must be finite".into(),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let tr = tl.tracks.iter_mut().find(|t| t.id == *id).ok_or_else(|| {
                SessionError::NotFound {
                    what: format!("track `{id}`"),
                }
            })?;
            let old = TrackSnapshot {
                id: tr.id.clone(),
                order: tr.order,
                visible: tr.visible,
                solo: tr.solo,
                muted: tr.muted,
                volume: tr.volume,
                locked: tr.locked,
                sync_locked: tr.sync_locked,
                routing: tr.routing.clone(),
                audio_eq: tr.audio_eq.clone(),
            };
            if let Some(o) = order {
                tr.order = *o;
            }
            if let Some(v) = visible {
                tr.visible = *v;
            }
            if let Some(s) = solo {
                tr.solo = *s;
            }
            if let Some(m) = muted {
                tr.muted = *m;
            }
            if let Some(vol) = volume {
                tr.volume = *vol;
            }
            if let Some(l) = locked {
                tr.locked = *l;
            }
            if let Some(sl) = sync_locked {
                tr.sync_locked = *sl;
            }
            delta.changes.push(ChangeKind::Tracks);
            delta.affected_item_ids.push(id.clone());
            Ok(InverseOp::RestoreTrackProps {
                composition_id: composition_id.clone(),
                track: old,
            })
        }
        Command::AddLayer {
            composition_id,
            spec,
        } => {
            if spec.duration_in_frames <= 0 || spec.from < 0 {
                return Err(SessionError::Invalid {
                    reason: "item requires non-negative `from` and positive `durationInFrames`"
                        .into(),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if !tl.tracks.iter().any(|t| t.id == spec.track_id) {
                return Err(SessionError::NotFound {
                    what: format!("track `{}`", spec.track_id),
                });
            }
            if has_item_id(tl, &spec.id) {
                return Err(SessionError::Invalid {
                    reason: format!("item `{}` already exists", spec.id),
                });
            }
            let end_frame = spec
                .from
                .checked_add(spec.duration_in_frames)
                .ok_or_else(|| SessionError::Invalid {
                    reason: "item frame range overflows i64".into(),
                })?;
            insert_new_layer(tl, spec)?;
            recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(spec.id.clone());
            delta.affected_frame_ranges.push((spec.from, end_frame));
            Ok(InverseOp::RemoveAddedLayer {
                composition_id: composition_id.clone(),
                item_id: spec.id.clone(),
            })
        }
        Command::RemoveItem {
            composition_id,
            item_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let (removed, old_kf, old_trans, span) = remove_item_with_attachments(tl, item_id)?;
            recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            delta.affected_frame_ranges.push(span);
            Ok(InverseOp::RestoreRemovedItem {
                composition_id: composition_id.clone(),
                item: removed,
                keyframes: old_kf,
                transitions: old_trans,
            })
        }
        Command::MoveItem {
            composition_id,
            item_id,
            new_from,
            new_track_id,
        } => {
            if *new_from < 0 {
                return Err(SessionError::Invalid {
                    reason: "new_from must be >= 0".into(),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if let Some(tid) = new_track_id
                && !tl.tracks.iter().any(|t| t.id == *tid)
            {
                return Err(SessionError::NotFound {
                    what: format!("track `{tid}`"),
                });
            }
            let (old_from, old_track_id, dur) = set_item_pos(tl, item_id, *new_from, new_track_id)?;
            recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            delta
                .affected_frame_ranges
                .push((old_from.min(*new_from), old_from.max(*new_from) + dur));
            Ok(InverseOp::RestoreMove {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_from,
                old_track_id,
            })
        }
        Command::TrimItem {
            composition_id,
            item_id,
            new_from,
            new_duration,
            source_start_delta,
        } => {
            if *new_from < 0 || *new_duration <= 0 || !source_start_delta.is_finite() {
                return Err(SessionError::Invalid {
                    reason: "trim requires new_from >= 0 and new_duration > 0".into(),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let (old_from, old_duration, old_source_start, old_audio_source_start) =
                trim_item(tl, item_id, *new_from, *new_duration, *source_start_delta)?;
            recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            delta.affected_frame_ranges.push((
                old_from.min(*new_from),
                (old_from + old_duration).max(*new_from + *new_duration),
            ));
            Ok(InverseOp::RestoreTrim {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_from,
                old_duration,
                old_source_start,
                old_audio_source_start,
            })
        }
        Command::SplitClip {
            composition_id,
            item_id,
            split_frame,
            new_item_id,
        } => {
            let effective_fps = match composition_id.as_deref() {
                Some(cid) => project
                    .compositions
                    .get(cid)
                    .map(|c| c.fps)
                    .unwrap_or(project_fps),
                None => project_fps,
            };
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if has_item_id(tl, new_item_id) {
                return Err(SessionError::Invalid {
                    reason: format!("item `{new_item_id}` already exists"),
                });
            }
            let split_restore = split_item(tl, item_id, *split_frame, new_item_id, effective_fps)?;
            if let Some(mut keys) = tl.keyframes.get(item_id).cloned() {
                let shift = (*split_frame - split_restore.full_span.0) as f64;
                for lane in &mut keys.lanes {
                    for key in &mut lane.keyframes {
                        key.frame -= shift;
                    }
                }
                tl.keyframes.insert(new_item_id.clone(), keys);
                delta.changes.push(ChangeKind::Keyframes);
            }
            let mut retargeted_transition_ids = Vec::new();
            for t in &mut tl.transitions {
                if t.left_clip_id == *item_id {
                    t.left_clip_id = new_item_id.clone();
                    retargeted_transition_ids.push(t.id.clone());
                }
            }
            if !retargeted_transition_ids.is_empty() {
                delta.changes.push(ChangeKind::Transitions);
            }
            recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            delta.affected_item_ids.push(new_item_id.clone());
            delta
                .split_origins
                .push((item_id.clone(), new_item_id.clone()));
            delta.affected_frame_ranges.push(split_restore.full_span);
            Ok(InverseOp::RestoreSplit {
                composition_id: composition_id.clone(),
                left_item_id: item_id.clone(),
                right_item_id: new_item_id.clone(),
                old_duration: split_restore.old_duration,
                old_clip: split_restore.old_clip,
                old_audio_speed: split_restore.old_audio_speed,
                old_embedded_audio_source_start: split_restore.old_embedded_audio_source_start,
                old_origin_id: split_restore.old_origin_id,
                retargeted_transition_ids,
            })
        }
        Command::RippleDelete {
            composition_id,
            item_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let track_id = item_track_and_span(tl, item_id)?;
            let deleted_from = track_id.1;
            let shift_amount = track_id.2;
            let track_str = track_id.0;
            let (deleted_item, deleted_keyframes, deleted_transitions, _) =
                remove_item_with_attachments(tl, item_id)?;
            let shifted_ids = shift_track_items_after(tl, &track_str, deleted_from, -shift_amount);
            recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            for (id, _) in &shifted_ids {
                delta.affected_item_ids.push(id.clone());
            }
            delta
                .affected_frame_ranges
                .push((deleted_from, tl.last_end.max(deleted_from + shift_amount)));
            Ok(InverseOp::RestoreRippleDelete {
                composition_id: composition_id.clone(),
                deleted_item,
                deleted_keyframes,
                deleted_transitions,
                shifted_ids,
            })
        }
        Command::SetTransform {
            composition_id,
            item_id,
            transform,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_transform = patch_transform(tl, item_id, transform)?;
            delta.changes.push(ChangeKind::Transforms);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreTransform {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_transform,
            })
        }
        Command::SetCrop {
            composition_id,
            item_id,
            crop,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let old_crop = layer.crop;
            layer.crop = crop.as_ref().map(|c| CropSettings {
                left: c.left,
                right: c.right,
                top: c.top,
                bottom: c.bottom,
                softness: c.softness,
                refit: c.refit,
            });
            delta.changes.push(ChangeKind::Transforms);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreCrop {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_crop,
            })
        }
        Command::SetGuide {
            composition_id,
            item_id,
            is_guide,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let old_guide = layer.is_guide;
            layer.is_guide = *is_guide;
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreGuide {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_guide,
            })
        }
        Command::SetBlendMode {
            composition_id,
            item_id,
            blend_mode,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let old_blend = layer.blend_mode;
            layer.blend_mode = *blend_mode;
            delta.changes.push(ChangeKind::Transforms);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreBlendMode {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_blend,
            })
        }
        Command::SetMotionBlur {
            composition_id,
            item_id,
            motion_blur,
        } => {
            let parsed = match motion_blur {
                None => None,
                Some(patch) => {
                    if !patch.shutter_degrees.is_finite()
                        || !(0.0..=360.0).contains(&patch.shutter_degrees)
                    {
                        return Err(SessionError::Invalid {
                            reason: format!(
                                "motionBlur.shutterDegrees must be in 0..=360, got {}",
                                patch.shutter_degrees
                            ),
                        });
                    }
                    let smooth_slow_motion = match patch.smooth_slow_motion.as_deref() {
                        None => None,
                        Some("blend") => Some(SmoothSlowMotion::Blend),
                        Some("optical-flow") => Some(SmoothSlowMotion::OpticalFlow),
                        Some(other) => {
                            return Err(SessionError::Invalid {
                                reason: format!("unknown motionBlur.smoothSlowMotion `{other}`"),
                            });
                        }
                    };
                    let high_detail = match patch.flow_detail.as_deref() {
                        None | Some("normal") => false,
                        Some("high") => true,
                        Some(other) => {
                            return Err(SessionError::Invalid {
                                reason: format!(
                                    "motionBlur.flowDetail must be normal or high, got `{other}`"
                                ),
                            });
                        }
                    };
                    let nearest_edges = match patch.flow_edges.as_deref() {
                        None | Some("mix") => false,
                        Some("nearest") => true,
                        Some(other) => {
                            return Err(SessionError::Invalid {
                                reason: format!(
                                    "motionBlur.flowEdges must be mix or nearest, got `{other}`"
                                ),
                            });
                        }
                    };
                    Some(MotionBlurSpec {
                        shutter_degrees: patch.shutter_degrees,
                        smooth_slow_motion,
                        high_detail,
                        nearest_edges,
                    })
                }
            };
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let Content::Video {
                motion_blur: slot, ..
            } = &mut layer.content
            else {
                return Err(SessionError::Invalid {
                    reason: format!("layer `{item_id}` is not a video clip"),
                });
            };
            let old_motion_blur = *slot;
            *slot = parsed;
            delta.changes.push(ChangeKind::Effects);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreMotionBlur {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_motion_blur,
            })
        }
        Command::AddTransition {
            composition_id,
            transition,
        } => {
            let parsed = build_transition(transition)?;
            if parsed.id.trim().is_empty() {
                return Err(SessionError::Invalid {
                    reason: "transition `id` must be non-empty".into(),
                });
            }
            if parsed.left_clip_id.trim().is_empty() || parsed.right_clip_id.trim().is_empty() {
                return Err(SessionError::Invalid {
                    reason: "transition `leftClipId` and `rightClipId` must be non-empty".into(),
                });
            }
            if parsed.left_clip_id == parsed.right_clip_id {
                return Err(SessionError::Invalid {
                    reason: format!(
                        "transition `{}` cannot connect clip `{}` to itself",
                        parsed.id, parsed.left_clip_id
                    ),
                });
            }
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if tl.transitions.iter().any(|t| t.id == parsed.id) {
                return Err(SessionError::Invalid {
                    reason: format!("transition `{}` already exists", parsed.id),
                });
            }
            if !tl.tracks.iter().any(|t| t.id == parsed.track_id) {
                return Err(SessionError::NotFound {
                    what: format!("track `{}`", parsed.track_id),
                });
            }
            let clip_track = |clip_id: &str| -> Option<&str> {
                tl.layers
                    .iter()
                    .find(|l| l.id == clip_id)
                    .map(|l| l.track_id.as_str())
                    .or_else(|| {
                        tl.audio
                            .iter()
                            .find(|a| a.id == clip_id)
                            .map(|a| a.track_id.as_str())
                    })
            };
            let left_track =
                clip_track(&parsed.left_clip_id).ok_or_else(|| SessionError::NotFound {
                    what: format!("left clip `{}`", parsed.left_clip_id),
                })?;
            let right_track =
                clip_track(&parsed.right_clip_id).ok_or_else(|| SessionError::NotFound {
                    what: format!("right clip `{}`", parsed.right_clip_id),
                })?;
            if left_track != parsed.track_id || right_track != parsed.track_id {
                return Err(SessionError::Invalid {
                    reason: format!(
                        "transition `{}` track `{}` does not match clips `{}` (`{left_track}`) and `{}` (`{right_track}`)",
                        parsed.id, parsed.track_id, parsed.left_clip_id, parsed.right_clip_id
                    ),
                });
            }
            let tid = parsed.id.clone();
            tl.transitions.push(parsed);
            recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Transitions);
            delta.affected_item_ids.push(tid.clone());
            Ok(InverseOp::RemoveTransition {
                composition_id: composition_id.clone(),
                transition_id: tid,
            })
        }
        Command::RemoveTransition {
            composition_id,
            transition_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let index = tl
                .transitions
                .iter()
                .position(|t| t.id == *transition_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("transition `{transition_id}`"),
                })?;
            let removed = tl.transitions.remove(index);
            recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Transitions);
            delta.affected_item_ids.push(transition_id.clone());
            Ok(InverseOp::RestoreTransition {
                composition_id: composition_id.clone(),
                index,
                transition: removed,
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported timeline command".into(),
        }),
    }
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    match inv {
        InverseOp::RemoveTrack { composition_id, id } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            tl.tracks.retain(|t| t.id != *id);
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Tracks,
                vec![id.clone()],
            ))
        }
        InverseOp::RestoreTrack {
            composition_id,
            index,
            track,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let pos = (*index).min(tl.tracks.len());
            tl.tracks.insert(
                pos,
                Track {
                    id: track.id.clone(),
                    order: track.order,
                    visible: track.visible,
                    solo: track.solo,
                    muted: track.muted,
                    volume: track.volume,
                    locked: track.locked,
                    sync_locked: track.sync_locked,
                    routing: track.routing.clone(),
                    audio_eq: track.audio_eq.clone(),
                },
            );
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Tracks,
                vec![track.id.clone()],
            ))
        }
        InverseOp::RestoreTrackProps {
            composition_id,
            track,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let t = tl
                .tracks
                .iter_mut()
                .find(|t| t.id == track.id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("track `{}`", track.id),
                })?;
            t.order = track.order;
            t.visible = track.visible;
            t.solo = track.solo;
            t.muted = track.muted;
            t.volume = track.volume;
            t.locked = track.locked;
            t.sync_locked = track.sync_locked;
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Tracks,
                vec![track.id.clone()],
            ))
        }
        InverseOp::RemoveAddedLayer {
            composition_id,
            item_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            tl.layers.retain(|l| l.id != *item_id);
            tl.masks.retain(|m| m.id != *item_id);
            tl.controllers.retain(|c| c.id != *item_id);
            tl.adjustments.retain(|a| a.id != *item_id);
            tl.audio.retain(|a| a.id != *item_id);
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Items,
                vec![item_id.clone()],
            ))
        }
        InverseOp::RestoreRemovedItem {
            composition_id,
            item,
            keyframes,
            transitions,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let id = restore_snapshot_item(tl, item.clone());
            if let Some((kid, kf)) = keyframes {
                tl.keyframes.insert(kid.clone(), kf.clone());
            }
            for (idx, tr) in transitions {
                let pos = (*idx).min(tl.transitions.len());
                tl.transitions.insert(pos, tr.clone());
            }
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Items,
                vec![id],
            ))
        }
        InverseOp::RestoreMove {
            composition_id,
            item_id,
            old_from,
            old_track_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let _ = set_item_pos(tl, item_id, *old_from, &Some(old_track_id.clone()))?;
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Items,
                vec![item_id.clone()],
            ))
        }
        InverseOp::RestoreTrim {
            composition_id,
            item_id,
            old_from,
            old_duration,
            old_source_start,
            old_audio_source_start,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            restore_trimmed_item(
                tl,
                item_id,
                *old_from,
                *old_duration,
                *old_source_start,
                *old_audio_source_start,
            )?;
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Items,
                vec![item_id.clone()],
            ))
        }
        InverseOp::RestoreSplit {
            composition_id,
            left_item_id,
            right_item_id,
            old_duration,
            old_clip,
            old_audio_speed,
            old_embedded_audio_source_start,
            old_origin_id,
            retargeted_transition_ids,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let right_layer_fades = tl.layers.iter().find(|l| l.id == *right_item_id).map(|r| {
                let audio_out = match &r.content {
                    Content::Video { embedded_audio, .. } => Some(embedded_audio.fade_out),
                    _ => None,
                };
                (r.fade_out_seconds, audio_out)
            });
            let right_audio_fade_out = tl
                .audio
                .iter()
                .find(|a| a.id == *right_item_id)
                .map(|r| r.fade_out);
            tl.layers.retain(|l| l.id != *right_item_id);
            tl.audio.retain(|a| a.id != *right_item_id);
            if let Some(left) = tl.layers.iter_mut().find(|l| l.id == *left_item_id) {
                left.duration_in_frames = *old_duration;
                left.origin_id = old_origin_id.clone();
                if let Some((fade_out_seconds, audio_fade_out)) = right_layer_fades {
                    left.fade_out_seconds = fade_out_seconds;
                    if let (Content::Video { embedded_audio, .. }, Some(fade_out)) =
                        (&mut left.content, audio_fade_out)
                    {
                        embedded_audio.fade_out = fade_out;
                    }
                }
                if let Content::Video {
                    clip,
                    embedded_audio,
                    ..
                } = &mut left.content
                {
                    if let Some(original) = old_clip {
                        clip.clone_from(original);
                    }
                    if let Some(speed) = old_audio_speed {
                        embedded_audio.speed = *speed;
                    }
                    if let Some(ea_ss) = *old_embedded_audio_source_start {
                        embedded_audio.source_start_exact = ea_ss;
                    }
                }
            } else if let Some(left) = tl.audio.iter_mut().find(|a| a.id == *left_item_id) {
                left.duration_in_frames = *old_duration;
                left.origin_id = old_origin_id.clone();
                if let Some(old_ss) = *old_embedded_audio_source_start {
                    left.source_start_exact = old_ss;
                    left.source_start = old_ss.floor() as i64;
                }
                if let Some(fade_out) = right_audio_fade_out {
                    left.fade_out = fade_out;
                }
            }
            let keyframes_changed = tl.keyframes.remove(right_item_id).is_some();
            if !retargeted_transition_ids.is_empty() {
                for t in &mut tl.transitions {
                    if retargeted_transition_ids.iter().any(|id| id == &t.id) {
                        t.left_clip_id = left_item_id.clone();
                    }
                }
            }
            recompute_timeline_derived(tl);
            let mut delta = make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Items,
                vec![left_item_id.clone(), right_item_id.clone()],
            );
            if keyframes_changed {
                delta.changes.push(ChangeKind::Keyframes);
            }
            if !retargeted_transition_ids.is_empty() {
                delta.changes.push(ChangeKind::Transitions);
            }
            Ok(delta)
        }
        InverseOp::RestoreRippleDelete {
            composition_id,
            deleted_item,
            deleted_keyframes,
            deleted_transitions,
            shifted_ids,
            ..
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            for (sid, old_from) in shifted_ids {
                let _ = set_item_from_only(tl, sid, *old_from);
            }
            let id = restore_snapshot_item(tl, deleted_item.clone());
            if let Some((kid, kf)) = deleted_keyframes {
                tl.keyframes.insert(kid.clone(), kf.clone());
            }
            for (idx, tr) in deleted_transitions {
                let pos = (*idx).min(tl.transitions.len());
                tl.transitions.insert(pos, tr.clone());
            }
            recompute_timeline_derived(tl);
            let mut affected = Vec::with_capacity(1 + shifted_ids.len());
            affected.push(id);
            for (sid, _) in shifted_ids {
                affected.push(sid.clone());
            }
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Items,
                affected,
            ))
        }
        InverseOp::RestoreTransform {
            composition_id,
            item_id,
            old_transform,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            set_raw_transform(tl, item_id, *old_transform)?;
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Transforms,
                vec![item_id.clone()],
            ))
        }
        InverseOp::RestoreCrop {
            composition_id,
            item_id,
            old_crop,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            layer.crop = *old_crop;
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Transforms,
                vec![item_id.clone()],
            ))
        }
        InverseOp::RestoreGuide {
            composition_id,
            item_id,
            old_guide,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            layer.is_guide = *old_guide;
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Items,
                vec![item_id.clone()],
            ))
        }
        InverseOp::RestoreBlendMode {
            composition_id,
            item_id,
            old_blend,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            layer.blend_mode = *old_blend;
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Transforms,
                vec![item_id.clone()],
            ))
        }
        InverseOp::RestoreMotionBlur {
            composition_id,
            item_id,
            old_motion_blur,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let Content::Video {
                motion_blur: slot, ..
            } = &mut layer.content
            else {
                return Err(SessionError::Invalid {
                    reason: format!("layer `{item_id}` is not a video clip"),
                });
            };
            *slot = *old_motion_blur;
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Effects,
                vec![item_id.clone()],
            ))
        }
        InverseOp::RemoveTransition {
            composition_id,
            transition_id,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            tl.transitions.retain(|t| t.id != *transition_id);
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Transitions,
                vec![transition_id.clone()],
            ))
        }
        InverseOp::RestoreTransition {
            composition_id,
            index,
            transition,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let pos = (*index).min(tl.transitions.len());
            tl.transitions.insert(pos, transition.clone());
            recompute_timeline_derived(tl);
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Transitions,
                vec![transition.id.clone()],
            ))
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported timeline inverse op".into(),
        }),
    }
}

fn make_delta(
    command: &str,
    composition_id: Option<String>,
    change: ChangeKind,
    affected_item_ids: Vec<String>,
) -> SessionDelta {
    SessionDelta {
        revision: 0,
        command: command.to_owned(),
        composition_id,
        changes: vec![change],
        affected_item_ids,
        affected_frame_ranges: Vec::new(),
        transition_breakages: Vec::new(),
        split_origins: Vec::new(),
    }
}

pub(super) fn has_item_id(tl: &Timeline, id: &str) -> bool {
    tl.layers.iter().any(|l| l.id == id)
        || tl.masks.iter().any(|m| m.id == id)
        || tl.controllers.iter().any(|c| c.id == id)
        || tl.adjustments.iter().any(|a| a.id == id)
        || tl.audio.iter().any(|a| a.id == id)
        || tl.cameras.iter().any(|c| c.id == id)
        || tl.lights.iter().any(|l| l.id == id)
}

fn insert_new_layer(tl: &mut Timeline, spec: &NewLayerSpec) -> Result<(), SessionError> {
    let base_layer = |content: Content| Layer {
        id: spec.id.clone(),
        track_id: spec.track_id.clone(),
        from: spec.from,
        duration_in_frames: spec.duration_in_frames,
        content,
        source_size: spec.source_size,
        transform: None,
        transform_3d: Transform3D::default(),
        collapse_transformations: false,
        crop: None,
        blend_mode: 0,
        effects: Vec::new(),
        layer_styles: Vec::new(),
        is_guide: spec.is_guide.unwrap_or(false),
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
            });
        }
    }
    Ok(())
}

type RemovedResult = (
    RemovedItemSnapshot,
    Option<(String, ItemKeyframes)>,
    Vec<(usize, Transition)>,
    (i64, i64),
);

pub(super) fn remove_item_with_attachments(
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
    Ok((snapshot, old_kf, old_trans, removed_span))
}

pub(super) fn restore_snapshot_item(tl: &mut Timeline, item: RemovedItemSnapshot) -> String {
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

fn item_track_and_span(tl: &Timeline, item_id: &str) -> Result<(String, i64, i64), SessionError> {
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

pub(super) fn set_item_pos(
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

fn set_item_from_only(tl: &mut Timeline, item_id: &str, new_from: i64) -> bool {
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

pub(super) fn shift_track_items_after(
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

type TrimUndo = (i64, i64, Option<f64>, Option<(i64, f64)>);

fn trim_item(
    tl: &mut Timeline,
    item_id: &str,
    new_from: i64,
    new_duration: i64,
    source_start_delta: f64,
) -> Result<TrimUndo, SessionError> {
    if let Some(l) = tl.layers.iter_mut().find(|l| l.id == item_id) {
        let old_from = l.from;
        let old_duration = l.duration_in_frames;
        let mut old_ss = None;
        l.from = new_from;
        l.duration_in_frames = new_duration;
        if let Content::Video {
            clip,
            embedded_audio,
            ..
        } = &mut l.content
        {
            old_ss = clip.timing.source_start;
            let base = clip.timing.source_start.unwrap_or(0.0);
            let next_ss = (base + source_start_delta).max(0.0);
            clip.timing.source_start = Some(next_ss);
            clip.span_source_start = next_ss;
            clip.from = new_from;
            clip.span_from = new_from;
            clip.duration_in_frames = new_duration as f64;
            clip.timing.duration_in_frames = Some(new_duration as f64);
            embedded_audio.source_start_exact = next_ss;
        }
        return Ok((old_from, old_duration, old_ss, None));
    }
    if let Some(a) = tl.audio.iter_mut().find(|a| a.id == item_id) {
        let old_from = a.from;
        let old_duration = a.duration_in_frames;
        let old_audio_ss = (a.source_start, a.source_start_exact);
        a.from = new_from;
        a.duration_in_frames = new_duration;
        let next_ss = (a.source_start_exact + source_start_delta).max(0.0);
        a.source_start_exact = next_ss;
        a.source_start = next_ss.floor().max(0.0) as i64;
        return Ok((old_from, old_duration, None, Some(old_audio_ss)));
    }
    Err(SessionError::NotFound {
        what: format!("trimmable item `{item_id}`"),
    })
}

fn restore_trimmed_item(
    tl: &mut Timeline,
    item_id: &str,
    old_from: i64,
    old_duration: i64,
    old_source_start: Option<f64>,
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
            clip.timing.source_start = old_source_start;
            let ss = old_source_start.unwrap_or(0.0);
            clip.span_source_start = ss;
            clip.from = old_from;
            clip.span_from = old_from;
            clip.duration_in_frames = old_duration as f64;
            clip.timing.duration_in_frames = Some(old_duration as f64);
            embedded_audio.source_start_exact = ss;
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

/// Fade defaults matching the project reader (`audioFade*`, `audioFade*Curve`, `audioFade*CurveX`).
const NO_AUDIO_FADE: (f64, f64, f64) = (0.0, 0.0, 0.52);

struct SplitSpanRestore {
    old_duration: i64,
    old_clip: Option<Box<VideoClip>>,
    old_audio_speed: Option<f64>,
    old_embedded_audio_source_start: Option<f64>,
    old_origin_id: Option<String>,
    full_span: (i64, i64),
}

fn split_item(
    tl: &mut Timeline,
    item_id: &str,
    split_frame: i64,
    new_item_id: &str,
    project_fps: f64,
) -> Result<SplitSpanRestore, SessionError> {
    if let Some(pos) = tl.layers.iter().position(|l| l.id == item_id) {
        let old_from = tl.layers[pos].from;
        let old_duration = tl.layers[pos].duration_in_frames;
        let (old_clip, old_audio_speed, old_embedded_audio_source_start) =
            match &tl.layers[pos].content {
                Content::Video {
                    clip,
                    embedded_audio,
                    ..
                } => (
                    Some(Box::new(clip.clone())),
                    Some(embedded_audio.speed),
                    Some(embedded_audio.source_start_exact),
                ),
                _ => (None, None, None),
            };
        let old_end = old_from
            .checked_add(old_duration)
            .ok_or_else(|| SessionError::Invalid {
                reason: "item frame range overflows i64".into(),
            })?;
        if split_frame <= old_from || split_frame >= old_end {
            return Err(SessionError::Invalid {
                reason: format!(
                    "split_frame {split_frame} outside strict interior ({old_from}, {old_end})"
                ),
            });
        }
        let left_dur = split_frame - old_from;
        let right_dur = old_end - split_frame;
        let old_origin_id = tl.layers[pos].origin_id.clone();
        let origin = old_origin_id
            .clone()
            .unwrap_or_else(|| tl.layers[pos].id.clone());
        let mut left = tl.layers[pos].clone();
        let mut right = left.clone();
        right.id = new_item_id.to_owned();
        right.from = split_frame;
        right.duration_in_frames = right_dur;
        right.fade_in_seconds = 0.0;
        right.origin_id = Some(origin.clone());
        if let Content::Video {
            clip,
            embedded_audio,
            ..
        } = &mut right.content
        {
            super::nle_trim::retime_video(
                clip,
                embedded_audio,
                item_id,
                to_rate(project_fps),
                old_duration,
                left_dur,
                right_dur,
            )?;
            if !clip.timing.reversed {
                clip.timing.source_end = old_clip.as_ref().and_then(|v| v.timing.source_end);
            }
            clip.from = split_frame;
            clip.span_from = split_frame;
            if embedded_audio.fade_in.0 > 0.0 {
                embedded_audio.fade_in = NO_AUDIO_FADE;
            }
        }
        if let Content::Composition {
            source_start,
            speed,
            source_fps,
            ..
        } = &mut right.content
        {
            let proj_rate = to_rate(project_fps);
            let src_rate = to_rate(source_fps.unwrap_or(project_fps));
            let rate_ratio = (src_rate.num as f64 * proj_rate.den as f64)
                / (src_rate.den as f64 * proj_rate.num as f64).max(1.0);
            let delta_src = (left_dur as f64) * (*speed) * rate_ratio;
            *source_start = source_start.saturating_add(delta_src.round() as i64);
        }
        // Cue times count from the item's start: the right piece's start later by the left's length. The left
        // keeps its cues, the ones past its new end unseen (a trim back out shows them again), so undo is exact.
        if let Content::Subtitle(seg) = &mut right.content {
            let proj_rate = to_rate(project_fps);
            let split_seconds =
                (left_dur as f64) * (proj_rate.den as f64) / (proj_rate.num as f64).max(1.0);
            seg.cues.retain(|cue| cue.end_seconds > split_seconds);
            for cue in &mut seg.cues {
                cue.start_seconds = (cue.start_seconds - split_seconds).max(0.0);
                cue.end_seconds -= split_seconds;
            }
        }
        left.duration_in_frames = left_dur;
        left.fade_out_seconds = 0.0;
        left.origin_id = Some(origin);
        if let Content::Video {
            clip,
            embedded_audio,
            ..
        } = &mut left.content
        {
            super::nle_trim::retime_video(
                clip,
                embedded_audio,
                item_id,
                to_rate(project_fps),
                old_duration,
                0,
                left_dur,
            )?;
            if embedded_audio.fade_out.0 > 0.0 {
                embedded_audio.fade_out = NO_AUDIO_FADE;
            }
        }
        tl.layers[pos] = left;
        tl.layers.insert(pos + 1, right);
        return Ok(SplitSpanRestore {
            old_duration,
            old_clip,
            old_audio_speed,
            old_embedded_audio_source_start,
            old_origin_id,
            full_span: (old_from, old_end),
        });
    }
    if let Some(pos) = tl.audio.iter().position(|a| a.id == item_id) {
        let old_from = tl.audio[pos].from;
        let old_duration = tl.audio[pos].duration_in_frames;
        let old_end = old_from
            .checked_add(old_duration)
            .ok_or_else(|| SessionError::Invalid {
                reason: "item frame range overflows i64".into(),
            })?;
        if split_frame <= old_from || split_frame >= old_end {
            return Err(SessionError::Invalid {
                reason: format!(
                    "split_frame {split_frame} outside strict interior ({old_from}, {old_end})"
                ),
            });
        }
        let left_dur = split_frame - old_from;
        let right_dur = old_end - split_frame;
        let old_origin_id = tl.audio[pos].origin_id.clone();
        let origin = old_origin_id
            .clone()
            .unwrap_or_else(|| tl.audio[pos].id.clone());
        let mut right = tl.audio[pos].clone();
        right.id = new_item_id.to_owned();
        right.from = split_frame;
        right.duration_in_frames = right_dur;
        right.origin_id = Some(origin.clone());
        let old_source_start = tl.audio[pos].source_start_exact;
        let proj_rate = to_rate(project_fps);
        let src_rate = to_rate(right.source_fps.unwrap_or(project_fps));
        let rate_ratio = (src_rate.num as f64 * proj_rate.den as f64)
            / (src_rate.den as f64 * proj_rate.num as f64).max(1.0);
        if right.is_reversed {
            let right_delta_src = right_dur as f64 * right.speed * rate_ratio;
            tl.audio[pos].source_start_exact = (old_source_start + right_delta_src).max(0.0);
            tl.audio[pos].source_start = tl.audio[pos].source_start_exact.floor() as i64;
        } else {
            let delta_src = left_dur as f64 * right.speed * rate_ratio;
            right.source_start_exact = (old_source_start + delta_src).max(0.0);
            right.source_start = right.source_start_exact.floor() as i64;
        }
        if right.fade_in.0 > 0.0 {
            right.fade_in = NO_AUDIO_FADE;
        }
        tl.audio[pos].duration_in_frames = left_dur;
        tl.audio[pos].origin_id = Some(origin);
        if tl.audio[pos].fade_out.0 > 0.0 {
            tl.audio[pos].fade_out = NO_AUDIO_FADE;
        }
        tl.audio.insert(pos + 1, right);
        return Ok(SplitSpanRestore {
            old_duration,
            old_clip: None,
            old_audio_speed: None,
            old_embedded_audio_source_start: Some(old_source_start),
            old_origin_id,
            full_span: (old_from, old_end),
        });
    }
    Err(SessionError::NotFound {
        what: format!("splittable item `{item_id}`"),
    })
}

fn patch_transform(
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

fn set_raw_transform(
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

pub(super) fn parse_transition_timing(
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
            reason: format!("unknown transition timing `{other}`"),
        }),
    }
}

pub(super) fn parse_transition_direction(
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
            reason: format!("unknown transition direction `{other}`"),
        }),
    }
}

pub(super) fn parse_transition_properties(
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

fn build_transition(spec: &NewTransitionSpec) -> Result<Transition, SessionError> {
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

pub(crate) fn recompute_timeline_derived(tl: &mut Timeline) {
    let mut end = 0i64;
    for l in &tl.layers {
        end = end.max(l.from + l.duration_in_frames);
    }
    for m in &tl.masks {
        end = end.max(m.from + m.duration_in_frames);
    }
    for c in &tl.controllers {
        end = end.max(c.from + c.duration_in_frames);
    }
    for a in &tl.adjustments {
        end = end.max(a.from + a.duration_in_frames);
    }
    for a in &tl.audio {
        end = end.max(a.from + a.duration_in_frames);
    }
    for c in &tl.cameras {
        end = end.max(c.from + c.duration_in_frames);
    }
    for l in &tl.lights {
        end = end.max(l.from + l.duration_in_frames);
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

#[cfg(test)]
mod tests {
    use super::super::{Command, NewTransitionSpec, TransformPatch};
    use super::NO_AUDIO_FADE;
    use crate::project::{Content, Project};
    use crate::session::Session;
    use std::collections::BTreeMap;

    fn video_timing(s: &Session, id: &str) -> (Option<f64>, Option<f64>) {
        let layer = s
            .project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == id)
            .expect("video layer");
        match &layer.content {
            Content::Video { clip, .. } => (clip.timing.source_start, clip.timing.source_end),
            _ => panic!("expected video layer `{id}`"),
        }
    }

    #[test]
    fn split_clip_preserves_forward_ramp_and_animation_without_zombie_keys() {
        let doc = r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 1280, "height": 720, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "v", "order": 0 }],
                "items": [{
                    "id": "left", "trackId": "v", "from": 5, "durationInFrames": 60,
                    "type": "video", "mediaId": "m", "sourceWidth": 1280, "sourceHeight": 720,
                    "sourceStart": 3, "sourceDuration": 300, "sourceFps": 24, "embeddedAudioMuted": true,
                    "speedCurve": {"keys": [{"frame":0,"speed":0.5},{"frame":60,"speed":2}]}
                }],
                "transitions": [], "keyframes": [{"itemId":"left","lanes":[
                    {"property":"opacity","keyframes":[
                        {"id":"a","frame":0,"value":0,"easing":"ease-in"},
                        {"id":"b","frame":30,"value":0.5,"easing":"linear"},
                        {"id":"c","frame":59,"value":1,"easing":"linear"}
                    ]}
                ]}]
            }
        }"#;
        let mut s = Session::from_json(doc, 1).expect("open");
        let before = s.to_json().expect("serialize");
        let sample = |s: &Session| {
            let mut frames = Vec::new();
            let mut opacities = Vec::new();
            for layer in &s.project().timeline.layers {
                let Content::Video { clip, .. } = &layer.content else {
                    panic!("video")
                };
                let lane = s
                    .project()
                    .timeline
                    .keyframes(&layer.id)
                    .map_or(&[][..], |k| {
                        k.lane(&editor_types::property::PropertyId::Opacity)
                    });
                for i in 0..layer.duration_in_frames {
                    frames.push(crate::timeline::video::source_frame(
                        clip,
                        layer.from + i,
                        30.0,
                    ));
                    opacities.push(crate::keyframes::interpolate(lane, i as f64, 1.0));
                }
            }
            (frames, opacities)
        };
        let (expected_frames, expected_opacities) = sample(&s);
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "left".into(),
                split_frame: 22,
                new_item_id: "right".into(),
            },
            None,
        )
        .expect("split");
        let check = |s: &Session| {
            let (frames, opacities) = sample(s);
            assert_eq!(frames, expected_frames);
            for (i, (got, want)) in opacities.iter().zip(&expected_opacities).enumerate() {
                assert!(
                    (got - want).abs() < 1e-9,
                    "opacity mismatch at frame {i}: {got} vs {want}"
                );
            }
            let left_k = s
                .project()
                .timeline
                .keyframes
                .get("left")
                .expect("left keys");
            assert_eq!(
                left_k.lanes[0]
                    .keyframes
                    .iter()
                    .map(|k| k.frame)
                    .collect::<Vec<_>>(),
                vec![0.0, 30.0, 59.0]
            );
            let right_k = s
                .project()
                .timeline
                .keyframes
                .get("right")
                .expect("right keys");
            assert_eq!(
                right_k.lanes[0]
                    .keyframes
                    .iter()
                    .map(|k| k.frame)
                    .collect::<Vec<_>>(),
                vec![-17.0, 13.0, 42.0]
            );
        };
        check(&s);
        check(&Session::from_json(&s.to_json().expect("save"), 2).expect("reopen"));
        s.undo(None).expect("undo");
        assert_eq!(s.to_json().expect("serialize"), before);
        s.redo(None).expect("redo");
        check(&s);
    }

    #[test]
    fn split_clip_preserves_fractional_embedded_audio_origin_through_reload() {
        let doc = r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 256, "height": 144, "fps": 30 },
            "media": { "m": "clip.mov" },
            "timeline": {
                "tracks": [{ "id": "v", "order": 0 }],
                "items": [{
                    "id": "a", "trackId": "v", "from": 0, "durationInFrames": 60,
                    "type": "video", "mediaId": "m", "src": "clip.mov", "audioSrc": "embedded",
                    "sourceWidth": 256, "sourceHeight": 144, "sourceStart": 0,
                    "sourceDuration": 72, "sourceFps": 24, "embeddedAudioMuted": false
                }],
                "transitions": [], "keyframes": []
            }
        }"#;
        for (cut, expected_start) in [(10, 8.0), (11, 8.8), (12, 9.6)] {
            let mut s = Session::from_json(doc, 1).expect("open");
            s.apply(
                Command::SplitClip {
                    composition_id: None,
                    item_id: "a".into(),
                    split_frame: cut,
                    new_item_id: "r".into(),
                },
                None,
            )
            .expect("split");
            let check = |s: &Session| {
                let plan = s.project().audio().expect("audio plan");
                let right = plan
                    .clips
                    .iter()
                    .find(|c| c.id == "r")
                    .expect("right audio");
                assert!(
                    (right.source_start_exact - expected_start).abs() < 1e-9,
                    "cut {cut}: expected {expected_start}, got {}",
                    right.source_start_exact
                );
            };
            check(&s);
            let reopened = Session::from_json(&s.to_json().expect("save"), 2).expect("reopen");
            check(&reopened);
        }
    }

    #[test]
    fn split_clip_preserves_reversed_fractional_phase_and_audio_through_cuts_and_reload() {
        let doc = r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 256, "height": 144, "fps": 30 },
            "media": { "m": "clip.mp4" },
            "timeline": {
                "tracks": [{ "id": "v", "order": 0 }],
                "items": [{
                    "id": "a", "trackId": "v", "from": 0, "durationInFrames": 40,
                    "type": "video", "mediaId": "m", "src": "clip.mp4", "audioSrc": "embedded",
                    "sourceWidth": 256, "sourceHeight": 144, "sourceStart": 10, "sourceEnd": 30,
                    "sourceDuration": 90, "sourceFps": 30, "speed": 0.5, "isReversed": true,
                    "embeddedAudioMuted": false
                }],
                "transitions": [], "keyframes": []
            }
        }"#;
        let base = Session::from_json(doc, 1).expect("open");
        let before_json = base.to_json().expect("serialize");
        let sample_frames = |s: &Session| -> Vec<i64> {
            let mut out = Vec::new();
            for layer in &s.project().timeline.layers {
                let Content::Video { clip, .. } = &layer.content else {
                    panic!("video")
                };
                for i in 0..layer.duration_in_frames {
                    out.push(crate::timeline::video::source_frame(
                        clip,
                        layer.from + i,
                        30.0,
                    ));
                }
            }
            out
        };
        let expected_frames = sample_frames(&base);
        // Every interior cut must produce the exact same sequence of 40 source frames.
        for cut in 1..40 {
            let mut s = Session::from_json(doc, 1).expect("open");
            s.apply(
                Command::SplitClip {
                    composition_id: None,
                    item_id: "a".into(),
                    split_frame: cut,
                    new_item_id: "r".into(),
                },
                None,
            )
            .expect("split");
            assert_eq!(sample_frames(&s), expected_frames, "cut {cut}");
            let reopened = Session::from_json(&s.to_json().expect("save"), 2).expect("reopen");
            assert_eq!(
                sample_frames(&reopened),
                expected_frames,
                "reopen cut {cut}"
            );
            let plan = reopened.project().audio().expect("audio plan");
            let left_audio = plan.clips.iter().find(|c| c.id == "a").expect("left audio");
            let right_audio = plan
                .clips
                .iter()
                .find(|c| c.id == "r")
                .expect("right audio");
            let expected_left_start = 30.0 - (cut as f64) * 0.5;
            assert!(
                (left_audio.source_start_exact - expected_left_start).abs() < 1e-9,
                "cut {cut} left audio: {}",
                left_audio.source_start_exact
            );
            assert!(
                (right_audio.source_start_exact - 10.0).abs() < 1e-9,
                "cut {cut} right audio: {}",
                right_audio.source_start_exact
            );
            s.undo(None).expect("undo");
            assert_eq!(s.to_json().expect("undo json"), before_json);
        }
        // Repeated cuts on the right piece keep exact phase across chained remainders.
        let mut chained = Session::from_json(doc, 1).expect("open");
        chained
            .apply(
                Command::SplitClip {
                    composition_id: None,
                    item_id: "a".into(),
                    split_frame: 11,
                    new_item_id: "b".into(),
                },
                None,
            )
            .expect("first odd cut");
        chained
            .apply(
                Command::SplitClip {
                    composition_id: None,
                    item_id: "b".into(),
                    split_frame: 14,
                    new_item_id: "c".into(),
                },
                None,
            )
            .expect("second cut");
        assert_eq!(sample_frames(&chained), expected_frames);
        let reopened = Session::from_json(&chained.to_json().expect("save"), 2).expect("reopen");
        assert_eq!(sample_frames(&reopened), expected_frames);
    }

    #[test]
    fn split_clip_retargets_outgoing_transition_with_exact_undo() {
        let doc = r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 256, "height": 144, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "v", "order": 0 }],
                "items": [
                    {
                        "id": "a", "trackId": "v", "from": 0, "durationInFrames": 40,
                        "type": "video", "mediaId": "m", "sourceWidth": 256, "sourceHeight": 144,
                        "sourceStart": 10, "sourceDuration": 120, "sourceFps": 30, "embeddedAudioMuted": true
                    },
                    {
                        "id": "b", "trackId": "v", "from": 34, "durationInFrames": 40,
                        "type": "video", "mediaId": "m", "sourceWidth": 256, "sourceHeight": 144,
                        "sourceStart": 42, "sourceDuration": 120, "sourceFps": 30, "embeddedAudioMuted": true
                    }
                ],
                "transitions": [{
                    "id": "t1", "type": "crossfade", "presentation": "fade", "timing": "linear",
                    "leftClipId": "a", "rightClipId": "b", "trackId": "v", "durationInFrames": 6
                }],
                "keyframes": []
            }
        }"#;
        let mut s = Session::from_json(doc, 1).expect("open");
        let before = s.to_json().expect("serialize");
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "a".into(),
                split_frame: 11,
                new_item_id: "r".into(),
            },
            None,
        )
        .expect("split");
        assert_eq!(s.project().timeline.transitions[0].left_clip_id, "r");
        assert_eq!(s.project().timeline.transitions[0].right_clip_id, "b");
        s.undo(None).expect("undo");
        assert_eq!(s.to_json().expect("after undo"), before);
        s.redo(None).expect("redo");
        assert_eq!(s.project().timeline.transitions[0].left_clip_id, "r");
    }

    #[test]
    fn split_clip_cuts_left_source_end_enabling_transition_handles_and_slide_continuity() {
        // Video clip without an explicit `sourceEnd` (the shape created via CLI/MCP `addClip`
        // or minimal project JSON) with 300 frames of source media.
        let doc = r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 1280, "height": 720, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "v1", "order": 0 }],
                "items": [{
                    "id": "clip-l", "trackId": "v1", "from": 0, "durationInFrames": 180,
                    "type": "video", "mediaId": "m0", "sourceWidth": 1280, "sourceHeight": 720,
                    "sourceStart": 30, "sourceDuration": 300, "sourceFps": 30, "speed": 1,
                    "embeddedAudioMuted": true
                }],
                "transitions": [], "keyframes": []
            }
        }"#;
        let mut s = Session::from_json(doc, 1).expect("parse");
        let before = s.to_json().expect("serialize");
        assert_eq!(video_timing(&s, "clip-l"), (Some(30.0), None));

        // Split 1 at frame 60: left (0..60) plays source 30..90, right (60..180) starts at 90.
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "clip-l".into(),
                split_frame: 60,
                new_item_id: "clip-m".into(),
            },
            None,
        )
        .expect("first split");
        assert_eq!(video_timing(&s, "clip-l"), (Some(30.0), Some(90.0)));
        assert_eq!(video_timing(&s, "clip-m"), (Some(90.0), None));

        // Split 2 at frame 120: middle (60..120) plays source 90..150, right (120..180) starts at 150.
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "clip-m".into(),
                split_frame: 120,
                new_item_id: "clip-r".into(),
            },
            None,
        )
        .expect("second split");
        assert_eq!(video_timing(&s, "clip-m"), (Some(90.0), Some(150.0)));
        assert_eq!(video_timing(&s, "clip-r"), (Some(150.0), None));

        // A 20-frame crossfade at the first split cut needs 10 frames of tail handle on `clip-l`
        // (available: 300 - 90 = 210) and 10 frames of head handle on `clip-m` (available: 90).
        s.apply(
            Command::AddTransition {
                composition_id: None,
                transition: NewTransitionSpec {
                    id: "t1".into(),
                    presentation: "fade".into(),
                    timing: Some("linear".into()),
                    left_clip_id: "clip-l".into(),
                    right_clip_id: "clip-m".into(),
                    track_id: "v1".into(),
                    duration_in_frames: 20.0,
                    direction: None,
                    alignment: Some(0.5),
                    bezier_points: None,
                    properties: None,
                },
            },
            None,
        )
        .expect("add transition");

        // Sliding `clip-m` by +15 frames keeps the transition intact AND slips `clip-m` by +15
        // source frames (slide continuity across both cuts).
        let delta = s
            .apply(
                Command::SlideTrim {
                    composition_id: None,
                    item_id: "clip-m".into(),
                    delta: 15,
                    linked_item_ids: Vec::new(),
                    locked_track_ids: Vec::new(),
                    media_durations: BTreeMap::new(),
                    origin_ids: BTreeMap::new(),
                },
                None,
            )
            .expect("slide after CLI/MCP splits");
        assert!(
            delta.transition_breakages.is_empty(),
            "transition handles must keep the 20-frame crossfade intact: {:?}",
            delta.transition_breakages
        );
        assert_eq!(s.project().timeline.transitions.len(), 1);
        assert_eq!(s.project().timeline.transitions[0].duration_in_frames, 20.0);
        assert_eq!(video_timing(&s, "clip-l"), (Some(30.0), Some(105.0)));
        assert_eq!(video_timing(&s, "clip-m"), (Some(105.0), Some(165.0)));
        assert_eq!(video_timing(&s, "clip-r").0, Some(165.0));

        // Undo back through slide, transition, and both splits restores exact initial JSON.
        for _ in 0..4 {
            s.undo(None).expect("undo");
        }
        assert_eq!(s.to_json().expect("after undo"), before);
    }

    #[test]
    fn split_clip_keeps_fade_in_on_left_and_fade_out_on_right_with_exact_undo() {
        let doc = r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 1280, "height": 720, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "v1", "order": 0 }, { "id": "a1", "order": 1 }],
                "items": [
                    {
                        "id": "vid", "trackId": "v1", "from": 0, "durationInFrames": 120,
                        "type": "video", "mediaId": "m0", "src": "clip.mp4",
                        "audioSrc": "embedded", "sourceStart": 0, "sourceEnd": 120,
                        "sourceDuration": 240, "sourceFps": 30,
                        "fadeIn": 0.5, "fadeOut": 0.75,
                        "audioFadeIn": 0.25, "audioFadeInCurve": 0.3,
                        "audioFadeOut": 0.4, "audioFadeOutCurve": -0.2, "audioFadeOutCurveX": 0.6
                    },
                    {
                        "id": "aud", "trackId": "a1", "from": 0, "durationInFrames": 120,
                        "type": "audio", "mediaId": "m0", "sourceStart": 0, "sourceFps": 30,
                        "audioFadeIn": 0.3, "audioFadeInCurve": 0.25,
                        "audioFadeOut": 0.6, "audioFadeOutCurve": -0.4, "audioFadeOutCurveX": 0.7
                    }
                ],
                "transitions": [], "keyframes": []
            }
        }"#;
        let mut s = Session::from_json(doc, 1).expect("parse");
        let before = s.to_json().expect("serialize before");

        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "vid".into(),
                split_frame: 60,
                new_item_id: "vid-r".into(),
            },
            None,
        )
        .expect("split video");
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "aud".into(),
                split_frame: 60,
                new_item_id: "aud-r".into(),
            },
            None,
        )
        .expect("split audio");

        let layer = |id: &str| {
            s.project()
                .timeline
                .layers
                .iter()
                .find(|l| l.id == id)
                .expect("layer")
        };
        let (vl, vr) = (layer("vid"), layer("vid-r"));
        assert_eq!((vl.fade_in_seconds, vl.fade_out_seconds), (0.5, 0.0));
        assert_eq!((vr.fade_in_seconds, vr.fade_out_seconds), (0.0, 0.75));
        let Content::Video {
            clip: vl_clip,
            embedded_audio: vl_aud,
            ..
        } = &vl.content
        else {
            panic!("left video");
        };
        let Content::Video {
            clip: vr_clip,
            embedded_audio: vr_aud,
            ..
        } = &vr.content
        else {
            panic!("right video");
        };
        assert_eq!(vl_clip.timing.source_end, Some(60.0));
        assert_eq!(vr_clip.timing.source_start, Some(60.0));
        assert_eq!(vr_clip.timing.source_end, Some(120.0));
        assert_eq!(vl_aud.fade_in, (0.25, 0.3, 0.52));
        assert_eq!(vl_aud.fade_out, NO_AUDIO_FADE);
        assert_eq!(vr_aud.fade_in, NO_AUDIO_FADE);
        assert_eq!(vr_aud.fade_out, (0.4, -0.2, 0.6));

        let audio = |id: &str| {
            s.project()
                .timeline
                .audio
                .iter()
                .find(|a| a.id == id)
                .expect("audio")
        };
        let (al, ar) = (audio("aud"), audio("aud-r"));
        assert_eq!(al.fade_in, (0.3, 0.25, 0.52));
        assert_eq!(al.fade_out, NO_AUDIO_FADE);
        assert_eq!(ar.fade_in, NO_AUDIO_FADE);
        assert_eq!(ar.fade_out, (0.6, -0.4, 0.7));

        // Undo restores all fades (including curve parameters) and sourceEnd byte-for-byte.
        s.undo(None).expect("undo audio split");
        s.undo(None).expect("undo video split");
        assert_eq!(s.to_json().expect("after undo"), before);
    }

    #[test]
    fn split_clip_advances_composition_source_start_and_syncs_ntsc_av() {
        let doc = r#"{
            "schemaVersion": "2.1",
            "id": "p-split-comp",
            "name": "Split Comp & NTSC",
            "metadata": { "width": 640, "height": 360, "fps": 29.97 },
            "timeline": {
                "tracks": [
                    { "id": "v1", "order": 0, "visible": true },
                    { "id": "a1", "order": 1, "visible": true }
                ],
                "items": [
                    {
                        "id": "comp-clip", "trackId": "v1", "from": 0, "durationInFrames": 60,
                        "type": "composition", "compositionId": "sub",
                        "compositionWidth": 640, "compositionHeight": 360,
                        "sourceStart": 10, "speed": 2.0, "sourceFps": 59.94
                    },
                    {
                        "id": "ntsc-v", "trackId": "v1", "from": 100, "durationInFrames": 100,
                        "type": "video", "mediaId": "m1", "src": "clip.mp4",
                        "sourceWidth": 640, "sourceHeight": 360, "sourceFps": 29.97,
                        "sourceStart": 0, "sourceDuration": 200
                    },
                    {
                        "id": "ntsc-a", "trackId": "a1", "from": 100, "durationInFrames": 100,
                        "type": "audio", "mediaId": "m1",
                        "sourceStart": 0, "sourceFps": 29.97
                    }
                ],
                "compositions": [{
                    "id": "sub", "width": 640, "height": 360, "fps": 59.94, "durationInFrames": 300,
                    "tracks": [], "items": []
                }]
            }
        }"#;
        let mut s = Session::from_json(doc, 1).expect("open");
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "comp-clip".into(),
                split_frame: 15,
                new_item_id: "comp-clip-r".into(),
            },
            None,
        )
        .expect("split comp");
        let right = s
            .project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "comp-clip-r")
            .expect("right comp");
        let Content::Composition { source_start, .. } = right.content else {
            panic!("expected composition");
        };
        // 10 + 15 * 2.0 * ((60000/1001) / (30000/1001)) = 10 + 60 = 70.
        assert_eq!(source_start, 70);

        // DATA-41: Splitting 29.97fps video & audio at exact same frame produces identical source_start.
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "ntsc-v".into(),
                split_frame: 137,
                new_item_id: "ntsc-v-r".into(),
            },
            None,
        )
        .expect("split ntsc video");
        s.apply(
            Command::SplitClip {
                composition_id: None,
                item_id: "ntsc-a".into(),
                split_frame: 137,
                new_item_id: "ntsc-a-r".into(),
            },
            None,
        )
        .expect("split ntsc audio");
        let vr = s
            .project()
            .timeline
            .layers
            .iter()
            .find(|l| l.id == "ntsc-v-r")
            .expect("vr");
        let Content::Video { clip: vr_clip, .. } = &vr.content else {
            panic!("video");
        };
        let ar = s
            .project()
            .timeline
            .audio
            .iter()
            .find(|a| a.id == "ntsc-a-r")
            .expect("ar");
        assert!(
            (vr_clip.timing.source_start.unwrap_or(0.0) - ar.source_start_exact).abs() < 1e-9,
            "29.97 video and audio split source_start must stay exact: {:?} vs {}",
            vr_clip.timing.source_start,
            ar.source_start_exact
        );
    }

    #[test]
    fn set_transform_preserves_aspect_ratio_locked_across_undo_redo() {
        let doc = r##"{
            "schemaVersion": "2.1",
            "id": "t-aspect",
            "name": "Aspect",
            "metadata": { "width": 1280, "height": 720, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "kind": "video", "visible": true, "order": 0, "items": [] }],
                "items": [{
                    "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 60,
                    "type": "shape", "shapeType": "rectangle", "fillColor": "#ffffff",
                    "transform": { "x": 0, "y": 0, "width": 480, "height": 270, "aspectRatioLocked": true }
                }],
                "transitions": [], "keyframes": [], "compositions": []
            }
        }"##;
        let mut s = Session::from_json(doc, 1).expect("open");
        assert_eq!(
            s.project().timeline.layers[0]
                .transform
                .and_then(|t| t.aspect_ratio_locked),
            Some(true)
        );

        s.apply(
            Command::SetTransform {
                composition_id: None,
                item_id: "v0".into(),
                transform: TransformPatch {
                    width: Some(756.0),
                    height: Some(298.0),
                    aspect_ratio_locked: Some(false),
                    ..Default::default()
                },
            },
            None,
        )
        .expect("set transform");
        let after_apply = s.project().timeline.layers[0].transform.expect("transform");
        assert_eq!(after_apply.width, Some(756.0));
        assert_eq!(after_apply.height, Some(298.0));
        assert_eq!(after_apply.aspect_ratio_locked, Some(false));

        s.undo(None).expect("undo");
        let after_undo = s.project().timeline.layers[0].transform.expect("transform");
        assert_eq!(after_undo.width, Some(480.0));
        assert_eq!(after_undo.height, Some(270.0));
        assert_eq!(after_undo.aspect_ratio_locked, Some(true));

        s.redo(None).expect("redo");
        let after_redo = s.project().timeline.layers[0].transform.expect("transform");
        assert_eq!(after_redo.width, Some(756.0));
        assert_eq!(after_redo.height, Some(298.0));
        assert_eq!(after_redo.aspect_ratio_locked, Some(false));
        let json = s.to_json().expect("serialize");
        let reparsed = Project::parse(&json).expect("reparse");
        assert_eq!(
            reparsed.timeline.layers[0]
                .transform
                .and_then(|t| t.aspect_ratio_locked),
            Some(false)
        );
    }
}
