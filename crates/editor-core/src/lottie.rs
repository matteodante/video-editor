//! A Lottie item's timing, as 0.1.11 maps a timeline frame to a frame of the animation
//! (`studio/src/infrastructure/lottie/lottie-frame-provider.ts`, `mapTimelineFrameToLottieFrame`), operation for
//! operation in f64 (JavaScript's numbers), held to its answers by `tests/lottie_frame_oracle.rs`. The player takes the
//! result as an f32 (`dotlottie-rs`'s `set_frame`, as the WASM binding 0.1.11 calls does).

/// How the animation repeats while looping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopMode {
    Loop,
    PingPong,
}

/// A Lottie item's timing (`LottieItem`): the animation's frame count and rate as the item stores them, and the
/// editing controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LottieTiming {
    /// `totalFrames`, the animation's `op - ip`.
    pub total_frames: f64,
    /// `frameRate`, the animation's `fr`.
    pub frame_rate: f64,
    /// `speed` (1).
    pub speed: f64,
    /// `loop` (true).
    pub looped: bool,
    /// `reversed` (false).
    pub reversed: bool,
    /// `loopMode` (loop).
    pub loop_mode: LoopMode,
    /// `segmentStart` (0).
    pub segment_start: Option<f64>,
    /// `segmentEnd` (`totalFrames - 1`).
    pub segment_end: Option<f64>,
}

/// JavaScript's `%` on doubles (the remainder, with the dividend's sign), which Rust's `%` on f64 is.
fn js_rem(a: f64, b: f64) -> f64 {
    a % b
}

/// `mapTimelineFrameToLottieFrame`: the animation's frame at `local_frame` frames into the item, at `project_fps`.
pub fn lottie_frame(t: &LottieTiming, local_frame: f64, project_fps: f64) -> f64 {
    if t.total_frames <= 0.0 || project_fps <= 0.0 || t.frame_rate <= 0.0 {
        return 0.0;
    }
    let max_frame = t.total_frames - 1.0;
    let seg_start = 0f64.max(t.segment_start.unwrap_or(0.0).min(max_frame));
    let seg_end = seg_start.max(t.segment_end.unwrap_or(max_frame).min(max_frame));
    let seg_span = seg_end - seg_start;
    if seg_span <= 0.0 {
        return seg_start;
    }
    let elapsed = (local_frame / project_fps) * t.speed * t.frame_rate;
    let offset = if t.looped {
        match t.loop_mode {
            LoopMode::PingPong => {
                let period = seg_span * 2.0;
                let m = js_rem(js_rem(elapsed, period) + period, period);
                if m <= seg_span { m } else { period - m }
            }
            LoopMode::Loop => {
                let frame_count = seg_span + 1.0;
                js_rem(js_rem(elapsed, frame_count) + frame_count, frame_count)
            }
        }
    } else {
        0f64.max(elapsed.min(seg_span))
    };
    let frame = if t.reversed {
        seg_end - offset
    } else {
        seg_start + offset
    };
    seg_start.max(frame.min(seg_end))
}
