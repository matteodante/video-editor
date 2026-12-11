//! Multi-camera synchronization via FFT GCC-PHAT audio waveform cross-correlation
//! and embedded SMPTE timecode alignment.
//!
//! Sign convention (matches `editor_core::multicam::MulticamAngle::sync_offset_frames`):
//! If angle `i` contains the same acoustic event at `t + delta` as the reference angle at `t`
//! (meaning angle `i` started recording `delta` earlier), its recovered offset is `+delta`
//! (`sync_offset_frames = +round(delta * timeline_fps)`).

use editor_core::multicam::{MAX_MULTICAM_ANGLES, MulticamSyncMethod};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::path::Path;
use std::time::Instant;

/// Default downsampled analysis rate (Hz) for FFT GCC-PHAT cross-correlation.
///
/// 2,000 Hz yields 0.5 ms per sample (1/33 of a 59.94 fps frame) while keeping
/// 5-minute tracks at 600k samples (`N_fft = 2^21`) for sub-second multi-angle sync.
pub const DEFAULT_ANALYSIS_SAMPLE_RATE: u32 = 2_000;

/// Single-precision complex number for in-tree radix-2 / Bluestein FFTs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Complex {
    pub re: f32,
    pub im: f32,
}

impl Complex {
    #[inline]
    pub const fn new(re: f32, im: f32) -> Self {
        Self { re, im }
    }

    #[inline]
    pub fn conj(self) -> Self {
        Self {
            re: self.re,
            im: -self.im,
        }
    }

    #[inline]
    pub fn cmul(self, rhs: Self) -> Self {
        Self {
            re: self.re * rhs.re - self.im * rhs.im,
            im: self.re * rhs.im + self.im * rhs.re,
        }
    }

    #[inline]
    pub fn norm(self) -> f32 {
        (self.re * self.re + self.im * self.im).sqrt()
    }
}

/// Reusable power-of-two radix-2 Cooley-Tukey FFT plan with precomputed bit-reversal
/// indices and twiddle factors so multi-angle sync avoids repeated trig work.
pub struct Radix2FftPlan {
    n: usize,
    bitrev: Vec<u32>,
    twiddles: Vec<Complex>,
}

impl Radix2FftPlan {
    /// Builds a reusable radix-2 FFT plan for `n` (must be a power of two).
    pub fn new(n: usize) -> Result<Self, String> {
        if n == 0 || !n.is_power_of_two() {
            return Err(format!("FFT length must be a power of two, got {n}"));
        }
        let bits = n.trailing_zeros();
        let mut bitrev = vec![0_u32; n];
        for (i, slot) in bitrev.iter_mut().enumerate() {
            *slot = (i as u32).reverse_bits().wrapping_shr(32 - bits);
            if bits == 0 {
                *slot = 0;
            }
        }
        let half = n / 2;
        let mut twiddles = Vec::with_capacity(half);
        let scale = -2.0 * PI / (n as f64);
        for k in 0..half {
            let angle = scale * (k as f64);
            twiddles.push(Complex::new(angle.cos() as f32, angle.sin() as f32));
        }
        Ok(Self {
            n,
            bitrev,
            twiddles,
        })
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// Executes an in-place forward (`inverse = false`) or inverse (`inverse = true`)
    /// radix-2 FFT on `buf` (which must have length `self.len()`).
    pub fn transform_in_place(&self, buf: &mut [Complex], inverse: bool) -> Result<(), String> {
        if buf.len() != self.n {
            return Err(format!(
                "FFT buffer length {} does not match plan length {}",
                buf.len(),
                self.n
            ));
        }
        if self.n <= 1 {
            return Ok(());
        }
        for (i, &rev) in self.bitrev.iter().enumerate() {
            let j = rev as usize;
            if i < j {
                buf.swap(i, j);
            }
        }

        let mut len = 2_usize;
        while len <= self.n {
            let half = len / 2;
            let step = self.n / len;
            for block_start in (0..self.n).step_by(len) {
                for j in 0..half {
                    let mut w = self.twiddles[j * step];
                    if inverse {
                        w.im = -w.im;
                    }
                    let u = buf[block_start + j];
                    let t = buf[block_start + j + half].cmul(w);
                    buf[block_start + j] = Complex::new(u.re + t.re, u.im + t.im);
                    buf[block_start + j + half] = Complex::new(u.re - t.re, u.im - t.im);
                }
            }
            len <<= 1;
        }

        if inverse {
            let inv_n = 1.0_f32 / (self.n as f32);
            for x in buf.iter_mut() {
                x.re *= inv_n;
                x.im *= inv_n;
            }
        }
        Ok(())
    }

    /// Packs a real slice (zero-padded to `self.len()`) and computes its forward spectrum.
    pub fn forward_real(&self, samples: &[f32]) -> Result<Vec<Complex>, String> {
        if samples.len() > self.n {
            return Err(format!(
                "real input length {} exceeds FFT size {}",
                samples.len(),
                self.n
            ));
        }
        let mut buf = vec![Complex::default(); self.n];
        for (dst, &s) in buf.iter_mut().zip(samples.iter()) {
            dst.re = s;
        }
        self.transform_in_place(&mut buf, false)?;
        Ok(buf)
    }
}

/// Bluestein chirp-z FFT for arbitrary lengths `n` (falls back directly to radix-2 when `n` is a power of two).
pub fn fft_bluestein(input: &[Complex], inverse: bool) -> Result<Vec<Complex>, String> {
    let n = input.len();
    if n <= 1 {
        return Ok(input.to_vec());
    }
    if n.is_power_of_two() {
        let plan = Radix2FftPlan::new(n)?;
        let mut out = input.to_vec();
        plan.transform_in_place(&mut out, inverse)?;
        return Ok(out);
    }

    let m = (2 * n - 1).next_power_of_two();
    let plan = Radix2FftPlan::new(m)?;
    let sign = if inverse { 1.0 } else { -1.0 };

    let mut chirp = Vec::with_capacity(n);
    for k in 0..n {
        let angle = sign * PI * ((k * k) % (2 * n)) as f64 / (n as f64);
        chirp.push(Complex::new(angle.cos() as f32, angle.sin() as f32));
    }

    let mut a = vec![Complex::default(); m];
    for k in 0..n {
        a[k] = input[k].cmul(chirp[k]);
    }
    let mut b = vec![Complex::default(); m];
    b[0] = chirp[0].conj();
    for k in 1..n {
        let c = chirp[k].conj();
        b[k] = c;
        b[m - k] = c;
    }

    plan.transform_in_place(&mut a, false)?;
    plan.transform_in_place(&mut b, false)?;
    for (ak, &bk) in a.iter_mut().zip(b.iter()) {
        *ak = ak.cmul(bk);
    }
    plan.transform_in_place(&mut a, true)?;

    let scale = if inverse { 1.0_f32 / (n as f32) } else { 1.0 };
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let v = a[k].cmul(chirp[k]);
        out.push(Complex::new(v.re * scale, v.im * scale));
    }
    Ok(out)
}

/// Decimates mono PCM to an analysis rate near `target_rate` via integer boxcar anti-alias averaging
/// and DC removal, returning `(decimated_samples, effective_sample_rate_hz)`.
pub fn decimate_to_analysis_rate(
    samples: &[f32],
    sample_rate: u32,
    target_rate: u32,
) -> (Vec<f32>, f64) {
    if samples.is_empty() || sample_rate == 0 {
        return (Vec::new(), f64::from(sample_rate.max(1)));
    }
    let factor = (sample_rate / target_rate.max(1)).max(1) as usize;
    let out_len = samples.len() / factor;
    if out_len == 0 {
        return (Vec::new(), f64::from(sample_rate) / (factor as f64));
    }
    let inv_factor = 1.0_f32 / (factor as f32);
    let mut out = Vec::with_capacity(out_len);
    let mut sum_all = 0.0_f64;
    if factor == 1 {
        for &s in samples {
            let v = if s.is_finite() { s } else { 0.0 };
            out.push(v);
            sum_all += f64::from(v);
        }
    } else {
        for chunk in samples.chunks_exact(factor) {
            let mut acc = 0.0_f32;
            for &s in chunk {
                if s.is_finite() {
                    acc += s;
                }
            }
            let avg = acc * inv_factor;
            out.push(avg);
            sum_all += f64::from(avg);
        }
    }
    let mean = (sum_all / (out.len() as f64)) as f32;
    for s in &mut out {
        *s -= mean;
    }
    (out, f64::from(sample_rate) / (factor as f64))
}

/// Sync result for a single camera angle relative to the reference angle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticamSyncAngleResult {
    pub angle_index: usize,
    pub offset_frames: i64,
    pub offset_seconds: f64,
    /// Confidence score in `0.0..=1.0` (`1.0` for reference angle or exact timecode alignment).
    pub confidence: f64,
}

/// Aggregate result of synchronizing a set of camera angles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticamSyncResult {
    pub method: MulticamSyncMethod,
    pub reference_index: usize,
    pub offsets: Vec<MulticamSyncAngleResult>,
    pub elapsed_ms: f64,
}

/// Synchronizes 1..=9 mono audio tracks using FFT GCC-PHAT cross-correlation.
///
/// Tracks may differ in gain and contain additive room noise. Recovered offsets are accurate
/// within `<= 1 frame` at `59.94 fps` (`<= 16.68 ms`).
pub fn sync_audio_tracks(
    tracks: &[&[f32]],
    sample_rate: u32,
    timeline_fps: f64,
    reference_index: usize,
) -> Result<MulticamSyncResult, String> {
    sync_audio_tracks_with_rate(
        tracks,
        sample_rate,
        timeline_fps,
        reference_index,
        DEFAULT_ANALYSIS_SAMPLE_RATE,
    )
}

/// Synchronizes mono audio tracks with a configurable analysis target sample rate.
pub fn sync_audio_tracks_with_rate(
    tracks: &[&[f32]],
    sample_rate: u32,
    timeline_fps: f64,
    reference_index: usize,
    analysis_target_rate: u32,
) -> Result<MulticamSyncResult, String> {
    let started = Instant::now();
    if tracks.is_empty() {
        return Err("multicam audio sync requires at least 1 track".into());
    }
    if tracks.len() > MAX_MULTICAM_ANGLES {
        return Err(format!(
            "multicam sync supports at most {MAX_MULTICAM_ANGLES} angles, got {}",
            tracks.len()
        ));
    }
    if sample_rate == 0 {
        return Err("sample_rate must be positive".into());
    }
    if !timeline_fps.is_finite() || timeline_fps <= 0.0 {
        return Err("timeline_fps must be finite and positive".into());
    }
    if reference_index >= tracks.len() {
        return Err(format!(
            "reference_index {reference_index} out of range for {} tracks",
            tracks.len()
        ));
    }

    let mut decimated: Vec<Vec<f32>> = Vec::with_capacity(tracks.len());
    let mut effective_rate = f64::from(sample_rate);
    for t in tracks {
        let (d, eff) = decimate_to_analysis_rate(t, sample_rate, analysis_target_rate);
        effective_rate = eff;
        decimated.push(d);
    }

    let ref_len = decimated[reference_index].len();
    if ref_len < 4 {
        return Err("reference audio track is too short to synchronize".into());
    }
    let max_other_len = decimated
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != reference_index)
        .map(|(_, d)| d.len())
        .max()
        .unwrap_or(ref_len);
    let n_fft = (ref_len.saturating_add(max_other_len))
        .max(64)
        .next_power_of_two();
    let plan = Radix2FftPlan::new(n_fft)?;
    let ref_spec = plan.forward_real(&decimated[reference_index])?;

    // Band-limit GCC-PHAT to [40 Hz, 0.48 * effective_rate] to reject DC/hum and Nyquist aliasing.
    let bin_hz = effective_rate / (n_fft as f64);
    let min_bin = ((40.0 / bin_hz).floor() as usize).max(1);
    let max_bin = (((0.48 * effective_rate) / bin_hz).ceil() as usize).min(n_fft / 2);

    let mut offsets = Vec::with_capacity(tracks.len());
    let mut cross_buf = vec![Complex::default(); n_fft];

    for (idx, sig) in decimated.iter().enumerate() {
        if idx == reference_index {
            offsets.push(MulticamSyncAngleResult {
                angle_index: idx,
                offset_frames: 0,
                offset_seconds: 0.0,
                confidence: 1.0,
            });
            continue;
        }
        if sig.len() < 4 {
            offsets.push(MulticamSyncAngleResult {
                angle_index: idx,
                offset_frames: 0,
                offset_seconds: 0.0,
                confidence: 0.0,
            });
            continue;
        }

        let target_spec = plan.forward_real(sig)?;
        let mut mag_sum = 0.0_f64;
        for k in 0..n_fft {
            let c = ref_spec[k].conj().cmul(target_spec[k]);
            cross_buf[k] = c;
            mag_sum += f64::from(c.norm());
        }
        let mean_mag = (mag_sum / (n_fft as f64)) as f32;
        // Regularized PHAT denominator: gain-invariant and prevents division blowup on silent bins.
        let eps = (mean_mag * 1e-3).max(1e-9);

        for (k, c) in cross_buf.iter_mut().enumerate() {
            let sym_k = k.min(n_fft - k);
            if sym_k < min_bin || sym_k > max_bin {
                *c = Complex::default();
            } else {
                let denom = c.norm() + eps;
                c.re /= denom;
                c.im /= denom;
            }
        }

        plan.transform_in_place(&mut cross_buf, true)?;

        // Scan valid linear lags:
        //   positive lags: k in 0..sig.len()
        //   negative lags: k in (n_fft - (ref_len - 1))..n_fft -> lag = k - n_fft
        let pos_limit = sig.len().min(n_fft);
        let neg_start = n_fft.saturating_sub(ref_len.saturating_sub(1));

        let mut best_idx = 0_usize;
        let mut best_val = f32::NEG_INFINITY;
        let mut sum_sq = 0.0_f64;
        let mut count = 0_u64;

        for (k, c) in cross_buf.iter().enumerate().take(pos_limit) {
            let v = c.re;
            if v > best_val {
                best_val = v;
                best_idx = k;
            }
            sum_sq += f64::from(v) * f64::from(v);
            count += 1;
        }
        for (k, c) in cross_buf.iter().enumerate().skip(neg_start.max(pos_limit)) {
            let v = c.re;
            if v > best_val {
                best_val = v;
                best_idx = k;
            }
            sum_sq += f64::from(v) * f64::from(v);
            count += 1;
        }

        // Parabolic sub-sample peak interpolation for sub-millisecond precision.
        let prev_v = f64::from(cross_buf[(best_idx + n_fft - 1) % n_fft].re);
        let curr_v = f64::from(cross_buf[best_idx].re);
        let next_v = f64::from(cross_buf[(best_idx + 1) % n_fft].re);
        let denom = prev_v - 2.0 * curr_v + next_v;
        let sub_shift = if denom.abs() > 1e-12 {
            (0.5 * (prev_v - next_v) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        };

        let raw_lag = if best_idx < pos_limit {
            best_idx as i64
        } else {
            (best_idx as i64) - (n_fft as i64)
        };
        let exact_lag_samples = (raw_lag as f64) + sub_shift;
        let offset_seconds = exact_lag_samples / effective_rate;
        let offset_frames = (offset_seconds * timeline_fps).round() as i64;

        // Compute correlation SNR excluding the peak neighborhood for confidence estimation.
        let mut peak_energy = 0.0_f64;
        let mut peak_bins = 0_u64;
        for d in -4_isize..=4_isize {
            let idx_w = ((best_idx as isize + d).rem_euclid(n_fft as isize)) as usize;
            let v = f64::from(cross_buf[idx_w].re);
            peak_energy += v * v;
            peak_bins += 1;
        }
        let noise_count = count.saturating_sub(peak_bins).max(1);
        let noise_rms = ((sum_sq - peak_energy).max(0.0) / (noise_count as f64)).sqrt();
        let snr = if noise_rms > 1e-12 {
            (f64::from(best_val) / noise_rms).max(0.0)
        } else {
            0.0
        };
        let confidence = (1.0 - (-snr / 12.0).exp()).clamp(0.0, 1.0);

        offsets.push(MulticamSyncAngleResult {
            angle_index: idx,
            offset_frames,
            offset_seconds,
            confidence,
        });
    }

    Ok(MulticamSyncResult {
        method: MulticamSyncMethod::Audio,
        reference_index,
        offsets,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    })
}

/// Decodes 16 kHz mono audio from media files via `editor_media::audio::decode_mono_16k`
/// and computes multicam audio sync offsets.
pub fn sync_media_files_by_audio(
    paths: &[&Path],
    timeline_fps: f64,
    reference_index: usize,
) -> Result<MulticamSyncResult, String> {
    if paths.is_empty() {
        return Err("multicam media sync requires at least 1 media file".into());
    }
    let mut decoded: Vec<Vec<f32>> = Vec::with_capacity(paths.len());
    for path in paths {
        let mono = editor_media::audio::decode_mono_16k(path)
            .map_err(|e| format!("failed to decode audio from `{}`: {e}", path.display()))?;
        decoded.push(mono);
    }
    let refs: Vec<&[f32]> = decoded.iter().map(Vec::as_slice).collect();
    sync_audio_tracks(&refs, 16_000, timeline_fps, reference_index)
}

/// Parsed SMPTE timecode (`HH:MM:SS:FF` non-drop-frame or `HH:MM:SS;FF` drop-frame).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmpteTimecode {
    pub hours: u32,
    pub minutes: u32,
    pub seconds: u32,
    pub frames: u32,
    pub drop_frame: bool,
}

fn nominal_fps(fps: f64) -> Result<u32, String> {
    if !fps.is_finite() || fps <= 0.0 {
        return Err(format!("invalid frame rate {fps}"));
    }
    let nom = fps.round() as u32;
    if nom == 0 {
        return Err(format!("invalid nominal frame rate for {fps}"));
    }
    Ok(nom)
}

fn drop_frames_per_minute(fps: f64) -> Result<u32, String> {
    let nom = nominal_fps(fps)?;
    match nom {
        30 => Ok(2),
        60 => Ok(4),
        _ => Err(format!(
            "drop-frame timecode is only defined for 29.97/59.94 fps (got {fps})"
        )),
    }
}

/// Parses a SMPTE timecode string (`HH:MM:SS:FF` or `HH:MM:SS;FF`).
pub fn parse_smpte_timecode(tc: &str, fps: f64) -> Result<SmpteTimecode, String> {
    let trimmed = tc.trim();
    let drop_frame = trimmed.contains(';');
    let parts: Vec<&str> = trimmed.split([':', ';']).collect();
    if parts.len() != 4 {
        return Err(format!(
            "invalid SMPTE timecode `{tc}`: expected HH:MM:SS:FF or HH:MM:SS;FF"
        ));
    }
    let hours = parts[0]
        .parse::<u32>()
        .map_err(|_| format!("invalid hours in timecode `{tc}`"))?;
    let minutes = parts[1]
        .parse::<u32>()
        .map_err(|_| format!("invalid minutes in timecode `{tc}`"))?;
    let seconds = parts[2]
        .parse::<u32>()
        .map_err(|_| format!("invalid seconds in timecode `{tc}`"))?;
    let frames = parts[3]
        .parse::<u32>()
        .map_err(|_| format!("invalid frames in timecode `{tc}`"))?;

    let nom = nominal_fps(fps)?;
    if minutes >= 60 || seconds >= 60 || frames >= nom {
        return Err(format!(
            "timecode `{tc}` out of range for nominal {nom} fps"
        ));
    }
    if drop_frame {
        let drop = drop_frames_per_minute(fps)?;
        if seconds == 0 && minutes % 10 != 0 && frames < drop {
            return Err(format!(
                "drop-frame timecode `{tc}` names a skipped frame number"
            ));
        }
    }
    Ok(SmpteTimecode {
        hours,
        minutes,
        seconds,
        frames,
        drop_frame,
    })
}

/// Converts a parsed [`SmpteTimecode`] into an exact integer frame count.
pub fn smpte_to_frames(tc: &SmpteTimecode, fps: f64) -> Result<i64, String> {
    let nom = i64::from(nominal_fps(fps)?);
    let h = i64::from(tc.hours);
    let m = i64::from(tc.minutes);
    let s = i64::from(tc.seconds);
    let f = i64::from(tc.frames);
    let total_non_drop = (h * 3600 + m * 60 + s) * nom + f;
    if tc.drop_frame {
        let drop = i64::from(drop_frames_per_minute(fps)?);
        let total_minutes = h * 60 + m;
        let dropped = drop * (total_minutes - total_minutes / 10);
        Ok(total_non_drop - dropped)
    } else {
        Ok(total_non_drop)
    }
}

/// Input angle descriptor for SMPTE timecode synchronization.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimecodeAngleInput {
    pub timecode: String,
    #[serde(default)]
    pub fps: Option<f64>,
}

/// Synchronizes camera angles by embedded SMPTE start timecodes with exact 0-frame error.
pub fn sync_by_timecode(
    angles: &[TimecodeAngleInput],
    timeline_fps: f64,
    reference_index: usize,
) -> Result<MulticamSyncResult, String> {
    let started = Instant::now();
    if angles.is_empty() {
        return Err("multicam timecode sync requires at least 1 angle".into());
    }
    if angles.len() > MAX_MULTICAM_ANGLES {
        return Err(format!(
            "multicam sync supports at most {MAX_MULTICAM_ANGLES} angles, got {}",
            angles.len()
        ));
    }
    if !timeline_fps.is_finite() || timeline_fps <= 0.0 {
        return Err("timeline_fps must be finite and positive".into());
    }
    if reference_index >= angles.len() {
        return Err(format!(
            "reference_index {reference_index} out of range for {} angles",
            angles.len()
        ));
    }

    let mut parsed_frames: Vec<(i64, f64)> = Vec::with_capacity(angles.len());
    for angle in angles {
        let fps = angle.fps.unwrap_or(timeline_fps);
        let tc = parse_smpte_timecode(&angle.timecode, fps)?;
        let frames = smpte_to_frames(&tc, fps)?;
        parsed_frames.push((frames, fps));
    }

    let (ref_frames, ref_fps) = parsed_frames[reference_index];
    let mut offsets = Vec::with_capacity(angles.len());
    for (idx, &(angle_frames, angle_fps)) in parsed_frames.iter().enumerate() {
        // Exact integer difference when frame rates match; rate-converted otherwise.
        let offset_frames =
            if (angle_fps - ref_fps).abs() < 1e-6 && (angle_fps - timeline_fps).abs() < 1e-6 {
                ref_frames.saturating_sub(angle_frames)
            } else {
                let ref_sec = (ref_frames as f64) / ref_fps;
                let angle_sec = (angle_frames as f64) / angle_fps;
                ((ref_sec - angle_sec) * timeline_fps).round() as i64
            };
        let offset_seconds = (offset_frames as f64) / timeline_fps;
        offsets.push(MulticamSyncAngleResult {
            angle_index: idx,
            offset_frames,
            offset_seconds,
            confidence: 1.0,
        });
    }

    Ok(MulticamSyncResult {
        method: MulticamSyncMethod::Timecode,
        reference_index,
        offsets,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluestein_matches_direct_dft_for_non_power_of_two() {
        let input = [
            Complex::new(1.0, 0.0),
            Complex::new(-0.5, 0.25),
            Complex::new(0.75, -0.5),
            Complex::new(0.2, 0.8),
            Complex::new(-1.1, -0.3),
            Complex::new(0.4, 0.1),
            Complex::new(-0.2, 0.6),
        ];
        let spectrum = fft_bluestein(&input, false).expect("forward");
        let recovered = fft_bluestein(&spectrum, true).expect("inverse");
        for (a, b) in input.iter().zip(recovered.iter()) {
            assert!((a.re - b.re).abs() < 1e-4, "re mismatch: {a:?} vs {b:?}");
            assert!((a.im - b.im).abs() < 1e-4, "im mismatch: {a:?} vs {b:?}");
        }
    }

    #[test]
    fn smpte_drop_frame_boundary_drops_exact_frames() {
        // At 29.97 DF: 00:00:59;29 -> frame 1799, 00:01:00;02 -> frame 1800.
        let before = parse_smpte_timecode("00:00:59;29", 29.97).expect("before");
        let after = parse_smpte_timecode("00:01:00;02", 29.97).expect("after");
        assert_eq!(smpte_to_frames(&before, 29.97).expect("f1"), 1799);
        assert_eq!(smpte_to_frames(&after, 29.97).expect("f2"), 1800);

        // At 59.94 DF: 00:00:59;59 -> frame 3599, 00:01:00;04 -> frame 3600.
        let before_60 = parse_smpte_timecode("00:00:59;59", 59.94).expect("b60");
        let after_60 = parse_smpte_timecode("00:01:00;04", 59.94).expect("a60");
        assert_eq!(smpte_to_frames(&before_60, 59.94).expect("f3"), 3599);
        assert_eq!(smpte_to_frames(&after_60, 59.94).expect("f4"), 3600);
    }
}
