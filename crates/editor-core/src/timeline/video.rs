//! Which source frame a video clip shows at a timeline frame, and its time (0.1.11's
//! `resolveVideoRenderSourceTimeSeconds`, `studio/src/runtime/renderer/render-span.ts`): from the clip's own first frame
//! the one mapping's frame (`crate::timeline::position::clip_source_position`: its speed curve or constant speed, the
//! cut's remainder), before it (a transition's pre-roll) the span's constant speed from its source start, a reversed
//! clip counted back from its end; then held at 0 and at the source's last frame, and asked for at that frame's own
//! start time. Held to 0.1.11's frames by `v2/gates/m1-video` (clips whose frames carry their index).

use crate::time::{Rate, exact_speed, floor_scaled_frames, timeline_to_source_frames, to_rate};
use crate::timeline::position::{ClipTiming, clip_source_position};

/// A video clip as the source-time arithmetic reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoClip {
    /// The mapping's view of the clip (source start, rate, speed, curve, remainder, reversal, duration).
    pub timing: ClipTiming,
    /// The item's `from`.
    pub from: i64,
    /// The span's start (the item's own `from`, or a transition's earlier start) and source start
    /// (`sourceStart ?? trimStart ?? offset ?? 0`).
    pub span_from: i64,
    pub span_source_start: f64,
    /// `durationInFrames`, `sourceFps` (`None`: the project's), `sourceDuration`.
    pub duration_in_frames: f64,
    pub source_fps: Option<f64>,
    pub source_duration: Option<f64>,
}

/// The source frame the clip shows at the timeline's `frame` in a project of `fps` frames a second.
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

/// `frameToSeconds`: a frame's own start time at `rate`.
pub fn frame_seconds(rate: Rate, frame: i64) -> f64 {
    (frame as f64 * rate.den as f64) / rate.num as f64
}

/// The source time the clip shows at the timeline's `frame` (`resolveVideoRenderSourceTimeSeconds`).
pub fn source_seconds(clip: &VideoClip, frame: i64, fps: f64) -> f64 {
    frame_seconds(
        to_rate(clip.source_fps.unwrap_or(fps)),
        source_frame(clip, frame, fps),
    )
}
