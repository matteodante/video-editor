#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopMode {
    Loop,
    PingPong,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LottieTiming {
    pub total_frames: f64,
    pub frame_rate: f64,
    pub speed: f64,
    pub looped: bool,
    pub reversed: bool,
    pub loop_mode: LoopMode,
    pub segment_start: Option<f64>,
    pub segment_end: Option<f64>,
}

fn js_rem(a: f64, b: f64) -> f64 {
    a % b
}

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
