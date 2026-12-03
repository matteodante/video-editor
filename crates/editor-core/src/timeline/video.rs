use crate::time::{Rate, exact_speed, floor_scaled_frames, timeline_to_source_frames, to_rate};
use crate::timeline::position::{ClipTiming, clip_source_position};

#[derive(Clone, Debug, PartialEq)]
pub struct VideoClip {
    pub timing: ClipTiming,
    pub from: i64,
    pub span_from: i64,
    pub span_source_start: f64,
    pub duration_in_frames: f64,
    pub source_fps: Option<f64>,
    pub source_duration: Option<f64>,
}

pub fn source_frame(clip: &VideoClip, frame: i64, fps: f64) -> i64 {
    let t = &clip.timing;
    let local = frame - clip.span_from;
    let clip_frame = local - (clip.from - clip.span_from);
    let source_fps = clip.source_fps.unwrap_or(fps);
    let speed = t.speed.unwrap_or(1.0);
    let (source_rate, project_rate) = (to_rate(source_fps), to_rate(fps));
    let source_start = clip.span_source_start.floor().max(0.0) as i64;
    let advance = floor_scaled_frames(local, &exact_speed(speed), source_rate, project_rate);
    let needed = timeline_to_source_frames(clip.duration_in_frames, speed, fps, source_fps);
    let reverse_end = t.source_end.unwrap_or(source_start as f64 + needed).floor() as i64;
    let unclamped = if t.reversed {
        reverse_end - 1 - advance
    } else if clip_frame >= 0 {
        clip_source_position(t, clip_frame, project_rate).frame
    } else {
        source_start + advance
    };
    let at_least_0 = unclamped.max(0);
    match clip.source_duration {
        Some(d) if d.is_finite() && d > 0.0 => at_least_0.min((d.floor() as i64 - 1).max(0)),
        _ => at_least_0,
    }
}

pub fn frame_seconds(rate: Rate, frame: i64) -> f64 {
    (frame as f64 * rate.den as f64) / rate.num as f64
}

pub fn source_seconds(clip: &VideoClip, frame: i64, fps: f64) -> f64 {
    frame_seconds(
        to_rate(clip.source_fps.unwrap_or(fps)),
        source_frame(clip, frame, fps),
    )
}
