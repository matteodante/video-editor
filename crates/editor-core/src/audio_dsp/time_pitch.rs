use std::f64::consts::PI;

pub fn reverse_stereo(interleaved: &mut [f32]) {
    let frames = interleaved.len() / 2;
    for i in 0..(frames / 2) {
        let j = frames - 1 - i;
        interleaved.swap(i * 2, j * 2);
        interleaved.swap(i * 2 + 1, j * 2 + 1);
    }
}

pub fn stretch_and_pitch_stereo(input: &[f32], speed: f64, pitch_semitones: f64) -> Vec<f32> {
    let in_frames = input.len() / 2;
    if in_frames == 0 {
        return Vec::new();
    }
    let speed = speed.clamp(0.1, 16.0);
    let pitch_ratio = 2f64.powf(pitch_semitones.clamp(-24.0, 24.0) / 12.0);
    if (speed - 1.0).abs() < 1e-5 && (pitch_ratio - 1.0).abs() < 1e-5 {
        return input.to_vec();
    }

    let wsola_rate = speed / pitch_ratio;
    let stretched = if (wsola_rate - 1.0).abs() < 1e-5 {
        input.to_vec()
    } else {
        wsola_time_scale(input, wsola_rate)
    };

    if (pitch_ratio - 1.0).abs() < 1e-5 {
        return stretched;
    }
    resample_cubic_hermite(
        &stretched,
        pitch_ratio,
        ((in_frames as f64 / speed).round() as usize).max(1),
    )
}

fn wsola_time_scale(input: &[f32], rate: f64) -> Vec<f32> {
    let in_frames = input.len() / 2;
    let target_frames = ((in_frames as f64 / rate).round() as usize).max(1);
    if in_frames < 64 {
        return resample_cubic_hermite(input, rate, target_frames);
    }

    let win = (960usize).min((in_frames / 2) & !1).max(64);
    let syn_hop = win / 2;
    let tolerance = (win / 2).min(480);

    let hann: Vec<f32> = (0..win)
        .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f64 / win as f64).cos()) as f32)
        .collect();

    let mut out = vec![0.0_f32; (target_frames + win) * 2];
    let mut norm = vec![0.0_f32; target_frames + win];

    let first_len = win.min(in_frames);
    for i in 0..first_len {
        let w = if i < syn_hop { 1.0 } else { hann[i] };
        out[i * 2] += input[i * 2] * w;
        out[i * 2 + 1] += input[i * 2 + 1] * w;
        norm[i] += w;
    }

    let mut out_pos = syn_hop;
    let mut prev_chosen = 0usize;

    while out_pos < target_frames {
        let natural_pos = prev_chosen + syn_hop;
        let ideal_in = ((out_pos as f64) * rate).round() as isize;
        let search_lo = (ideal_in - tolerance as isize).max(0) as usize;
        let search_hi =
            ((ideal_in + tolerance as isize) as usize).min(in_frames.saturating_sub(win));

        let chosen = if search_hi <= search_lo || natural_pos + syn_hop > in_frames {
            search_lo.min(in_frames.saturating_sub(win))
        } else {
            let cmp_len = syn_hop.min(in_frames.saturating_sub(natural_pos)).min(256);
            let mut best_pos = search_lo;
            let mut best_score = f64::NEG_INFINITY;
            for cand in (search_lo..=search_hi).step_by(2) {
                let mut dot = 0.0_f64;
                let mut e1 = 1e-12_f64;
                let mut e2 = 1e-12_f64;
                for k in (0..cmp_len).step_by(2) {
                    let a =
                        (input[(natural_pos + k) * 2] + input[(natural_pos + k) * 2 + 1]) as f64;
                    let b = (input[(cand + k) * 2] + input[(cand + k) * 2 + 1]) as f64;
                    dot += a * b;
                    e1 += a * a;
                    e2 += b * b;
                }
                let score = dot / (e1 * e2).sqrt();
                if score > best_score {
                    best_score = score;
                    best_pos = cand;
                }
            }
            best_pos
        };

        let avail = win.min(in_frames.saturating_sub(chosen));
        for i in 0..avail {
            let w = hann[i];
            let oi = out_pos + i;
            if oi >= target_frames + win {
                break;
            }
            out[oi * 2] += input[(chosen + i) * 2] * w;
            out[oi * 2 + 1] += input[(chosen + i) * 2 + 1] * w;
            norm[oi] += w;
        }
        prev_chosen = chosen;
        out_pos += syn_hop;
    }

    for i in 0..target_frames {
        let d = norm[i];
        if d > 1e-6 {
            out[i * 2] /= d;
            out[i * 2 + 1] /= d;
        }
    }
    out.truncate(target_frames * 2);
    out
}

const STREAM_WSOLA_WIN: usize = 960;
const STREAM_WSOLA_SYN_HOP: usize = STREAM_WSOLA_WIN / 2;
const STREAM_WSOLA_TOLERANCE: usize = 480;
const STREAM_WSOLA_CMP: usize = 256;

/// Persistent streaming WSOLA time-stretcher + cubic-Hermite pitch resampler for stereo audio.
/// Maintains a sliding input buffer and overlap-add tail across consecutive blocks so continuous
/// playback produces click-free output without per-block resets or backward container seeks.
pub struct StreamingTimePitch {
    pitch_ratio: f64,
    wsola_rate: f64,
    use_wsola: bool,
    use_resample: bool,
    hann: Vec<f32>,
    w_in: Vec<f32>,
    w_in_origin: u64,
    w_started: bool,
    w_eof: bool,
    w_prev_chosen: i64,
    w_out_produced: u64,
    w_ola_tail: Vec<f32>,
    r_in: Vec<f32>,
    r_in_origin: i64,
    r_pos: f64,
    r_eof: bool,
    out: Vec<f32>,
    out_read: usize,
}

impl StreamingTimePitch {
    pub fn new(speed: f64, pitch_semitones: f64) -> Self {
        let speed = speed.clamp(0.1, 16.0);
        let pitch_ratio = 2f64.powf(pitch_semitones.clamp(-24.0, 24.0) / 12.0);
        let wsola_rate = speed / pitch_ratio;
        let use_wsola = (wsola_rate - 1.0).abs() >= 1e-5;
        let use_resample = (pitch_ratio - 1.0).abs() >= 1e-5;
        let hann: Vec<f32> = (0..STREAM_WSOLA_WIN)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f64 / STREAM_WSOLA_WIN as f64).cos()) as f32)
            .collect();
        Self {
            pitch_ratio,
            wsola_rate,
            use_wsola,
            use_resample,
            hann,
            w_in: Vec::new(),
            w_in_origin: 0,
            w_started: false,
            w_eof: false,
            w_prev_chosen: 0,
            w_out_produced: 0,
            w_ola_tail: vec![0.0_f32; STREAM_WSOLA_SYN_HOP * 2],
            r_in: Vec::new(),
            r_in_origin: 0,
            r_pos: 0.0,
            r_eof: false,
            out: Vec::new(),
            out_read: 0,
        }
    }

    pub fn reset(&mut self) {
        self.w_in.clear();
        self.w_in_origin = 0;
        self.w_started = false;
        self.w_eof = false;
        self.w_prev_chosen = 0;
        self.w_out_produced = 0;
        self.w_ola_tail.fill(0.0);
        self.r_in.clear();
        self.r_in_origin = 0;
        self.r_pos = 0.0;
        self.r_eof = false;
        self.out.clear();
        self.out_read = 0;
    }

    pub fn available_frames(&self) -> usize {
        (self.out.len() / 2).saturating_sub(self.out_read)
    }

    /// Sizes the buffers for input pushed and output popped at most `chunk_frames` at a time, so that
    /// streaming never grows them (each holds what it has not dropped yet, under 4096 frames, plus one
    /// push's worth at its own rate).
    pub fn reserve(&mut self, chunk_frames: usize) {
        let speed = self.wsola_rate * self.pitch_ratio;
        let at = |rate: f64| (chunk_frames as f64 / rate.min(1.0)).ceil() as usize;
        let w_in = 2 * chunk_frames + 4096 + STREAM_WSOLA_WIN;
        let r_in = chunk_frames + 4096 + at(self.wsola_rate);
        let out = 2 * chunk_frames + 4096 + at(speed);
        self.w_in.reserve(w_in * 2);
        self.r_in.reserve(r_in * 2);
        self.out.reserve(out * 2);
    }

    pub fn push_input(&mut self, interleaved: &[f32]) {
        let frames = interleaved.len() / 2;
        if frames == 0 {
            return;
        }
        let slice = &interleaved[..frames * 2];
        if self.use_wsola {
            self.w_in.extend_from_slice(slice);
            self.pump_wsola();
        } else if self.use_resample {
            self.r_in.extend_from_slice(slice);
        } else {
            self.out.extend_from_slice(slice);
        }
        if self.use_resample {
            self.pump_resample();
        }
    }

    pub fn finish(&mut self) {
        if self.use_wsola && !self.w_eof {
            self.w_eof = true;
            self.pump_wsola();
        }
        if self.use_resample && !self.r_eof {
            self.r_eof = true;
            self.pump_resample();
        }
    }

    pub fn pop_output(&mut self, dst_interleaved: &mut [f32]) -> usize {
        let want = dst_interleaved.len() / 2;
        if want == 0 {
            return 0;
        }
        let avail = self.available_frames();
        let take = want.min(avail);
        if take > 0 {
            let src_start = self.out_read * 2;
            dst_interleaved[..take * 2].copy_from_slice(&self.out[src_start..src_start + take * 2]);
            self.out_read += take;
            if self.out_read * 2 >= self.out.len() {
                self.out.clear();
                self.out_read = 0;
            } else if self.out_read >= 4096 {
                self.out.drain(..self.out_read * 2);
                self.out_read = 0;
            }
        }
        if take < want {
            dst_interleaved[take * 2..want * 2].fill(0.0);
        }
        take
    }

    #[inline]
    fn push_wsola_sample(&mut self, l: f32, r: f32) {
        if self.use_resample {
            self.r_in.push(l);
            self.r_in.push(r);
        } else {
            self.out.push(l);
            self.out.push(r);
        }
    }

    fn pump_wsola(&mut self) {
        if !self.w_started {
            let in_frames = self.w_in.len() / 2;
            if !self.w_eof && in_frames < STREAM_WSOLA_WIN {
                return;
            }
            if in_frames == 0 {
                return;
            }
            if self.w_eof && in_frames < STREAM_WSOLA_WIN {
                let scaled = wsola_time_scale(&self.w_in, self.wsola_rate);
                let produced = scaled.len() / 2;
                if self.use_resample {
                    self.r_in.extend_from_slice(&scaled);
                } else {
                    self.out.extend_from_slice(&scaled);
                }
                self.w_out_produced += produced as u64;
                self.w_started = true;
                self.w_in.clear();
                return;
            }
            for i in 0..STREAM_WSOLA_SYN_HOP {
                self.push_wsola_sample(self.w_in[i * 2], self.w_in[i * 2 + 1]);
            }
            for i in 0..STREAM_WSOLA_SYN_HOP {
                let idx = STREAM_WSOLA_SYN_HOP + i;
                let w = self.hann[idx];
                self.w_ola_tail[i * 2] = self.w_in[idx * 2] * w;
                self.w_ola_tail[i * 2 + 1] = self.w_in[idx * 2 + 1] * w;
            }
            self.w_prev_chosen = self.w_in_origin as i64;
            self.w_out_produced = STREAM_WSOLA_SYN_HOP as u64;
            self.w_started = true;
        }

        loop {
            let in_frames = self.w_in.len() / 2;
            let origin = self.w_in_origin as i64;
            let in_end = origin + in_frames as i64;
            let target_total = ((in_end as f64) / self.wsola_rate).round().max(0.0) as u64;
            if self.w_eof && (self.w_out_produced >= target_total || in_frames == 0) {
                break;
            }

            let ideal_abs = (self.w_out_produced as f64 * self.wsola_rate).round() as i64;
            let natural_abs = self.w_prev_chosen + STREAM_WSOLA_SYN_HOP as i64;
            let search_lo_abs = (ideal_abs - STREAM_WSOLA_TOLERANCE as i64).max(origin);
            let search_hi_abs = ideal_abs + STREAM_WSOLA_TOLERANCE as i64;
            let need_end = (search_hi_abs + STREAM_WSOLA_WIN as i64)
                .max(natural_abs + STREAM_WSOLA_CMP as i64);

            if !self.w_eof && in_end < need_end {
                break;
            }

            let max_start_abs = (in_end - STREAM_WSOLA_WIN as i64).max(origin);
            let lo = search_lo_abs.min(max_start_abs);
            let hi = search_hi_abs.min(max_start_abs);

            let chosen_abs = if hi <= lo
                || natural_abs < origin
                || natural_abs + STREAM_WSOLA_CMP as i64 > in_end
                || in_frames < STREAM_WSOLA_CMP
            {
                lo
            } else {
                let nat_local = (natural_abs - origin) as usize;
                let lo_local = (lo - origin) as usize;
                let hi_local = (hi - origin) as usize;
                let cmp_len = STREAM_WSOLA_CMP
                    .min(in_frames.saturating_sub(nat_local))
                    .min(in_frames.saturating_sub(hi_local));
                let mut best_local = lo_local;
                let mut best_score = f64::NEG_INFINITY;
                for cand in (lo_local..=hi_local).step_by(2) {
                    let mut dot = 0.0_f64;
                    let mut e1 = 1e-12_f64;
                    let mut e2 = 1e-12_f64;
                    for k in (0..cmp_len).step_by(2) {
                        let a = (self.w_in[(nat_local + k) * 2]
                            + self.w_in[(nat_local + k) * 2 + 1])
                            as f64;
                        let b = (self.w_in[(cand + k) * 2] + self.w_in[(cand + k) * 2 + 1]) as f64;
                        dot += a * b;
                        e1 += a * a;
                        e2 += b * b;
                    }
                    let score = dot / (e1 * e2).sqrt();
                    if score > best_score {
                        best_score = score;
                        best_local = cand;
                    }
                }
                origin + best_local as i64
            };

            let chosen_local = (chosen_abs - origin).max(0) as usize;
            let avail = in_frames.saturating_sub(chosen_local);
            let emit = if self.w_eof {
                STREAM_WSOLA_SYN_HOP.min((target_total - self.w_out_produced) as usize)
            } else {
                STREAM_WSOLA_SYN_HOP
            };
            for i in 0..emit {
                let w = self.hann[i];
                let (sl, sr) = if i < avail {
                    (
                        self.w_in[(chosen_local + i) * 2],
                        self.w_in[(chosen_local + i) * 2 + 1],
                    )
                } else {
                    (0.0, 0.0)
                };
                let ol = self.w_ola_tail[i * 2] + sl * w;
                let or = self.w_ola_tail[i * 2 + 1] + sr * w;
                self.push_wsola_sample(ol, or);
            }
            self.w_out_produced += emit as u64;

            for i in 0..STREAM_WSOLA_SYN_HOP {
                let idx = STREAM_WSOLA_SYN_HOP + i;
                let w = self.hann[idx];
                if idx < avail {
                    self.w_ola_tail[i * 2] = self.w_in[(chosen_local + idx) * 2] * w;
                    self.w_ola_tail[i * 2 + 1] = self.w_in[(chosen_local + idx) * 2 + 1] * w;
                } else {
                    self.w_ola_tail[i * 2] = 0.0;
                    self.w_ola_tail[i * 2 + 1] = 0.0;
                }
            }
            self.w_prev_chosen = chosen_abs;

            let next_ideal = (self.w_out_produced as f64 * self.wsola_rate).round() as i64;
            let keep_from = (next_ideal - STREAM_WSOLA_TOLERANCE as i64)
                .min(self.w_prev_chosen + STREAM_WSOLA_SYN_HOP as i64)
                .max(origin);
            let drop_frames = (keep_from - origin) as usize;
            if drop_frames >= 2048 && drop_frames <= in_frames {
                self.w_in.drain(..drop_frames * 2);
                self.w_in_origin += drop_frames as u64;
            }
        }
    }

    fn pump_resample(&mut self) {
        let in_frames = self.r_in.len() / 2;
        if in_frames == 0 {
            return;
        }
        let last_abs = self.r_in_origin + in_frames as i64 - 1;
        let max_local = (in_frames - 1) as i64;
        loop {
            let idx = self.r_pos.floor() as i64;
            if !self.r_eof && idx + 2 > last_abs {
                break;
            }
            if self.r_eof && self.r_pos > last_abs as f64 + 1e-9 {
                break;
            }
            let t = self.r_pos - idx as f64;
            for ch in 0..2 {
                let sample = |abs_i: i64| -> f64 {
                    let local = (abs_i - self.r_in_origin).clamp(0, max_local) as usize;
                    self.r_in[local * 2 + ch] as f64
                };
                let y0 = sample(idx - 1);
                let y1 = sample(idx);
                let y2 = sample(idx + 1);
                let y3 = sample(idx + 2);
                let c0 = y1;
                let c1 = 0.5 * (y2 - y0);
                let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
                let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
                let v = ((c3 * t + c2) * t + c1) * t + c0;
                self.out.push(v as f32);
            }
            self.r_pos += self.pitch_ratio;
        }
        let keep_from = (self.r_pos.floor() as i64 - 2).max(self.r_in_origin);
        let drop_frames = (keep_from - self.r_in_origin) as usize;
        if drop_frames >= 2048 && drop_frames < in_frames {
            self.r_in.drain(..drop_frames * 2);
            self.r_in_origin += drop_frames as i64;
        }
    }
}

fn resample_cubic_hermite(input: &[f32], step: f64, target_frames: usize) -> Vec<f32> {
    let in_frames = input.len() / 2;
    if in_frames == 0 || target_frames == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(target_frames * 2);
    let max_idx = (in_frames - 1) as isize;
    let sample_at = |idx: isize, ch: usize| -> f64 {
        let i = idx.clamp(0, max_idx) as usize;
        input[i * 2 + ch] as f64
    };
    for i in 0..target_frames {
        let pos = (i as f64) * step;
        let idx = pos.floor() as isize;
        let t = pos - idx as f64;
        for ch in 0..2 {
            let y0 = sample_at(idx - 1, ch);
            let y1 = sample_at(idx, ch);
            let y2 = sample_at(idx + 1, ch);
            let y3 = sample_at(idx + 2, ch);
            let c0 = y1;
            let c1 = 0.5 * (y2 - y0);
            let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
            let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
            let v = ((c3 * t + c2) * t + c1) * t + c0;
            out.push(v as f32);
        }
    }
    out
}
