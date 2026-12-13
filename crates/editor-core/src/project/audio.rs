use super::{
    ProjectError, refuse,
    types::{AudioItem, Composition, Content, Project, Timeline, Track},
};
use crate::audio::mixer::{TrackStrip, route};
use crate::audio::{AudioClip, AudioPlan, AudioTransition, Fade, project_length};
use crate::multicam::{MulticamAudioMode, MulticamSequence};
use crate::transitions::{Window, participant_span};
use editor_types::property::PropertyId;
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct SubcompContext<'a> {
    compositions: &'a HashMap<String, Composition>,
    media: &'a HashMap<String, String>,
    project_fps: f64,
    /// The plan strip of each root track.
    root_strips: &'a HashMap<&'a str, usize>,
}

struct WalkScope<'a> {
    timeline: &'a Timeline,
    timeline_fps: f64,
    parent_offset_frames: f64,
    parent_speed: f64,
    parent_muted: bool,
    parent_volume_db: f64,
    parent_window: Option<(i64, i64)>,
    id_prefix: Option<String>,
    depth: u8,
    /// The strip of the root track this walk plays through (ignored at the root, where each track is
    /// its own strip).
    strip: usize,
}

fn qualify_id(prefix: Option<&str>, id: &str) -> String {
    match prefix {
        Some(p) => format!("{p}/{id}"),
        None => id.to_string(),
    }
}

fn collect_timeline_audio(
    ctx: SubcompContext<'_>,
    scope: WalkScope<'_>,
    clips: &mut Vec<AudioClip>,
    transitions: &mut Vec<AudioTransition>,
) {
    let WalkScope {
        timeline,
        timeline_fps,
        parent_offset_frames,
        parent_speed,
        parent_muted,
        parent_volume_db,
        parent_window,
        id_prefix,
        depth,
        strip: parent_strip,
    } = scope;
    if depth > 8 {
        return;
    }
    let root_rate = crate::time::to_rate(ctx.project_fps);
    let root_fps_exact = root_rate.num as f64 / root_rate.den as f64;
    let time_scale = if depth == 0 {
        1.0
    } else {
        ctx.project_fps / timeline_fps / parent_speed
    };
    let any_solo = timeline.tracks.iter().any(|t| t.solo);
    let mut tracks: Vec<&Track> = timeline.tracks.iter().collect();
    tracks.sort_by(|a, b| b.order.total_cmp(&a.order));

    let mut local_clips: Vec<AudioClip> = Vec::new();

    for track in tracks {
        let track_muted = parent_muted || track.muted || (any_solo && !track.solo);
        // A root track's volume is its strip's fader (automatable); nested tracks fold into the clips.
        let (track_volume, strip) = if depth == 0 {
            (
                0.0,
                ctx.root_strips.get(track.id.as_str()).copied().unwrap_or(0),
            )
        } else {
            (parent_volume_db + track.volume, parent_strip)
        };
        let fader_floor = if depth > 0 {
            track_volume
        } else if track.routing.automation.volume.is_empty() {
            track.volume
        } else {
            f64::INFINITY
        };

        for a in timeline.audio.iter().filter(|a| a.track_id == track.id) {
            if let Some(comp_id) = &a.composition_id {
                // The sound of a time-remapped composition clip is silent, as the clip's own sound is (below).
                if sounds_a_remapped_clip(timeline, a, comp_id) {
                    continue;
                }
                if let Some(comp) = ctx.compositions.get(comp_id) {
                    let outer_from = if depth == 0 {
                        a.from as f64
                    } else {
                        parent_offset_frames + (a.from as f64) * time_scale
                    };
                    let outer_end = if depth == 0 {
                        (a.from + a.duration_in_frames) as f64
                    } else {
                        parent_offset_frames + ((a.from + a.duration_in_frames) as f64) * time_scale
                    };
                    let child_speed = parent_speed * a.speed;
                    let child_fps = a.source_fps.unwrap_or(comp.fps);
                    let child_scale = ctx.project_fps / child_fps / child_speed;
                    let child_offset = outer_from - a.source_start_exact * child_scale;

                    let mut win_lo = outer_from.round() as i64;
                    let mut win_hi = outer_end.round() as i64;
                    if comp.duration_in_frames > 0 {
                        let comp_lo = child_offset.round() as i64;
                        let comp_hi = (child_offset
                            + (comp.duration_in_frames as f64) * child_scale)
                            .round() as i64;
                        win_lo = win_lo.max(comp_lo);
                        win_hi = win_hi.min(comp_hi);
                    }
                    if let Some((plo, phi)) = parent_window {
                        win_lo = win_lo.max(plo);
                        win_hi = win_hi.min(phi);
                    }
                    win_lo = win_lo.max(0);
                    if win_hi > win_lo {
                        collect_timeline_audio(
                            ctx,
                            WalkScope {
                                timeline: &comp.timeline,
                                timeline_fps: comp.fps,
                                parent_offset_frames: child_offset,
                                parent_speed: child_speed,
                                parent_muted: track_muted,
                                parent_volume_db: track_volume + a.volume,
                                parent_window: Some((win_lo, win_hi)),
                                id_prefix: Some(qualify_id(id_prefix.as_deref(), &a.id)),
                                depth: depth + 1,
                                strip,
                            },
                            clips,
                            transitions,
                        );
                    }
                }
                continue;
            }
            let mut lane = timeline
                .keyframes
                .get(&a.id)
                .map(|k| k.lane(&PropertyId::Volume).to_vec())
                .unwrap_or_default();
            if depth > 0 {
                for kf in &mut lane {
                    kf.frame *= time_scale;
                }
            }
            offset_volume_lane(&mut lane, track_volume);
            let mapped_from = if depth == 0 {
                a.from
            } else {
                (parent_offset_frames + (a.from as f64) * time_scale).round() as i64
            };
            let mapped_end = if depth == 0 {
                a.from + a.duration_in_frames
            } else {
                (parent_offset_frames + ((a.from + a.duration_in_frames) as f64) * time_scale)
                    .round() as i64
            };
            let mapped_dur = (mapped_end - mapped_from).max(1);
            local_clips.push(AudioClip {
                id: qualify_id(id_prefix.as_deref(), &a.id),
                track_id: a.track_id.clone(),
                media_id: a.media_id.clone(),
                from: mapped_from,
                duration_in_frames: mapped_dur,
                source_start: a.source_start,
                source_start_exact: a.source_start_exact,
                source_rate: crate::time::to_rate(a.source_fps.unwrap_or(timeline_fps)),
                volume_db: a.volume + track_volume,
                volume_keyframes: lane,
                fade_in: Fade::new(
                    a.fade_in.0 / parent_speed,
                    a.fade_in.1,
                    a.fade_in.2,
                    root_rate,
                ),
                fade_out: Fade::new(
                    a.fade_out.0 / parent_speed,
                    a.fade_out.1,
                    a.fade_out.2,
                    root_rate,
                ),
                muted: track_muted,
                speed: a.speed * parent_speed,
                is_reversed: a.is_reversed,
                pitch_semitones: a.effective_pitch_semitones(),
                eq: a.eq.clone(),
                ducking: a.ducking.clone(),
                strip,
                channel_map: a.channel_map.clone(),
            });
        }

        for layer in timeline.layers.iter().filter(|l| l.track_id == track.id) {
            match &layer.content {
                Content::Video {
                    clip,
                    media_id,
                    embedded_audio,
                    ..
                } => {
                    let mut lane = timeline
                        .keyframes
                        .get(&layer.id)
                        .map(|k| k.lane(&PropertyId::Volume).to_vec())
                        .unwrap_or_default();
                    let audible_level =
                        embedded_audio.volume + fader_floor > -59.9 || !lane.is_empty();
                    let speaks = !embedded_audio.muted
                        && audible_level
                        && (embedded_audio.has_src || ctx.media.contains_key(media_id));
                    if !speaks {
                        continue;
                    }
                    if depth > 0 {
                        for kf in &mut lane {
                            kf.frame *= time_scale;
                        }
                    }
                    offset_volume_lane(&mut lane, track_volume);
                    let mapped_from = if depth == 0 {
                        layer.from
                    } else {
                        (parent_offset_frames + (layer.from as f64) * time_scale).round() as i64
                    };
                    let mapped_end = if depth == 0 {
                        layer.from + layer.duration_in_frames
                    } else {
                        (parent_offset_frames
                            + ((layer.from + layer.duration_in_frames) as f64) * time_scale)
                            .round() as i64
                    };
                    let mapped_dur = (mapped_end - mapped_from).max(1);
                    let source_fps = embedded_audio.source_fps.unwrap_or(timeline_fps);
                    let audio_source_start_exact = if clip.timing.reversed {
                        if let Some(se) = clip.timing.source_end {
                            let exact_end = crate::timeline::position::exact_reversed_source_end(
                                se,
                                clip.timing.remainder,
                            );
                            let proj_rate = crate::time::to_rate(timeline_fps);
                            let src_rate = crate::time::to_rate(source_fps);
                            let rate_ratio = (src_rate.num as f64 * proj_rate.den as f64)
                                / (src_rate.den as f64 * proj_rate.num as f64).max(1.0);
                            let needed =
                                layer.duration_in_frames as f64 * embedded_audio.speed * rate_ratio;
                            (exact_end - needed).max(0.0)
                        } else {
                            embedded_audio.source_start_exact
                        }
                    } else {
                        embedded_audio.source_start_exact
                    };
                    local_clips.push(AudioClip {
                        id: qualify_id(id_prefix.as_deref(), &layer.id),
                        track_id: layer.track_id.clone(),
                        media_id: media_id.clone(),
                        from: mapped_from,
                        duration_in_frames: mapped_dur,
                        source_start: audio_source_start_exact.floor() as i64,
                        source_start_exact: audio_source_start_exact,
                        source_rate: crate::time::to_rate(source_fps),
                        volume_db: embedded_audio.volume + track_volume,
                        volume_keyframes: lane,
                        fade_in: Fade::new(
                            embedded_audio.fade_in.0 / parent_speed,
                            embedded_audio.fade_in.1,
                            embedded_audio.fade_in.2,
                            root_rate,
                        ),
                        fade_out: Fade::new(
                            embedded_audio.fade_out.0 / parent_speed,
                            embedded_audio.fade_out.1,
                            embedded_audio.fade_out.2,
                            root_rate,
                        ),
                        muted: track_muted,
                        speed: embedded_audio.speed * parent_speed,
                        is_reversed: embedded_audio.is_reversed,
                        pitch_semitones: embedded_audio.effective_pitch_semitones(),
                        eq: embedded_audio.eq.clone(),
                        ducking: embedded_audio.ducking.clone(),
                        strip,
                        channel_map: embedded_audio.channel_map.clone(),
                    });
                }
                Content::Composition {
                    id,
                    source_start,
                    speed,
                    source_fps,
                    ..
                } => {
                    // A time-remapped composition shows its pictures out of order, held or reversed; its sound is
                    // not retimed to follow, so it stays silent rather than play out of sync.
                    if crate::timeline::precomp::remaps_time(timeline, layer) {
                        continue;
                    }
                    if let Some(comp) = ctx.compositions.get(id) {
                        let outer_from = if depth == 0 {
                            layer.from as f64
                        } else {
                            parent_offset_frames + (layer.from as f64) * time_scale
                        };
                        let outer_end = if depth == 0 {
                            (layer.from + layer.duration_in_frames) as f64
                        } else {
                            parent_offset_frames
                                + ((layer.from + layer.duration_in_frames) as f64) * time_scale
                        };
                        let child_speed = parent_speed * *speed;
                        let child_fps = source_fps.unwrap_or(comp.fps);
                        let child_scale = ctx.project_fps / child_fps / child_speed;
                        let child_offset = outer_from - (*source_start as f64) * child_scale;

                        let mut win_lo = outer_from.round() as i64;
                        let mut win_hi = outer_end.round() as i64;
                        if comp.duration_in_frames > 0 {
                            let comp_lo = child_offset.round() as i64;
                            let comp_hi = (child_offset
                                + (comp.duration_in_frames as f64) * child_scale)
                                .round() as i64;
                            win_lo = win_lo.max(comp_lo);
                            win_hi = win_hi.min(comp_hi);
                        }
                        if let Some((plo, phi)) = parent_window {
                            win_lo = win_lo.max(plo);
                            win_hi = win_hi.min(phi);
                        }
                        win_lo = win_lo.max(0);
                        if win_hi > win_lo {
                            let child_scope = WalkScope {
                                timeline: &comp.timeline,
                                timeline_fps: comp.fps,
                                parent_offset_frames: child_offset,
                                parent_speed: child_speed,
                                parent_muted: track_muted,
                                parent_volume_db: track_volume,
                                parent_window: Some((win_lo, win_hi)),
                                id_prefix: Some(qualify_id(id_prefix.as_deref(), &layer.id)),
                                depth: depth + 1,
                                strip,
                            };
                            if let Ok(Some(seq)) =
                                MulticamSequence::from_layer_metadata(layer.metadata.as_ref())
                                && seq.validate().is_ok()
                            {
                                let mut mc_clips = Vec::new();
                                let mut mc_transitions = Vec::new();
                                collect_timeline_audio(
                                    ctx,
                                    child_scope,
                                    &mut mc_clips,
                                    &mut mc_transitions,
                                );
                                apply_multicam_audio(
                                    &seq,
                                    layer.from,
                                    layer.duration_in_frames,
                                    depth,
                                    parent_offset_frames,
                                    time_scale,
                                    (win_lo, win_hi),
                                    root_fps_exact,
                                    mc_clips,
                                    clips,
                                );
                            } else {
                                collect_timeline_audio(ctx, child_scope, clips, transitions);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Extend audio clip spans across cut-centered transition windows so AudioMixer's
    // equal-power crossfade has genuine audio overlap on both sides of the cut.
    for w in &timeline.windows {
        let t = &timeline.transitions[w.transition];
        let left_id = qualify_id(id_prefix.as_deref(), &t.left_clip_id);
        let right_id = qualify_id(id_prefix.as_deref(), &t.right_clip_id);
        let left_idx = local_clips.iter().position(|c| c.id == left_id);
        let right_idx = local_clips.iter().position(|c| c.id == right_id);
        let (Some(left_idx), Some(right_idx)) = (left_idx, right_idx) else {
            continue;
        };

        let mapped_start = if depth == 0 {
            w.start_frame
        } else {
            parent_offset_frames + w.start_frame * time_scale
        };
        let mapped_end = if depth == 0 {
            w.end_frame
        } else {
            parent_offset_frames + w.end_frame * time_scale
        };
        let mapped_dur = (mapped_end - mapped_start).max(1.0);

        let mapped_window = Window {
            transition: w.transition,
            start_frame: mapped_start,
            end_frame: mapped_end,
            duration_in_frames: mapped_dur,
            cut_point: if depth == 0 {
                w.cut_point
            } else {
                parent_offset_frames + w.cut_point * time_scale
            },
            left_portion: w.left_portion * time_scale,
            right_portion: w.right_portion * time_scale,
        };

        let extend_clip = |clip: &mut AudioClip| {
            let (new_from_f, new_dur_f) = participant_span(
                (clip.from as f64, clip.duration_in_frames as f64),
                &mapped_window,
            );
            let target_from = new_from_f.floor() as i64;
            let target_end = (new_from_f + new_dur_f).ceil() as i64;
            let before = (clip.from - target_from).max(0);
            let after = (target_end - (clip.from + clip.duration_in_frames)).max(0);

            let src_fps_exact = clip.source_rate.num as f64 / clip.source_rate.den as f64;
            let source_per_root = clip.speed * src_fps_exact / root_fps_exact;

            if before > 0 {
                if !clip.is_reversed {
                    let max_handle = if source_per_root > 1e-9 {
                        (clip.source_start_exact / source_per_root).floor() as i64
                    } else {
                        before
                    };
                    let actual_before = before.min(max_handle).min(clip.from.max(0));
                    if actual_before > 0 {
                        clip.from -= actual_before;
                        clip.duration_in_frames += actual_before;
                        clip.source_start_exact = (clip.source_start_exact
                            - (actual_before as f64) * source_per_root)
                            .max(0.0);
                        clip.source_start = clip.source_start_exact.floor() as i64;
                        for kf in &mut clip.volume_keyframes {
                            kf.frame += actual_before as f64;
                        }
                    }
                } else {
                    let actual_before = before.min(clip.from.max(0));
                    if actual_before > 0 {
                        clip.from -= actual_before;
                        clip.duration_in_frames += actual_before;
                        for kf in &mut clip.volume_keyframes {
                            kf.frame += actual_before as f64;
                        }
                    }
                }
            }

            if after > 0 {
                if clip.is_reversed {
                    let max_handle = if source_per_root > 1e-9 {
                        (clip.source_start_exact / source_per_root).floor() as i64
                    } else {
                        after
                    };
                    let actual_after = after.min(max_handle);
                    if actual_after > 0 {
                        clip.duration_in_frames += actual_after;
                        clip.source_start_exact = (clip.source_start_exact
                            - (actual_after as f64) * source_per_root)
                            .max(0.0);
                        clip.source_start = clip.source_start_exact.floor() as i64;
                    }
                } else {
                    clip.duration_in_frames += after;
                }
            }
        };

        extend_clip(&mut local_clips[left_idx]);
        if right_idx != left_idx {
            extend_clip(&mut local_clips[right_idx]);
        }

        let in_window =
            parent_window.is_none_or(|(lo, hi)| mapped_end > lo as f64 && mapped_start < hi as f64);
        if in_window {
            transitions.push(AudioTransition {
                id: qualify_id(id_prefix.as_deref(), &t.id),
                left_clip_id: left_id,
                right_clip_id: right_id,
                start_frame: mapped_start,
                duration_frames: mapped_dur,
            });
        }
    }

    let eff_lo = parent_window.map_or(0, |(lo, _)| lo.max(0));
    let eff_hi = parent_window.map(|(_, hi)| hi);

    for mut clip in local_clips {
        let orig_from = clip.from;
        let orig_end = clip.from + clip.duration_in_frames;
        let new_from = orig_from.max(eff_lo);
        let new_end = eff_hi.map_or(orig_end, |hi| orig_end.min(hi));
        if new_end <= new_from {
            continue;
        }
        let left_trim = (new_from - orig_from).max(0);
        let right_trim = (orig_end - new_end).max(0);
        if left_trim > 0 || right_trim > 0 {
            let src_fps_exact = clip.source_rate.num as f64 / clip.source_rate.den as f64;
            let source_per_root = clip.speed * src_fps_exact / root_fps_exact;
            if !clip.is_reversed && left_trim > 0 {
                clip.source_start_exact += (left_trim as f64) * source_per_root;
                clip.source_start = clip.source_start_exact.floor() as i64;
            } else if clip.is_reversed && right_trim > 0 {
                clip.source_start_exact += (right_trim as f64) * source_per_root;
                clip.source_start = clip.source_start_exact.floor() as i64;
            }
            clip.from = new_from;
            clip.duration_in_frames = new_end - new_from;
            clip.fade_in.frames = (clip.fade_in.frames - left_trim).max(0);
            clip.fade_out.frames = (clip.fade_out.frames - right_trim).max(0);
            if left_trim > 0 {
                for kf in &mut clip.volume_keyframes {
                    kf.frame -= left_trim as f64;
                }
            }
        }
        clips.push(clip);
    }
}

fn multicam_angle_of_clip(seq: &MulticamSequence, clip: &AudioClip) -> Option<usize> {
    let track_prefix = format!("{}-angle-track-", seq.id);
    if let Some(rest) = clip.track_id.strip_prefix(&track_prefix)
        && let Ok(idx) = rest.parse::<usize>()
    {
        return Some(idx);
    }
    let layer_prefix = format!("{}-angle-", seq.id);
    let tail = clip.id.rsplit('/').next().unwrap_or(&clip.id);
    if let Some(rest) = tail.strip_prefix(&layer_prefix)
        && let Ok(idx) = rest.parse::<usize>()
    {
        return Some(idx);
    }
    None
}

fn slice_audio_clip(
    base: &AudioClip,
    win_lo: i64,
    win_hi: i64,
    root_fps_exact: f64,
    new_id: String,
) -> Option<AudioClip> {
    let orig_from = base.from;
    let orig_end = base.from.saturating_add(base.duration_in_frames);
    let new_from = orig_from.max(win_lo);
    let new_end = orig_end.min(win_hi);
    if new_end <= new_from {
        return None;
    }
    let mut clip = base.clone();
    clip.id = new_id;
    let left_trim = (new_from - orig_from).max(0);
    let right_trim = (orig_end - new_end).max(0);
    if left_trim > 0 || right_trim > 0 {
        let src_fps_exact = clip.source_rate.num as f64 / clip.source_rate.den as f64;
        let source_per_root = clip.speed * src_fps_exact / root_fps_exact;
        if !clip.is_reversed && left_trim > 0 {
            clip.source_start_exact += (left_trim as f64) * source_per_root;
            clip.source_start = clip.source_start_exact.floor() as i64;
        } else if clip.is_reversed && right_trim > 0 {
            clip.source_start_exact += (right_trim as f64) * source_per_root;
            clip.source_start = clip.source_start_exact.floor() as i64;
        }
        clip.from = new_from;
        clip.duration_in_frames = new_end - new_from;
        clip.fade_in.frames = (clip.fade_in.frames - left_trim).max(0);
        clip.fade_out.frames = (clip.fade_out.frames - right_trim).max(0);
        if left_trim > 0 {
            for kf in &mut clip.volume_keyframes {
                kf.frame -= left_trim as f64;
            }
        }
    }
    Some(clip)
}

#[allow(clippy::too_many_arguments)]
fn apply_multicam_audio(
    seq: &MulticamSequence,
    layer_from: i64,
    layer_duration: i64,
    depth: u8,
    parent_offset_frames: f64,
    time_scale: f64,
    window: (i64, i64),
    root_fps_exact: f64,
    mc_clips: Vec<AudioClip>,
    out: &mut Vec<AudioClip>,
) {
    match seq.audio_mode {
        MulticamAudioMode::LockedAngle { angle_index } => {
            if !seq.angles.get(angle_index).is_some_and(|a| a.audio_enabled) {
                return;
            }
            for clip in mc_clips {
                if multicam_angle_of_clip(seq, &clip) == Some(angle_index) {
                    out.push(clip);
                }
            }
        }
        MulticamAudioMode::FollowVideo => {
            let Ok(segments) = seq.segments(layer_from, layer_duration) else {
                return;
            };
            let (win_lo, win_hi) = window;
            for (seg_idx, seg) in segments.iter().enumerate() {
                if !seq
                    .angles
                    .get(seg.angle_index)
                    .is_some_and(|a| a.audio_enabled)
                {
                    continue;
                }
                let seg_lo = if depth == 0 {
                    seg.from
                } else {
                    (parent_offset_frames + (seg.from as f64) * time_scale).round() as i64
                }
                .max(win_lo);
                let seg_hi = if depth == 0 {
                    seg.from.saturating_add(seg.duration_in_frames)
                } else {
                    (parent_offset_frames
                        + ((seg.from.saturating_add(seg.duration_in_frames)) as f64) * time_scale)
                        .round() as i64
                }
                .min(win_hi);
                if seg_hi <= seg_lo {
                    continue;
                }
                for clip in &mc_clips {
                    if multicam_angle_of_clip(seq, clip) == Some(seg.angle_index)
                        && let Some(sliced) = slice_audio_clip(
                            clip,
                            seg_lo,
                            seg_hi,
                            root_fps_exact,
                            format!("{}#mc{seg_idx}", clip.id),
                        )
                    {
                        out.push(sliced);
                    }
                }
            }
        }
    }
}

/// A clip's volume keyframes replace its static volume, not the volume of the nested tracks and
/// composition items around it: those are added to every keyframe, as they are to the static volume.
/// (A root track's volume is its mixer strip's fader and reaches keyframed clips there.)
fn offset_volume_lane(lane: &mut [crate::keyframes::UnifiedKeyframe], db: f64) {
    if db == 0.0 {
        return;
    }
    for kf in lane {
        if let editor_types::property::PropertyValue::Scalar(v) = &mut kf.value {
            *v += db;
        }
    }
}

impl Project {
    /// The plan's strips: root tracks (mute folding in solo), then buses in signal order. Routing that
    /// cannot be honoured is reported in `warnings` (parsing adds them to the project's warnings).
    pub fn mixer_strips(&self, warnings: &mut Vec<String>) -> Vec<crate::audio::mixer::MixStrip> {
        let any_solo = self.timeline.tracks.iter().any(|t| t.solo);
        let track_strips: Vec<TrackStrip<'_>> = self
            .timeline
            .tracks
            .iter()
            .map(|t| TrackStrip {
                id: &t.id,
                volume: t.volume,
                muted: t.muted || (any_solo && !t.solo),
                routing: &t.routing,
            })
            .collect();
        route(&track_strips, &self.timeline.audio_buses, warnings)
    }

    pub fn audio(&self) -> Result<AudioPlan, ProjectError> {
        let rate = crate::time::to_rate(self.fps);
        let mut clips = Vec::new();
        let mut transitions = Vec::new();
        let strips = self.mixer_strips(&mut Vec::new());
        let root_strips: HashMap<&str, usize> = self
            .timeline
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id.as_str(), i))
            .collect();
        collect_timeline_audio(
            SubcompContext {
                compositions: &self.compositions,
                media: &self.media,
                project_fps: self.fps,
                root_strips: &root_strips,
            },
            WalkScope {
                timeline: &self.timeline,
                timeline_fps: self.fps,
                parent_offset_frames: 0.0,
                parent_speed: 1.0,
                parent_muted: false,
                parent_volume_db: 0.0,
                parent_window: None,
                id_prefix: None,
                depth: 0,
                strip: 0,
            },
            &mut clips,
            &mut transitions,
        );
        if !self.fps.is_finite() || self.fps <= 0.0 {
            return Err(refuse(format!(
                "the project has an invalid frame rate {} frames a second",
                self.fps
            )));
        }
        let duration_in_frames = project_length(self.timeline.last_end, self.fps)
            .unwrap_or(self.timeline.last_end.max(0));
        Ok(AudioPlan {
            fps: self.fps,
            rate,
            duration_in_frames,
            master_db: self.master_bus_db,
            bus_audio_eq: self.bus_audio_eq.clone(),
            clips,
            transitions,
            strips,
        })
    }
}

/// Whether `audio`, a sound of the composition `comp_id`, belongs to (shares its link group with) a clip of that
/// composition on `timeline` whose time is remapped.
fn sounds_a_remapped_clip(timeline: &Timeline, audio: &AudioItem, comp_id: &str) -> bool {
    let Some(group) = audio.linked_group_id.as_deref() else {
        return false;
    };
    timeline.layers.iter().any(|layer| {
        layer.linked_group_id.as_deref() == Some(group)
            && matches!(&layer.content, Content::Composition { id, .. } if id == comp_id)
            && crate::timeline::precomp::remaps_time(timeline, layer)
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn a_time_remapped_composition_is_silent_and_an_unremapped_one_still_plays() {
        let project = |remap: &str, keyframes: &str| {
            let json = format!(
                r#"{{
                "schemaVersion": "2.1", "id": "p", "name": "p",
                "metadata": {{ "width": 320, "height": 180, "fps": 30 }},
                "timeline": {{
                    "tracks": [{{ "id": "t0", "order": 0 }}],
                    "items": [{{
                        "id": "inst", "trackId": "t0", "from": 0, "durationInFrames": 60,
                        "type": "composition", "compositionId": "inner",
                        "compositionWidth": 320, "compositionHeight": 180{remap}
                    }}],
                    "keyframes": [{keyframes}],
                    "compositions": [{{
                        "id": "inner", "width": 320, "height": 180, "fps": 30, "durationInFrames": 60,
                        "tracks": [{{ "id": "it0", "order": 0 }}],
                        "items": [{{
                            "id": "leaf", "trackId": "it0", "from": 0, "durationInFrames": 60,
                            "type": "audio", "mediaId": "m0"
                        }}]
                    }}]
                }}
            }}"#
            );
            Project::parse(&json).expect("parse remap project")
        };
        let plain = project("", "");
        assert_eq!(plain.audio().expect("audio").clips.len(), 1);
        let frozen = project(r#", "timeRemap": 0.5"#, "");
        assert!(frozen.audio().expect("audio").clips.is_empty());
        let ramped = project(
            "",
            r#"{"itemId": "inst", "lanes": [{"property": "timeRemap", "keyframes": [
                {"id": "a", "frame": 0, "value": 0, "easing": "linear"},
                {"id": "b", "frame": 30, "value": 1.5, "easing": "linear"}]}]}"#,
        );
        assert!(ramped.audio().expect("audio").clips.is_empty());
    }

    /// `inst` shows `inner` and `snd` is its sound (one link group); `other` plays `inner` too, unlinked. `remap` is
    /// added to `inst`.
    pub(in crate::project) fn linked_sound_project(remap: &str) -> Project {
        let json = format!(
            r#"{{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": {{ "width": 320, "height": 180, "fps": 30 }},
            "timeline": {{
                "tracks": [{{ "id": "v0", "order": 0 }}, {{ "id": "a0", "order": 1 }}, {{ "id": "a1", "order": 2 }}],
                "items": [
                    {{ "id": "inst", "trackId": "v0", "from": 0, "durationInFrames": 60, "linkedGroupId": "g1",
                       "type": "composition", "compositionId": "inner",
                       "compositionWidth": 320, "compositionHeight": 180{remap} }},
                    {{ "id": "snd", "trackId": "a0", "from": 0, "durationInFrames": 60, "linkedGroupId": "g1",
                       "type": "audio", "compositionId": "inner" }},
                    {{ "id": "other", "trackId": "a1", "from": 0, "durationInFrames": 60,
                       "type": "audio", "compositionId": "inner" }}
                ],
                "compositions": [{{
                    "id": "inner", "width": 320, "height": 180, "fps": 30, "durationInFrames": 60,
                    "tracks": [{{ "id": "it0", "order": 0 }}],
                    "items": [{{
                        "id": "leaf", "trackId": "it0", "from": 0, "durationInFrames": 60,
                        "type": "audio", "mediaId": "m0"
                    }}]
                }}]
            }}
        }}"#
        );
        Project::parse(&json).expect("parse the linked sound project")
    }

    /// The ids of the clips `p` plays, sorted.
    pub(in crate::project) fn playing(p: &Project) -> Vec<String> {
        let mut ids: Vec<String> = p
            .audio()
            .expect("audio")
            .clips
            .into_iter()
            .map(|c| c.id)
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn the_sound_of_a_time_remapped_composition_clip_is_silent_and_other_sounds_of_it_still_play() {
        assert_eq!(
            playing(&linked_sound_project("")),
            ["inst/leaf", "other/leaf", "snd/leaf"]
        );
        let remapped = linked_sound_project(r#", "timeRemap": 0.5"#);
        assert_eq!(playing(&remapped), ["other/leaf"]);
        // The link survives a save and a reload.
        let reloaded = Project::parse(&remapped.to_json().expect("save")).expect("reload");
        assert_eq!(playing(&reloaded), ["other/leaf"]);
    }

    #[test]
    fn subcomp_audio_respects_source_start_outer_trim_nested_speed_fades_keyframes_and_unique_ids()
    {
        let json = r#"{
            "schemaVersion": "2.1",
            "id": "p",
            "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "order": 0, "muted": false, "solo": false, "volume": 0 }],
                "items": [
                    {
                        "id": "inst1", "trackId": "t0", "from": 10, "durationInFrames": 30,
                        "type": "composition", "compositionId": "outer",
                        "compositionWidth": 320, "compositionHeight": 180,
                        "sourceStart": 20, "speed": 2.0
                    },
                    {
                        "id": "inst2", "trackId": "t0", "from": 50, "durationInFrames": 30,
                        "type": "composition", "compositionId": "outer",
                        "compositionWidth": 320, "compositionHeight": 180,
                        "sourceStart": 0, "speed": 1.0
                    }
                ],
                "compositions": [
                    {
                        "id": "outer", "width": 320, "height": 180, "fps": 30, "durationInFrames": 200,
                        "tracks": [{ "id": "ot0", "order": 0, "muted": false, "solo": false, "volume": 0 }],
                        "items": [{
                            "id": "mid", "trackId": "ot0", "from": 10, "durationInFrames": 120,
                            "type": "composition", "compositionId": "inner",
                            "compositionWidth": 320, "compositionHeight": 180,
                            "sourceStart": 0, "speed": 1.0
                        }]
                    },
                    {
                        "id": "inner", "width": 320, "height": 180, "fps": 30, "durationInFrames": 200,
                        "tracks": [{ "id": "it0", "order": 0, "muted": false, "solo": false, "volume": 0 }],
                        "items": [{
                            "id": "leaf", "trackId": "it0", "from": 0, "durationInFrames": 100,
                            "type": "audio", "mediaId": "m0", "sourceStart": 5, "sourceFps": 30,
                            "volume": 0, "audioFadeIn": 1.0, "audioFadeOut": 1.0
                        }],
                        "keyframes": [{
                            "itemId": "leaf",
                            "lanes": [{
                                "property": "volume",
                                "keyframes": [
                                    { "id": "k0", "frame": 0, "value": -12.0, "easing": "linear" },
                                    { "id": "k1", "frame": 60, "value": 0.0, "easing": "linear" }
                                ]
                            }]
                        }]
                    }
                ]
            }
        }"#;
        let project = Project::parse(json).expect("parse subcomp project");
        let plan = project.audio().expect("audio plan");
        assert_eq!(plan.clips.len(), 2, "two composition instances");
        assert_ne!(
            plan.clips[0].id,
            plan.clips[1].id,
            "duplicate subcomp placements must have unique hierarchical clip IDs: {:?}",
            plan.clips.iter().map(|c| &c.id).collect::<Vec<_>>()
        );

        let c1 = plan
            .clips
            .iter()
            .find(|c| c.id.starts_with("inst1/"))
            .expect("inst1 clip");
        // outer starts at root frame 10 with sourceStart=20, speed=2.0, duration=30 -> root window [10, 40).
        // mid starts at outer frame 10 -> in root frames: 10 + (10 - 20) / 2.0 = 5.
        // leaf starts at inner frame 0 (mid=10, root=5), duration 100 -> root unclipped [5, 55).
        // Clipped to inst1 window [10, 40): from=10, duration=30.
        // Left-clipped by 5 root frames at speed=2.0 -> advances source_start by 5 * 2.0 = 10 -> 5 + 10 = 15.0!
        assert_eq!(c1.from, 10, "clipped to outer start");
        assert_eq!(c1.duration_in_frames, 30, "clipped to outer duration");
        assert!(
            (c1.source_start_exact - 15.0).abs() < 1e-6,
            "left-clip should advance source_start_exact to 15.0, got {}",
            c1.source_start_exact
        );
        // fade_in was 1.0s (30f) at inner speed -> at parent_speed=2.0 it's 0.5s (15f) in root frames,
        // minus 5f left-trimmed = 10f.
        assert_eq!(
            c1.fade_in.frames, 10,
            "fade_in scaled by parent_speed and left-trim"
        );
        // volume keyframes were at 0 and 60 inner frames -> at speed 2.0 they are 0 and 30 root frames,
        // shifted by -5 root frames for left-trim -> -5.0 and 25.0.
        assert_eq!(c1.volume_keyframes.len(), 2);
        assert!(
            (c1.volume_keyframes[0].frame - (-5.0)).abs() < 1e-6
                && (c1.volume_keyframes[1].frame - 25.0).abs() < 1e-6,
            "keyframes not scaled/shifted: {:?}",
            c1.volume_keyframes
        );

        let c2 = plan
            .clips
            .iter()
            .find(|c| c.id.starts_with("inst2/"))
            .expect("inst2 clip");
        // inst2: from=50, duration=30, sourceStart=0, speed=1.0 -> window [50, 80).
        // mid starts at outer frame 10 -> root 60, leaf [60, 160) -> clipped to [60, 80).
        assert_eq!(c2.from, 60);
        assert_eq!(c2.duration_in_frames, 20);
        assert!((c2.source_start_exact - 5.0).abs() < 1e-6);
    }

    #[test]
    fn nested_track_volumes_reach_keyframed_clips_and_the_root_track_is_the_strip() {
        let json = r#"{
            "schemaVersion": "2.1", "id": "p", "name": "p",
            "metadata": { "width": 320, "height": 180, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "t0", "order": 0, "volume": -6 }],
                "items": [{
                    "id": "inst", "trackId": "t0", "from": 0, "durationInFrames": 60,
                    "type": "composition", "compositionId": "inner",
                    "compositionWidth": 320, "compositionHeight": 180
                }],
                "compositions": [{
                    "id": "inner", "width": 320, "height": 180, "fps": 30, "durationInFrames": 60,
                    "tracks": [{ "id": "it0", "order": 0, "volume": -4 }],
                    "items": [
                        { "id": "keyed", "trackId": "it0", "from": 0, "durationInFrames": 60,
                          "type": "audio", "mediaId": "m0", "volume": 3 },
                        { "id": "flat", "trackId": "it0", "from": 0, "durationInFrames": 60,
                          "type": "audio", "mediaId": "m0", "volume": 3 }
                    ],
                    "keyframes": [{ "itemId": "keyed", "lanes": [{ "property": "volume", "keyframes": [
                        { "id": "k0", "frame": 0, "value": -12.0, "easing": "linear" },
                        { "id": "k1", "frame": 30, "value": 0.0, "easing": "linear" }
                    ] }] }]
                }]
            }
        }"#;
        let plan = Project::parse(json).unwrap().audio().unwrap();
        let clip = |id: &str| plan.clips.iter().find(|c| c.id.ends_with(id)).unwrap();
        let values: Vec<f64> = clip("keyed")
            .volume_keyframes
            .iter()
            .map(|k| k.value.as_scalar().unwrap())
            .collect();
        assert_eq!(
            values,
            [-16.0, -4.0],
            "the inner track's -4 dB rides on the keyframes"
        );
        assert_eq!(clip("flat").volume_db, -1.0);
        assert_eq!(plan.strips[clip("keyed").strip].volume_db, -6.0);
        assert_eq!(plan.strips.len(), 1, "nested tracks are not strips");
    }

    #[test]
    fn cut_centered_transition_extends_audio_clip_spans_and_shifts_right_handle() {
        let make_project = |right_source_start: i64| {
            format!(
                r#"{{
                "schemaVersion": "2.1",
                "id": "p",
                "name": "p",
                "metadata": {{ "width": 320, "height": 180, "fps": 30 }},
                "timeline": {{
                    "tracks": [{{ "id": "t0", "order": 0, "muted": false, "solo": false, "volume": 0 }}],
                    "items": [
                        {{
                            "id": "v0", "trackId": "t0", "from": 0, "durationInFrames": 60,
                            "type": "video", "mediaId": "m0", "src": "a.mp4",
                            "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30,
                            "sourceStart": 0, "sourceDuration": 120, "speed": 1, "volume": 0
                        }},
                        {{
                            "id": "v1", "trackId": "t0", "from": 60, "durationInFrames": 60,
                            "type": "video", "mediaId": "m1", "src": "b.mp4",
                            "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30,
                            "sourceStart": {right_source_start}, "sourceDuration": 120, "speed": 1, "volume": 0
                        }}
                    ],
                    "transitions": [{{
                        "id": "tr0", "type": "crossfade", "presentation": "dissolve",
                        "timing": "linear", "leftClipId": "v0", "rightClipId": "v1",
                        "trackId": "t0", "durationInFrames": 30
                    }}]
                }}
            }}"#
            )
        };

        // Case 1: right clip has full pre-roll handle (sourceStart = 30, transition needs 15).
        let p = Project::parse(&make_project(30)).expect("parse");
        let plan = p.audio().expect("audio");
        assert_eq!(plan.transitions.len(), 1);
        let left = plan.clips.iter().find(|c| c.id == "v0").unwrap();
        let right = plan.clips.iter().find(|c| c.id == "v1").unwrap();
        assert_eq!((left.from, left.duration_in_frames), (0, 75));
        assert_eq!((right.from, right.duration_in_frames), (45, 75));
        assert!((right.source_start_exact - 15.0).abs() < 1e-6);

        // Case 2: right clip has partial handle (sourceStart = 5, transition wants 15).
        let p2 = Project::parse(&make_project(5)).expect("parse");
        let plan2 = p2.audio().expect("audio");
        let right2 = plan2.clips.iter().find(|c| c.id == "v1").unwrap();
        assert_eq!((right2.from, right2.duration_in_frames), (55, 65));
        assert!((right2.source_start_exact - 0.0).abs() < 1e-6);

        // Case 3: right clip has zero handle (sourceStart = 0).
        let p3 = Project::parse(&make_project(0)).expect("parse");
        let plan3 = p3.audio().expect("audio");
        let left3 = plan3.clips.iter().find(|c| c.id == "v0").unwrap();
        let right3 = plan3.clips.iter().find(|c| c.id == "v1").unwrap();
        assert_eq!((left3.from, left3.duration_in_frames), (0, 75));
        assert_eq!((right3.from, right3.duration_in_frames), (60, 60));
        assert!((right3.source_start_exact - 0.0).abs() < 1e-6);
    }

    #[test]
    fn unflattened_multicam_audio_respects_follow_video_cuts_and_locked_angle() {
        use crate::commands::Command;
        use crate::multicam::{MulticamAngle, MulticamAudioMode, MulticamSyncMethod};
        use crate::session::Session;

        let doc = r#"{
            "schemaVersion": "2.1",
            "id": "p-mc",
            "name": "Multicam Audio",
            "metadata": { "width": 640, "height": 360, "fps": 30 },
            "timeline": {
                "tracks": [{ "id": "v1", "order": 0, "visible": true }],
                "items": []
            }
        }"#;
        let mut s = Session::from_json(doc, 1).expect("open");
        s.set_media_paths([
            ("m-a".to_owned(), "/Volumes/SSD/a.mp4".to_owned()),
            ("m-b".to_owned(), "/Volumes/SSD/b.mp4".to_owned()),
        ]);
        s.apply(
            Command::CreateMulticamSequence {
                composition_id: None,
                sequence_id: "mc-seq".into(),
                item_id: "mc-clip".into(),
                track_id: "v1".into(),
                name: "Interview".into(),
                from: 0,
                duration_in_frames: 120,
                angles: vec![
                    MulticamAngle {
                        angle_index: 0,
                        label: "Cam A".into(),
                        media_id: "m-a".into(),
                        sync_offset_frames: 0,
                        source_start_frames: 10,
                        source_duration_frames: Some(300),
                        source_fps: Some(30.0),
                        audio_enabled: true,
                        confidence: None,
                    },
                    MulticamAngle {
                        angle_index: 1,
                        label: "Cam B".into(),
                        media_id: "m-b".into(),
                        sync_offset_frames: 5,
                        source_start_frames: 20,
                        source_duration_frames: Some(300),
                        source_fps: Some(30.0),
                        audio_enabled: true,
                        confidence: None,
                    },
                ],
                audio_mode: MulticamAudioMode::FollowVideo,
                sync_method: MulticamSyncMethod::Manual,
                active_angle: 0,
                replace_item_ids: Vec::new(),
            },
            None,
        )
        .expect("create multicam");

        // Record a cut at frame 60 to angle 1.
        s.apply(
            Command::SwitchMulticamAngle {
                composition_id: None,
                item_id: "mc-clip".into(),
                timeline_frame: 60,
                angle_index: Some(1),
                roll_cut_index: None,
                audio_mode: None,
            },
            None,
        )
        .expect("switch angle");

        // FollowVideo: angle 0 plays [0, 60) and angle 1 plays [60, 120) with shifted source_start.
        let follow_plan = s.project().audio().expect("follow audio");
        assert_eq!(follow_plan.clips.len(), 2, "{:?}", follow_plan.clips);
        assert_eq!(follow_plan.clips[0].media_id, "m-a");
        assert_eq!(
            (
                follow_plan.clips[0].from,
                follow_plan.clips[0].duration_in_frames
            ),
            (0, 60)
        );
        assert!((follow_plan.clips[0].source_start_exact - 10.0).abs() < 1e-6);
        assert_eq!(follow_plan.clips[1].media_id, "m-b");
        assert_eq!(
            (
                follow_plan.clips[1].from,
                follow_plan.clips[1].duration_in_frames
            ),
            (60, 60)
        );
        assert!((follow_plan.clips[1].source_start_exact - 85.0).abs() < 1e-6);

        // LockedAngle(0): only angle 0 plays continuously over [0, 120), never mixing angle 1.
        s.apply(
            Command::SwitchMulticamAngle {
                composition_id: None,
                item_id: "mc-clip".into(),
                timeline_frame: 0,
                angle_index: None,
                roll_cut_index: None,
                audio_mode: Some(MulticamAudioMode::LockedAngle { angle_index: 0 }),
            },
            None,
        )
        .expect("lock angle 0");
        let locked_plan = s.project().audio().expect("locked audio");
        assert_eq!(locked_plan.clips.len(), 1, "{:?}", locked_plan.clips);
        assert_eq!(locked_plan.clips[0].media_id, "m-a");
        assert_eq!(
            (
                locked_plan.clips[0].from,
                locked_plan.clips[0].duration_in_frames
            ),
            (0, 120)
        );
    }
}
