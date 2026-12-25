use super::items::{
    has_item_id, insert_new_layer, item_track_and_span, patch_transform,
    recompute_timeline_derived, remove_item_with_attachments, set_item_pos,
    shift_track_items_after, trim_item,
};
use super::split::split_item;
use super::transitions::build_transition;
use crate::commands::{
    ChangeKind, Command, InverseOp, SessionDelta, SessionError, TrackSnapshot, timeline_mut,
};
use crate::project::types::Track;
use crate::project::{Content, MotionBlurSpec, Project};
use crate::timeline::motion_blur::SmoothSlowMotion;
use crate::transforms::CropSettings;

pub(in crate::commands) fn exec(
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
            ..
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
            let old = {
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
                old
            };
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
            let (removed, old_kf, old_trans, span, old_ext) =
                remove_item_with_attachments(tl, item_id)?;
            recompute_timeline_derived(tl);
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            delta.affected_frame_ranges.push(span);
            Ok(InverseOp::RestoreRemovedItem {
                composition_id: composition_id.clone(),
                item: removed,
                keyframes: old_kf,
                transitions: old_trans,
                extrusion: old_ext.map(Box::new),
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
            let parent = composition_id
                .as_ref()
                .and_then(|id| project.compositions.get(id));
            let effective_fps = parent.map_or(project_fps, |c| c.fps);
            let scope = parent.map_or(&project.timeline, |c| &c.timeline);
            let nested_id = scope
                .layers
                .iter()
                .find(|l| l.id == *item_id)
                .and_then(|l| match &l.content {
                    Content::Composition { id, .. } => Some(id),
                    _ => None,
                })
                .or_else(|| {
                    scope
                        .audio
                        .iter()
                        .find(|a| a.id == *item_id)?
                        .composition_id
                        .as_ref()
                });
            let inner_fps = nested_id
                .and_then(|id| project.compositions.get(id))
                .map_or(effective_fps, |c| c.fps);
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if has_item_id(tl, new_item_id) {
                return Err(SessionError::Invalid {
                    reason: format!("item `{new_item_id}` already exists"),
                });
            }
            let split_restore = split_item(
                tl,
                item_id,
                *split_frame,
                new_item_id,
                effective_fps,
                inner_fps,
            )?;
            tl.copy_extrusion(item_id, new_item_id);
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
            let (deleted_item, deleted_keyframes, deleted_transitions, _, deleted_extrusion) =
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
                deleted_extrusion: deleted_extrusion.map(Box::new),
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
        Command::SetFit {
            composition_id,
            item_id,
            fit,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let slot = match &mut layer.content {
                Content::Image { fit: slot, .. } | Content::Video { fit: slot, .. } => slot,
                _ => {
                    return Err(SessionError::Invalid {
                        reason: format!("layer `{item_id}` is not a video or image layer"),
                    });
                }
            };
            let old_fit = *slot;
            *slot = *fit;
            delta.changes.push(ChangeKind::Transforms);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreFit {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_fit,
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
        Command::SetItemEnabled {
            composition_id,
            item_id,
            enabled,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let slot = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .map(|l| &mut l.enabled)
                .or_else(|| {
                    tl.audio
                        .iter_mut()
                        .find(|a| a.id == *item_id)
                        .map(|a| &mut a.enabled)
                })
                .or_else(|| {
                    tl.adjustments
                        .iter_mut()
                        .find(|a| a.id == *item_id)
                        .map(|a| &mut a.enabled)
                })
                .or_else(|| {
                    tl.masks
                        .iter_mut()
                        .find(|m| m.id == *item_id)
                        .map(|m| &mut m.enabled)
                })
                .or_else(|| {
                    tl.controllers
                        .iter_mut()
                        .find(|c| c.id == *item_id)
                        .map(|c| &mut c.enabled)
                })
                .or_else(|| {
                    tl.cameras
                        .iter_mut()
                        .find(|c| c.id == *item_id)
                        .map(|c| &mut c.enabled)
                })
                .or_else(|| {
                    tl.lights
                        .iter_mut()
                        .find(|l| l.id == *item_id)
                        .map(|l| &mut l.enabled)
                })
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("item `{item_id}`"),
                })?;
            let old_enabled = *slot;
            *slot = *enabled;
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreItemEnabled {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_enabled,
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
        Command::SetMarkers {
            composition_id,
            markers,
        } => {
            for (idx, marker) in markers.iter().enumerate() {
                if marker.id.is_empty() {
                    return Err(SessionError::Invalid {
                        reason: format!("markers[{idx}].id must be a non-empty string"),
                    });
                }
                if marker.frame < 0 {
                    return Err(SessionError::Invalid {
                        reason: format!("markers[{idx}].frame must be an integer >= 0"),
                    });
                }
            }
            let mut next = markers.clone();
            next.sort_by(|a, b| a.frame.cmp(&b.frame).then_with(|| a.id.cmp(&b.id)));
            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_markers = std::mem::replace(&mut tl.markers, next);
            delta.changes.push(ChangeKind::Metadata);
            Ok(InverseOp::RestoreMarkers {
                composition_id: composition_id.clone(),
                markers: old_markers,
            })
        }
        Command::SetTimelineInOut {
            composition_id,
            in_point,
            out_point,
            auto_mark,
        } => {
            let _ = timeline_mut(project, composition_id.as_deref())?;
            if let Some(i) = *in_point
                && i < 0
            {
                return Err(SessionError::Invalid {
                    reason: "inPoint must be >= 0".into(),
                });
            }
            if let Some(o) = *out_point
                && o < 0
            {
                return Err(SessionError::Invalid {
                    reason: "outPoint must be >= 0".into(),
                });
            }
            if let (Some(i), Some(o)) = (*in_point, *out_point)
                && i >= o
            {
                return Err(SessionError::Invalid {
                    reason: "inPoint must be less than outPoint".into(),
                });
            }
            if let Some(mark) = auto_mark.as_deref()
                && !matches!(mark, "in" | "out")
            {
                return Err(SessionError::Invalid {
                    reason: "autoMark must be \"in\" or \"out\"".into(),
                });
            }
            delta.changes.push(ChangeKind::Metadata);
            Ok(InverseOp::RestoreUiMeta {
                composition_id: composition_id.clone(),
            })
        }
        Command::SetUiMeta {
            composition_id,
            tracks_json,
            items_json,
            composition_json,
            separated_vector_properties_json,
        } => {
            let _ = timeline_mut(project, composition_id.as_deref())?;
            let affected = crate::project::io::validate_set_ui_meta(
                project,
                composition_id.as_deref(),
                tracks_json.as_deref(),
                items_json.as_deref(),
                composition_json.as_deref(),
                separated_vector_properties_json.as_deref(),
            )?;
            delta.changes.push(ChangeKind::Metadata);
            delta.affected_item_ids.extend(affected);
            Ok(InverseOp::RestoreUiMeta {
                composition_id: composition_id.clone(),
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported timeline command".into(),
        }),
    }
}
