//! Block-based 48 kHz stereo real-time & offline audio mixer (M9).
//!
//! Reads an immutable [`AudioPlan`] + media path map and mixes 512-sample blocks from an LRU pool of
//! [`AudioDecoder`]s with fades, volume keyframes, RBJ parametric EQ, WSOLA speed/pitch, reverse, ducking,
//! equal-power audio transitions, master EQ, soft clip, and click-free ramps.

use editor_core::audio::{AudioClip, AudioPlan, MIX_RATE, db_to_gain, fade_in_gain, fade_out_gain};
use editor_core::audio_dsp::{
    DSP_SAMPLE_RATE, DuckingEnvelope, EqProcessor, equal_power_gains, reverse_stereo,
    stretch_and_pitch_stereo,
};
use editor_core::keyframes::interpolate;
use editor_media::audio::AudioDecoder;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

pub const BLOCK_FRAMES: usize = 512;
pub const AUDIO_MIX_RATE: u32 = 48_000;
const MAX_DECODERS: usize = 12;
const RAMP_SAMPLES: u32 = 240; // 5 ms at 48 kHz

#[derive(Clone, Copy, Debug, Default)]
pub struct MixMeter {
    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
}

struct CachedDecoder {
    clip_id: String,
    path: PathBuf,
    decoder: AudioDecoder,
    last_used: u64,
}

struct CachedDuck {
    settings: editor_core::audio_dsp::AudioDuckingSettings,
    envelope: DuckingEnvelope,
}

/// Real-time & offline 48 kHz stereo block mixer.
pub struct AudioMixer {
    plan: Arc<AudioPlan>,
    files: HashMap<String, PathBuf>,
    decoders: Vec<CachedDecoder>,
    no_audio_paths: HashSet<PathBuf>,
    use_tick: u64,
    clip_eq: HashMap<String, (editor_core::audio_dsp::AudioEqSettings, EqProcessor)>,
    clip_duck: HashMap<String, CachedDuck>,
    bus_eq: Option<(editor_core::audio_dsp::AudioEqSettings, EqProcessor)>,
    ramp_pos: u32,
    last_end_sample: Option<u64>,
    scratch_raw: Vec<f32>,
    scratch_mix: Vec<f64>,
    clip_buffers: Vec<(usize, Vec<f32>)>,
}

impl AudioMixer {
    pub fn new(plan: Arc<AudioPlan>, files: HashMap<String, PathBuf>) -> Self {
        let mut mixer = Self {
            plan,
            files,
            decoders: Vec::with_capacity(MAX_DECODERS),
            no_audio_paths: HashSet::new(),
            use_tick: 0,
            clip_eq: HashMap::new(),
            clip_duck: HashMap::new(),
            bus_eq: None,
            ramp_pos: 0,
            last_end_sample: None,
            scratch_raw: Vec::with_capacity(BLOCK_FRAMES * 8),
            scratch_mix: Vec::with_capacity(BLOCK_FRAMES * 2),
            clip_buffers: Vec::new(),
        };
        mixer.rebuild_dsp_states();
        mixer
    }

    pub fn plan(&self) -> &Arc<AudioPlan> {
        &self.plan
    }

    pub fn update(&mut self, plan: Arc<AudioPlan>, files: HashMap<String, PathBuf>) {
        self.plan = plan;
        self.files = files;
        self.no_audio_paths.clear();
        // Drop any cached decoder whose clip id disappeared or whose file path changed.
        let valid: HashMap<&str, &PathBuf> = self
            .plan
            .clips
            .iter()
            .filter_map(|c| self.files.get(&c.media_id).map(|p| (c.id.as_str(), p)))
            .collect();
        self.decoders
            .retain(|d| valid.get(d.clip_id.as_str()) == Some(&&d.path));
        self.rebuild_dsp_states();
        self.arm_ramp();
    }

    pub fn seek(&mut self, _sample_pos: u64) {
        for (_, proc) in self.clip_eq.values_mut() {
            proc.reset();
        }
        for d in self.clip_duck.values_mut() {
            d.envelope.reset();
        }
        if let Some((_, ref mut b)) = self.bus_eq {
            b.reset();
        }
        self.last_end_sample = None;
        self.arm_ramp();
    }

    pub fn arm_ramp(&mut self) {
        self.ramp_pos = 0;
    }

    fn rebuild_dsp_states(&mut self) {
        let mut next_eq = HashMap::new();
        let mut next_duck = HashMap::new();
        for c in &self.plan.clips {
            if let Some(eq) = &c.eq {
                if let Some((prev_cfg, mut prev_proc)) = self.clip_eq.remove(&c.id) {
                    if &prev_cfg == eq {
                        next_eq.insert(c.id.clone(), (prev_cfg, prev_proc));
                        continue;
                    }
                    prev_proc.reset();
                }
                next_eq.insert(
                    c.id.clone(),
                    (eq.clone(), EqProcessor::new(eq, DSP_SAMPLE_RATE)),
                );
            }
            if let Some(duck) = &c.ducking
                && duck.enabled
            {
                let reused = self
                    .clip_duck
                    .remove(&c.id)
                    .filter(|old| &old.settings == duck);
                let entry = reused.unwrap_or_else(|| CachedDuck {
                    settings: duck.clone(),
                    envelope: DuckingEnvelope::new(duck, DSP_SAMPLE_RATE),
                });
                next_duck.insert(c.id.clone(), entry);
            }
        }
        self.clip_eq = next_eq;
        self.clip_duck = next_duck;

        self.bus_eq = self.plan.bus_audio_eq.as_ref().map(|cfg| {
            if let Some((prev_cfg, prev_proc)) = self.bus_eq.take()
                && &prev_cfg == cfg
            {
                return (prev_cfg, prev_proc);
            }
            (cfg.clone(), EqProcessor::new(cfg, DSP_SAMPLE_RATE))
        });
    }

    /// Mixes `out_interleaved.len() / 2` stereo 48 kHz frames starting at timeline `start_sample`.
    pub fn mix_block(
        &mut self,
        start_sample: u64,
        out_interleaved: &mut [f32],
        monitor_gain: f32,
        monitor_muted: bool,
    ) -> MixMeter {
        let frames = out_interleaved.len() / 2;
        if frames == 0 {
            return MixMeter::default();
        }
        out_interleaved.fill(0.0);

        if self.last_end_sample != Some(start_sample) {
            self.arm_ramp();
        }
        self.last_end_sample = Some(start_sample + frames as u64);

        let block_start = start_sample as i64;
        let block_end = block_start + frames as i64;
        let plan = Arc::clone(&self.plan);

        self.scratch_mix.resize(frames * 2, 0.0);
        self.scratch_mix.fill(0.0);
        self.clip_buffers.clear();

        // Track peak levels per track ID for ducking sidechains in this block.
        let mut track_levels: HashMap<&str, Vec<f64>> = HashMap::new();

        // Stage 1: Decode and apply clip DSP (volume, fades, transitions, clip EQ) into per-clip buffers.
        for (idx, clip) in plan.clips.iter().enumerate() {
            if clip.muted {
                continue;
            }
            let (clip_start, clip_end) = clip.span(plan.rate);
            if clip_end <= block_start || clip_start >= block_end {
                continue;
            }
            let Some(path) = self.files.get(&clip.media_id).cloned() else {
                continue;
            };
            if self.no_audio_paths.contains(&path) {
                continue;
            }

            let ov_start = clip_start.max(block_start);
            let ov_end = clip_end.min(block_end);
            let ov_len = (ov_end - ov_start) as usize;
            let dst_off = (ov_start - block_start) as usize;
            let rel_in_clip = (ov_start - clip_start) as usize;

            let mut buf = vec![0.0_f32; frames * 2];
            let decoded_ok = self.decode_clip_window(
                clip,
                &path,
                &plan,
                rel_in_clip,
                ov_len,
                &mut buf[dst_off * 2..(dst_off + ov_len) * 2],
            );
            if !decoded_ok {
                continue;
            }

            // Apply clip gain, keyframes, curved fades, and audio transitions over active span.
            let clip_total = (clip_end - clip_start).max(1) as usize;
            for i in 0..ov_len {
                let sample_in_clip = rel_in_clip + i;
                let global_sample = ov_start + i as i64;
                let time_in_clip_frames = (sample_in_clip as f64) * (plan.fps / MIX_RATE as f64);
                let db = if clip.volume_keyframes.is_empty() {
                    clip.volume_db
                } else {
                    interpolate(&clip.volume_keyframes, time_in_clip_frames, clip.volume_db)
                };
                let mut gain = db_to_gain(db);

                if clip.fade_in.frames > 0 {
                    let f_end =
                        editor_core::audio::sample_at(clip.fade_in.frames, plan.rate, MIX_RATE)
                            .max(1);
                    if (sample_in_clip as i64) < f_end {
                        gain *= fade_in_gain(
                            sample_in_clip as f64 / f_end as f64,
                            clip.fade_in.curve,
                            clip.fade_in.curve_x,
                        );
                    }
                }
                if clip.fade_out.frames > 0 {
                    let f_len =
                        editor_core::audio::sample_at(clip.fade_out.frames, plan.rate, MIX_RATE)
                            .max(0);
                    if f_len > 0 {
                        let rem = clip_total.saturating_sub(1 + sample_in_clip) as i64;
                        if rem < f_len {
                            gain *= fade_out_gain(
                                (f_len - rem) as f64 / f_len as f64,
                                clip.fade_out.curve,
                                clip.fade_out.curve_x,
                            );
                        }
                    }
                }

                // Equal-power transition curves if clip participates in a transition at `global_sample`.
                for tr in &plan.transitions {
                    if tr.left_clip_id == clip.id || tr.right_clip_id == clip.id {
                        let tr_start =
                            (tr.start_frame * (MIX_RATE as f64 / plan.fps)).round() as i64;
                        let tr_dur = (tr.duration_frames * (MIX_RATE as f64 / plan.fps)).max(1.0);
                        if global_sample >= tr_start
                            && (global_sample as f64) < tr_start as f64 + tr_dur
                        {
                            let t = ((global_sample - tr_start) as f64 / tr_dur).clamp(0.0, 1.0);
                            let (out_g, in_g) = equal_power_gains(t);
                            gain *= if tr.left_clip_id == clip.id {
                                out_g
                            } else {
                                in_g
                            };
                        }
                    }
                }

                let p = (dst_off + i) * 2;
                buf[p] = (buf[p] as f64 * gain) as f32;
                buf[p + 1] = (buf[p + 1] as f64 * gain) as f32;
            }

            if let Some((_, eq_proc)) = self.clip_eq.get_mut(&clip.id) {
                eq_proc.process_interleaved(&mut buf[dst_off * 2..(dst_off + ov_len) * 2]);
            }

            if clip.ducking.as_ref().is_none_or(|d| !d.enabled) {
                let entry = track_levels
                    .entry(clip.track_id.as_str())
                    .or_insert_with(|| vec![0.0_f64; frames]);
                for i in dst_off..(dst_off + ov_len) {
                    let level = (buf[i * 2].abs().max(buf[i * 2 + 1].abs())) as f64;
                    entry[i] = entry[i].max(level);
                }
            }

            self.clip_buffers.push((idx, buf));
        }

        // Stage 2: Apply ducking envelopes & sum into `scratch_mix`.
        for (clip_idx, buf) in self.clip_buffers.drain(..) {
            let clip = &plan.clips[clip_idx];
            if let Some(ref mut duck_state) = self.clip_duck.get_mut(&clip.id) {
                let triggers = &duck_state.settings.trigger_track_ids;
                for i in 0..frames {
                    let mut trig = 0.0_f64;
                    if triggers.is_empty() {
                        for (tid, lvls) in &track_levels {
                            if *tid != clip.track_id.as_str() {
                                trig = trig.max(lvls[i]);
                            }
                        }
                    } else {
                        for tid in triggers {
                            if let Some(lvls) = track_levels.get(tid.as_str()) {
                                trig = trig.max(lvls[i]);
                            }
                        }
                    }
                    let g = duck_state.envelope.step(trig);
                    self.scratch_mix[i * 2] += buf[i * 2] as f64 * g;
                    self.scratch_mix[i * 2 + 1] += buf[i * 2 + 1] as f64 * g;
                }
            } else {
                for i in 0..frames {
                    self.scratch_mix[i * 2] += buf[i * 2] as f64;
                    self.scratch_mix[i * 2 + 1] += buf[i * 2 + 1] as f64;
                }
            }
        }

        // Stage 3: Master bus EQ, soft clip, master dB, meter computation, and speaker monitor gain/ramp.
        if let Some((_, ref mut b_eq)) = self.bus_eq
            && b_eq.is_active()
        {
            self.scratch_raw.resize(frames * 2, 0.0);
            for i in 0..(frames * 2) {
                self.scratch_raw[i] = self.scratch_mix[i] as f32;
            }
            b_eq.process_interleaved(&mut self.scratch_raw[..frames * 2]);
            for i in 0..(frames * 2) {
                self.scratch_mix[i] = self.scratch_raw[i] as f64;
            }
        }

        let master_gain = db_to_gain(plan.master_db);
        let mon_g = if monitor_muted {
            0.0_f64
        } else {
            (monitor_gain as f64).clamp(0.0, 2.0)
        };

        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;
        let mut sum_sq_l = 0.0_f64;
        let mut sum_sq_r = 0.0_f64;

        let soft = |x: f64| -> f64 { if x.abs() > 1.0 { x.tanh() } else { x } };
        for i in 0..frames {
            let l_bus = (soft(self.scratch_mix[i * 2]) * master_gain) as f32;
            let r_bus = (soft(self.scratch_mix[i * 2 + 1]) * master_gain) as f32;

            peak_l = peak_l.max(l_bus.abs());
            peak_r = peak_r.max(r_bus.abs());
            sum_sq_l += (l_bus as f64) * (l_bus as f64);
            sum_sq_r += (r_bus as f64) * (r_bus as f64);

            let ramp = if self.ramp_pos < RAMP_SAMPLES {
                let k = (self.ramp_pos as f64 + 1.0) / (RAMP_SAMPLES as f64);
                self.ramp_pos += 1;
                k
            } else {
                1.0
            };

            out_interleaved[i * 2] = (l_bus as f64 * mon_g * ramp) as f32;
            out_interleaved[i * 2 + 1] = (r_bus as f64 * mon_g * ramp) as f32;
        }

        MixMeter {
            peak_l: peak_l.min(1.0),
            peak_r: peak_r.min(1.0),
            rms_l: ((sum_sq_l / frames as f64).sqrt() as f32).min(1.0),
            rms_r: ((sum_sq_r / frames as f64).sqrt() as f32).min(1.0),
        }
    }

    fn decode_clip_window(
        &mut self,
        clip: &AudioClip,
        path: &PathBuf,
        plan: &AudioPlan,
        rel_out_sample: usize,
        out_len: usize,
        dst_interleaved: &mut [f32],
    ) -> bool {
        let (src_window_start, src_window_len) = clip.window(plan.rate);
        let speed = clip.speed.clamp(0.1, 16.0);
        let pitch = clip.pitch_semitones;
        let complex = clip.is_reversed || (speed - 1.0).abs() >= 1e-4 || pitch.abs() >= 1e-4;

        let mut raw = std::mem::take(&mut self.scratch_raw);
        let decoder = match self.acquire_decoder(&clip.id, path) {
            Some(d) => d,
            None => {
                self.scratch_raw = raw;
                return false;
            }
        };

        if !complex {
            let src_pos = (src_window_start.max(0) as u64).saturating_add(rel_out_sample as u64);
            let ok = decoder.seek_to_sample(src_pos).is_ok();
            if ok {
                let _ = decoder.read_stereo_into(dst_interleaved);
            }
            self.scratch_raw = raw;
            return ok;
        }

        if clip.is_reversed {
            let total_src = ((src_window_len as f64) * speed).round() as i64;
            let start_rel = ((rel_out_sample as f64) * speed).round() as i64;
            let end_rel = (((rel_out_sample + out_len) as f64) * speed).round() as i64;
            let src_start_off = (total_src - end_rel).max(0);
            let src_end_off = (total_src - start_rel).max(src_start_off);
            let exact_src = (src_end_off - src_start_off) as usize;
            if exact_src == 0 {
                self.scratch_raw = raw;
                return true;
            }
            let raw_start = src_window_start.max(0) + src_start_off;
            if decoder.seek_to_sample(raw_start.max(0) as u64).is_err() {
                self.scratch_raw = raw;
                return false;
            }
            raw.resize(exact_src * 2, 0.0);
            raw.fill(0.0);
            let got = decoder
                .read_stereo_into(&mut raw[..exact_src * 2])
                .unwrap_or(0);
            if got == 0 {
                self.scratch_raw = raw;
                return true;
            }
            // Reverse the exact [raw_start .. raw_start + exact_src] window before any lookahead padding
            // so reversed samples are never shifted earlier by stretch lookahead.
            reverse_stereo(&mut raw[..exact_src * 2]);
            if (speed - 1.0).abs() < 1e-4 && pitch.abs() < 1e-4 {
                let copy_frames = out_len.min(exact_src);
                dst_interleaved[..copy_frames * 2].copy_from_slice(&raw[..copy_frames * 2]);
            } else {
                let padded = exact_src + 64;
                raw.resize(padded * 2, 0.0);
                raw[exact_src * 2..padded * 2].fill(0.0);
                let processed = stretch_and_pitch_stereo(&raw[..padded * 2], speed, pitch);
                let copy_frames = out_len.min(processed.len() / 2);
                dst_interleaved[..copy_frames * 2].copy_from_slice(&processed[..copy_frames * 2]);
            }
            self.scratch_raw = raw;
            return true;
        }

        let need_src_frames = (((out_len as f64) * speed).ceil() as usize).saturating_add(64);
        let raw_start = src_window_start.max(0) + ((rel_out_sample as f64) * speed).round() as i64;

        if decoder.seek_to_sample(raw_start.max(0) as u64).is_err() {
            self.scratch_raw = raw;
            return false;
        }
        raw.resize(need_src_frames * 2, 0.0);
        raw.fill(0.0);
        let got = decoder
            .read_stereo_into(&mut raw[..need_src_frames * 2])
            .unwrap_or(0);
        if got == 0 {
            self.scratch_raw = raw;
            return true;
        }
        let slice = &mut raw[..got * 2];
        let processed = stretch_and_pitch_stereo(slice, speed, pitch);
        let copy_frames = out_len.min(processed.len() / 2);
        dst_interleaved[..copy_frames * 2].copy_from_slice(&processed[..copy_frames * 2]);
        self.scratch_raw = raw;
        true
    }

    fn acquire_decoder(&mut self, clip_id: &str, path: &PathBuf) -> Option<&mut AudioDecoder> {
        self.use_tick += 1;
        let tick = self.use_tick;
        if let Some(pos) = self
            .decoders
            .iter()
            .position(|d| d.clip_id == clip_id && &d.path == path)
        {
            self.decoders[pos].last_used = tick;
            return Some(&mut self.decoders[pos].decoder);
        }

        let decoder = match AudioDecoder::open(path) {
            Ok(d) => d,
            Err(_) => {
                // Likely a video-only file with no audio track; remember so we don't re-probe every block.
                self.no_audio_paths.insert(path.clone());
                return None;
            }
        };

        if self.decoders.len() >= MAX_DECODERS
            && let Some((evict_idx, _)) = self
                .decoders
                .iter()
                .enumerate()
                .min_by_key(|(_, d)| d.last_used)
        {
            self.decoders.swap_remove(evict_idx);
        }
        self.decoders.push(CachedDecoder {
            clip_id: clip_id.to_string(),
            path: path.clone(),
            decoder,
            last_used: tick,
        });
        let idx = self.decoders.len() - 1;
        Some(&mut self.decoders[idx].decoder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::audio::{AudioClip, AudioPlan, Fade};
    use editor_core::time::Rate;
    use std::fs;
    use std::path::Path;

    fn write_ramp_wav_s16(path: &Path, sample_rate: u32, total_frames: usize) {
        let data_bytes = (total_frames * 2 * 2) as u32;
        let byte_rate = sample_rate * 4;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..total_frames {
            // Distinct ascending values up to sample 2000; 0 beyond 2000 so +64 leak would show.
            let v = ((i + 1).min(30_000)) as i16;
            out.extend_from_slice(&v.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        fs::write(path, out).expect("write ramp wav");
    }

    #[test]
    fn reversed_clip_does_not_shift_by_lookahead_samples() {
        let wav_path = std::env::temp_dir().join(format!(
            "dcs_reversed_align_{}_{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_ramp_wav_s16(&wav_path, 48_000, 4_000);

        // 48 fps => 1 frame = 1000 samples. Duration 1 frame => src_window_len = 1000.
        let plan = AudioPlan {
            fps: 48.0,
            rate: Rate::new(48, 1),
            duration_in_frames: 48,
            master_db: 0.0,
            bus_audio_eq: None,
            clips: vec![AudioClip {
                id: "c0".into(),
                track_id: "t0".into(),
                media_id: "m0".into(),
                from: 0,
                duration_in_frames: 1,
                source_start: 0,
                source_start_exact: 0.0,
                source_rate: Rate::new(48, 1),
                volume_db: 0.0,
                volume_keyframes: Vec::new(),
                fade_in: Fade {
                    frames: 0,
                    curve: 0.0,
                    curve_x: 0.52,
                },
                fade_out: Fade {
                    frames: 0,
                    curve: 0.0,
                    curve_x: 0.52,
                },
                muted: false,
                speed: 1.0,
                is_reversed: true,
                pitch_semitones: 0.0,
                eq: None,
                ducking: None,
            }],
            transitions: Vec::new(),
        };
        let files = HashMap::from([("m0".into(), wav_path.clone())]);
        let mut mixer = AudioMixer::new(Arc::new(plan), files);
        let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
        mixer.mix_block(0, &mut block, 1.0, false);

        // Ramp saturates soft-clip above 1.0 only if > 32767; values 1..=1000 are < 0.031 so linear.
        // RAMP_SAMPLES = 240 applies on block 0; sample 250 has ramp = 1.0 and must equal src[999 - 250] = src[749].
        let expected = 750.0_f32 / 32768.0_f32;
        let actual = block[250 * 2];
        assert!(
            (actual - expected).abs() < 2e-4,
            "reversed sample 250 should match src[749]={expected}, got {actual} (a +64 shift would be ~{})",
            814.0_f32 / 32768.0_f32
        );
        // Also check sample 251 descends by 1/32768, confirming reverse direction.
        assert!(
            block[251 * 2] < block[250 * 2],
            "reversed samples must descend: {} -> {}",
            block[250 * 2],
            block[251 * 2]
        );

        let _ = fs::remove_file(&wav_path);
    }
}
