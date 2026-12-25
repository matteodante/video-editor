use super::items::{
    recompute_timeline_derived, restore_snapshot_item, restore_trimmed_item, set_item_from_only,
    set_item_pos, set_raw_transform,
};
use crate::commands::{ChangeKind, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::project::types::Track;
use crate::project::{Content, Project};

pub(in crate::commands) fn apply_inverse(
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
            tl.remove_extrusion(item_id);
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
            extrusion,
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
            if let Some(ext) = extrusion {
                tl.restore_extrusion(id.clone(), Some(**ext));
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
            tl.remove_extrusion(right_item_id);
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
            deleted_extrusion,
            shifted_ids,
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
            if let Some(ext) = deleted_extrusion {
                tl.restore_extrusion(id.clone(), Some(**ext));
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
        InverseOp::RestoreFit {
            composition_id,
            item_id,
            old_fit,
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
            *slot = *old_fit;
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
        InverseOp::RestoreItemEnabled {
            composition_id,
            item_id,
            old_enabled,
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
            *slot = *old_enabled;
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
        InverseOp::RestoreMarkers {
            composition_id,
            markers,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            tl.markers = markers.clone();
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Metadata,
                Vec::new(),
            ))
        }
        InverseOp::RestoreUiMeta { composition_id } => {
            let _ = timeline_mut(project, composition_id.as_deref())?;
            Ok(make_delta(
                delta_command,
                composition_id.clone(),
                ChangeKind::Metadata,
                Vec::new(),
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
    SessionDelta::with_changes(command, composition_id, vec![change], affected_item_ids)
}
