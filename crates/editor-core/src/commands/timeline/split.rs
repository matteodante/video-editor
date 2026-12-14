use crate::commands::SessionError;
use crate::commands::nle_trim;
use crate::project::{Content, Timeline};
use crate::time::to_rate;
use crate::timeline::video::VideoClip;

/// Fade defaults matching the project reader (`audioFade*`, `audioFade*Curve`, `audioFade*CurveX`).
pub(super) const NO_AUDIO_FADE: (f64, f64, f64) = (0.0, 0.0, 0.52);

pub(super) struct SplitSpanRestore {
    pub(super) old_duration: i64,
    pub(super) old_clip: Option<Box<VideoClip>>,
    pub(super) old_audio_speed: Option<f64>,
    pub(super) old_embedded_audio_source_start: Option<f64>,
    pub(super) old_origin_id: Option<String>,
    pub(super) full_span: (i64, i64),
}

pub(super) fn split_item(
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
            nle_trim::retime_video(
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
            nle_trim::retime_video(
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
