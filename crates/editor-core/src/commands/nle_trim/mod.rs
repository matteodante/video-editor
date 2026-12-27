//! Editorial edits the session owns as single undo steps: three- and four-point
//! insert and overwrite, and ripple, roll, slip and slide trims.
//!
//! A command plans its result on a [`Draft`], which holds owned copies of every
//! item on the tracks the command may touch. Planning validates and clamps
//! everything first, so a rejected command leaves the timeline as it was.
//! [`commit`] then writes the draft back and records an [`NleUndo`]. The undo
//! holds `(id, old_from)` for items that only moved, and full copies of items
//! whose timing changed. Removed items are copied too. It also lists the ids the
//! command created, the old keyframes of every id whose keyframes changed, and the
//! old transitions when they changed.
//!
//! Keyframes count from an item's start, so a piece whose content moved earlier
//! (a head trim, or a right half) carries its item's keyframes moved back as far.
//! The transition at a cut item's end moves to the piece that ends there, and the
//! transitions of every changed item are repaired: a transition whose clip was
//! removed rejoins an adjacent visual clip when one fits, one longer than its
//! clips or their available media handles allows shortens, and one that can no
//! longer hold is dropped and reported in `transitionBreakages`.
//!
//! A slide stops before a transition of the slid clips or their neighbours no
//! longer fits its clips, and before a neighbour's keyframe leaves its clip or
//! enters a transition. Between pieces of one take (the caller's `origin_ids`)
//! it also slips the slid clips, so the picture runs on across both cuts.
//!
//! Units: `from`, durations, `record_in`/`record_out` and every trim `delta`
//! except slip's are timeline frames of the edited composition.
//! `source_in`/`source_out`, `source_duration`, `media_durations` and the slip
//! `delta` are source frames at the media's own frame rate.

mod draft;
mod editorial;
#[cfg(test)]
mod interchange_tests;
mod plans;
mod slide;
#[cfg(test)]
mod tests;
mod transitions;
mod types;
mod window;

pub use editorial::{RateStretchRippleMode, RateStretchTarget};
pub use slide::slide_preview_bounds;
pub use types::{
    AttachedCaption, EditArgs, EditNewTrack, EditSource, EditSourceKind, FitMode, RollPair,
    SplitCut, SplitGroups, TrimEdge,
};

pub(crate) use transitions::NleUndo;

pub(super) use editorial::scale_item_keyframes;
pub(super) use transitions::{repair_cut_transitions, repair_timeline_transitions};
pub(super) use types::FRAME_LIMIT;
pub(super) use window::{retime_composition, retime_video};

use num_traits::Signed;
use std::collections::{BTreeMap, HashMap};

use draft::{
    IdAlloc, effective_linked_items, effective_locked_tracks, effective_origin_ids,
    effective_roll_pairs, effective_sync_locked_tracks, item_track,
};
use plans::{
    EdgeTrimRequest, EditMode, MemberRequest, RippleRequest, RollRequest, SplitItemsRequest,
    plan_edge_trim, plan_edit, plan_ripple, plan_roll, plan_slip, plan_split_items,
};
use slide::plan_slide;
use transitions::commit;
use types::{Ctx, MAX_SAFE_INTEGER, floor_i64, frac, invalid, known_length, not_found, rate_of};
use window::{set_video_frames, video_window, write_video_reversed, write_video_start};

use super::timeline::recompute_timeline_derived;
use super::{Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::project::{EmbeddedAudio, Project};
use crate::time::{Fraction, nearest_fraction};
use crate::timeline::position::clip_source_base;
use crate::timeline::video::VideoClip;

// ---------------------------------------------------------------------------
// Session entry points
// ---------------------------------------------------------------------------

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let composition_id = cmd.composition_id().map(str::to_owned);
    let fps = match composition_id.as_deref() {
        Some(cid) => project
            .compositions
            .get(cid)
            .map(|c| c.fps)
            .ok_or_else(|| not_found(format!("composition `{cid}`")))?,
        None => project.fps,
    };
    let compositions: HashMap<String, (f64, i64)> = project
        .compositions
        .iter()
        .map(|(id, c)| (id.clone(), (c.fps, c.duration_in_frames)))
        .collect();
    let ctx = Ctx {
        rate: rate_of(fps, "the composition fps")?,
        fps,
        compositions: &compositions,
    };
    let tl = timeline_mut(project, composition_id.as_deref())?;
    let no_splits = BTreeMap::new();
    let draft = match cmd {
        Command::InsertEdit(args) => plan_edit(tl, EditMode::Insert, args, ctx)?,
        Command::OverwriteEdit(args) => plan_edit(tl, EditMode::Overwrite, args, ctx)?,
        Command::RippleTrim {
            item_id,
            edge,
            delta: frames,
            linked_item_ids,
            linked_selection,
            sync_locked_track_ids,
            locked_track_ids,
            split_ids,
            split_group_ids,
            media_durations,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = if *linked_selection {
                effective_linked_items(tl, item_id, linked_item_ids, &locked, true)
            } else {
                Vec::new()
            };
            let sync_locked = effective_sync_locked_tracks(tl, sync_locked_track_ids, &locked, &[]);
            plan_ripple(
                tl,
                &RippleRequest {
                    item_id,
                    edge: *edge,
                    delta: *frames,
                    linked: &linked,
                    sync_locked: &sync_locked,
                    locked: &locked,
                    split_groups: split_group_ids.as_ref(),
                    media: media_durations,
                },
                ctx,
                IdAlloc::new(tl, split_ids),
            )?
        }
        Command::RollTrim {
            left_item_id,
            right_item_id,
            delta: frames,
            linked_edits,
            linked_selection,
            locked_track_ids,
            media_durations,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let owned_pairs = if *linked_selection {
                effective_roll_pairs(tl, left_item_id, right_item_id, linked_edits, &locked)
            } else {
                vec![(left_item_id.clone(), right_item_id.clone())]
            };
            let pairs: Vec<(&str, &str)> = owned_pairs
                .iter()
                .map(|(l, r)| (l.as_str(), r.as_str()))
                .collect();
            plan_roll(
                tl,
                &RollRequest {
                    pairs,
                    delta: *frames,
                    locked: &locked,
                    media: media_durations,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::SlipTrim {
            item_id,
            delta: frames,
            linked_item_ids,
            linked_selection,
            locked_track_ids,
            media_durations,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = if *linked_selection {
                effective_linked_items(tl, item_id, linked_item_ids, &locked, false)
            } else {
                Vec::new()
            };
            plan_slip(
                tl,
                &MemberRequest {
                    item_id,
                    delta: *frames,
                    linked: &linked,
                    locked: &locked,
                    media: media_durations,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::SlideTrim {
            item_id,
            delta: frames,
            linked_item_ids,
            linked_selection,
            locked_track_ids,
            media_durations,
            origin_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = if *linked_selection {
                effective_linked_items(tl, item_id, linked_item_ids, &locked, true)
            } else {
                Vec::new()
            };
            let origins = effective_origin_ids(tl, origin_ids);
            plan_slide(
                tl,
                &MemberRequest {
                    item_id,
                    delta: *frames,
                    linked: &linked,
                    locked: &locked,
                    media: media_durations,
                },
                &origins,
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::SplitItems {
            cuts,
            locked_track_ids,
            split_group_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            plan_split_items(
                tl,
                &SplitItemsRequest {
                    cuts,
                    locked: &locked,
                    split_groups: split_group_ids.as_ref(),
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::EdgeTrim {
            item_id,
            edge,
            delta: frames,
            linked_item_ids,
            locked_track_ids,
            break_transition_ids,
            attached_captions,
            media_durations,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = resolve_linked_items(tl, item_id, linked_item_ids.as_deref(), &locked)?;
            plan_edge_trim(
                tl,
                &EdgeTrimRequest {
                    item_id,
                    edge: *edge,
                    delta: *frames,
                    linked: &linked,
                    locked: &locked,
                    break_transitions: break_transition_ids,
                    attached_captions,
                    media: media_durations,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::InsertFreezeFrame {
            item_id,
            frame,
            freeze_duration,
            freeze_item_id,
            right_item_id,
            media_id,
            source_width,
            source_height,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            editorial::plan_insert_freeze_frame(
                tl,
                &editorial::InsertFreezeFrameRequest {
                    item_id,
                    frame: *frame,
                    freeze_duration: *freeze_duration,
                    freeze_item_id,
                    right_item_id,
                    media_id,
                    source_width: *source_width,
                    source_height: *source_height,
                    locked: &locked,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::JoinItems {
            groups,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            editorial::plan_join_items(tl, groups, &locked, ctx, IdAlloc::new(tl, &no_splits))?
        }
        Command::RateStretch {
            targets,
            ripple_mode,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            editorial::plan_rate_stretch(
                tl,
                targets,
                *ripple_mode,
                &locked,
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::SetSpeedCurve {
            item_id,
            keys,
            linked_item_ids,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let linked = resolve_linked_items(tl, item_id, linked_item_ids.as_deref(), &locked)?;
            editorial::plan_set_speed_curve(
                tl,
                &editorial::SetSpeedCurveRequest {
                    item_id,
                    keys: keys.as_deref(),
                    linked: &linked,
                    locked: &locked,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::RippleDeleteItems {
            item_ids,
            sync_locked_track_ids,
            locked_track_ids,
            linked_selection,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let sync_locked = effective_sync_locked_tracks(tl, sync_locked_track_ids, &locked, &[]);
            editorial::plan_ripple_delete_items(
                tl,
                &editorial::RippleDeleteItemsRequest {
                    item_ids,
                    sync_locked: &sync_locked,
                    locked: &locked,
                    linked_selection: *linked_selection,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        Command::CloseGap {
            track_id,
            frame,
            sync_locked_track_ids,
            locked_track_ids,
            ..
        } => {
            let locked = effective_locked_tracks(tl, locked_track_ids);
            let sync_locked = effective_sync_locked_tracks(tl, sync_locked_track_ids, &locked, &[]);
            editorial::plan_close_gap(
                tl,
                &editorial::CloseGapRequest {
                    track_id,
                    frame: *frame,
                    sync_locked: &sync_locked,
                    locked: &locked,
                },
                ctx,
                IdAlloc::new(tl, &no_splits),
            )?
        }
        other => {
            return Err(invalid(format!(
                "`{}` is not an editorial command",
                other.catalog_name()
            )));
        }
    };
    let (undo, breakages) = commit(tl, draft, ctx);
    recompute_timeline_derived(tl);
    undo.fill(delta);
    delta.transition_breakages = breakages;
    delta.split_origins = undo.split_origins.clone();
    Ok(InverseOp::RestoreNleEdit {
        composition_id,
        undo: Box::new(undo),
    })
}

fn resolve_linked_items(
    tl: &crate::project::Timeline,
    item_id: &str,
    linked_item_ids: Option<&[String]>,
    locked: &[String],
) -> Result<Vec<String>, SessionError> {
    match linked_item_ids {
        Some(explicit) => {
            let mut out = Vec::with_capacity(explicit.len());
            for id in explicit {
                let track = item_track(tl, id)?;
                if !locked.iter().any(|l| l == &track) {
                    out.push(id.clone());
                }
            }
            Ok(out)
        }
        None => Ok(effective_linked_items(tl, item_id, &[], locked, true)),
    }
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let InverseOp::RestoreNleEdit {
        composition_id,
        undo,
    } = inv
    else {
        return Err(invalid("not an editorial inverse"));
    };
    let tl = timeline_mut(project, composition_id.as_deref())?;
    undo.restore(tl);
    recompute_timeline_derived(tl);
    let mut delta = SessionDelta::for_command(delta_command, composition_id.clone());
    undo.fill(&mut delta);
    Ok(delta)
}

fn signed_source_delta(delta: f64, id: &str) -> Result<Fraction, SessionError> {
    if !delta.is_finite() || delta.abs() > FRAME_LIMIT as f64 {
        return Err(invalid(format!(
            "clip `{id}` sourceStartDelta {delta} is out of range"
        )));
    }
    if delta == 0.0 {
        return Ok(Fraction::zero());
    }
    let mag = nearest_fraction(delta.abs(), MAX_SAFE_INTEGER);
    Ok(if delta < 0.0 {
        Fraction::zero().sub(&mag)
    } else {
        mag
    })
}

/// Updates a video clip's exact source window for `Command::TrimItem` using the shared
/// `window` clock and writers. Rejects unsafe edits before mutating `clip` or `embedded_audio`.
pub(super) fn trim_video(
    clip: &mut VideoClip,
    embedded_audio: &mut EmbeddedAudio,
    id: &str,
    fps: f64,
    old_frames: i64,
    new_frames: i64,
    source_start_delta: f64,
) -> Result<(), SessionError> {
    if new_frames == old_frames && source_start_delta == 0.0 {
        return Ok(());
    }
    if new_frames > FRAME_LIMIT {
        return Err(invalid(format!(
            "clip `{id}` duration {new_frames} exceeds frame limit {FRAME_LIMIT}"
        )));
    }
    let rate = rate_of(fps, "the composition fps")?;
    let window = video_window(clip, rate, id)?;
    let constant_curve_speed = match window.curve {
        Some(curve) => match curve.constant_speed() {
            Some(speed) => Some(speed),
            None => {
                return Err(invalid(format!(
                    "clip `{id}` has a speed curve; use `edgeTrim` or `slipTrim` instead of `trimItem`"
                )));
            }
        },
        None => None,
    };
    let delta = signed_source_delta(source_start_delta, id)?;
    let step = window.step_at(0);
    if !step.num.is_positive() {
        return Err(invalid(format!("clip `{id}` has speed too small to edit")));
    }
    let has_explicit_end = clip.timing.source_end.is_some();
    let mut next_clip = clip.clone();
    let mut next_audio = embedded_audio.clone();
    if let Some(const_speed) = constant_curve_speed {
        next_clip.timing.speed = Some(const_speed);
        next_clip.timing.speed_curve = None;
        next_audio.speed = const_speed;
    }
    if window.reversed {
        let old_bottom = window.anchor.sub(&step.mul(&frac(old_frames)));
        let delta_frames = frac(new_frames).sub(&frac(old_frames));
        let next_end = window.anchor.add(&delta).add(&step.mul(&delta_frames));
        let next_bottom = next_end.sub(&step.mul(&frac(new_frames)));
        let last_pos = next_end.sub(&step.mul(&frac(new_frames - 1)));
        if !next_end.num.is_positive() || (next_bottom < old_bottom && !last_pos.num.is_positive())
        {
            return Err(invalid(format!(
                "clip `{id}` would start before source frame 0"
            )));
        }
        if next_end > window.anchor
            && let Some(len) = known_length(clip.source_duration)
            && next_end.sub(&frac(len)).num.is_positive()
        {
            return Err(invalid(format!(
                "clip `{id}` would extend past media duration"
            )));
        }
        write_video_reversed(
            &mut next_clip,
            &mut next_audio,
            &next_end,
            &step,
            new_frames,
        )?;
        if !has_explicit_end {
            let inferred = clip_source_base(&next_clip.timing)
                .checked_add(floor_i64(&step.mul(&frac(new_frames)))?)
                .ok_or_else(|| invalid("sourceEnd overflows i64"))?;
            if next_clip.timing.remainder.is_none()
                && next_clip.timing.source_end == Some(inferred as f64)
            {
                next_clip.timing.source_end = None;
            }
        }
    } else {
        let start = window.anchor.add(&delta);
        if start.num.is_negative() {
            return Err(invalid(format!(
                "clip `{id}` would start before source frame 0"
            )));
        }
        if let Some(len) = known_length(clip.source_duration)
            && start >= frac(len)
        {
            return Err(invalid(format!(
                "clip `{id}` would start past media duration"
            )));
        }
        write_video_start(&mut next_clip, &mut next_audio, &start)?;
        set_video_frames(&mut next_clip, &start, &step, new_frames)?;
        if !has_explicit_end {
            next_clip.timing.source_end = None;
        }
    }
    *clip = next_clip;
    *embedded_audio = next_audio;
    Ok(())
}
