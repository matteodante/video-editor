use crate::audio_mixer::{
    AUDIO_MIX_RATE, AudioMixer, BLOCK_FRAMES, LoudnessReading, MixMeter, StripMeter,
};
use crate::audio_ring::{RingConsumer, RingFrame, RingProducer, frame_ring};
use crate::schedule::Span;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use editor_core::audio::AudioPlan;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const RING_CAPACITY_FRAMES: usize = 4096;
/// The worker's mix-time histogram: 50 µs buckets up to 12.8 ms; the last bucket holds anything slower.
const MIX_TIME_BUCKET_NS: u64 = 50_000;
const MIX_TIME_BUCKETS: usize = 256;
const LIVE_START_PREFILL_FRAMES: usize = BLOCK_FRAMES * 2;
/// Bounded wait on play/seek for the opener thread to deliver decoders under the playhead before
/// starting to mix blocks. Commands (`Pause`, `Seek`, `Shutdown`) interrupt the wait within ~2 ms.
const DECODER_READY_TIMEOUT: Duration = Duration::from_millis(2_000);
const SAMPLE_BITS: u32 = 42;
const SAMPLE_MASK: u64 = (1_u64 << SAMPLE_BITS) - 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AudioTelemetry {
    pub sample_position: u64,
    pub time_seconds: f64,
    pub frame: usize,
    pub playing: bool,
    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
    pub underruns: u64,
    pub headless: bool,
    /// Every mixer strip's level (root tracks, then buses, in signal order) after the last mixed block.
    pub strips: Vec<StripLevel>,
    /// The master's loudness since playback last started from a new position.
    pub loudness: LoudnessReading,
    /// The output device's rate and channel count; zero when headless.
    pub output_rate: u32,
    pub output_channels: u16,
}

/// How long the audio worker's `mix_block` took per block while playing, how many decoders it opened
/// inline (always 0 when the opener thread is active), and how many it asked the opener thread for.
/// The `cpu_` figures are the worker thread's own CPU time over the same blocks (`cpu_blocks` is 0
/// where the platform has no per-thread clock): CPU time near the wall time means the block ran but
/// slowly (core, clock); wall time far above it means the thread waited.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MixTiming {
    pub blocks: u64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub inline_opens: u64,
    pub ahead_opens: u64,
    pub cpu_blocks: u64,
    pub cpu_p50_ms: f64,
    pub cpu_p95_ms: f64,
    pub cpu_p99_ms: f64,
    pub cpu_max_ms: f64,
}

/// A lock-free histogram of block times in [`MIX_TIME_BUCKET_NS`] buckets, with the exact maximum.
struct BlockTimes {
    counts: [AtomicU32; MIX_TIME_BUCKETS],
    max_ns: AtomicU64,
}

impl BlockTimes {
    fn new() -> Self {
        Self {
            counts: std::array::from_fn(|_| AtomicU32::new(0)),
            max_ns: AtomicU64::new(0),
        }
    }

    fn record(&self, took: Duration) {
        let ns = u64::try_from(took.as_nanos()).unwrap_or(u64::MAX);
        let bucket = ((ns / MIX_TIME_BUCKET_NS) as usize).min(MIX_TIME_BUCKETS - 1);
        self.counts[bucket].fetch_add(1, Ordering::Relaxed);
        self.max_ns.fetch_max(ns, Ordering::Relaxed);
    }

    /// Blocks, p50, p95, p99 (bucket upper edges: they round up by at most one bucket) and the maximum.
    fn summary(&self) -> (u64, f64, f64, f64, f64) {
        let counts: [u64; MIX_TIME_BUCKETS] =
            std::array::from_fn(|i| u64::from(self.counts[i].load(Ordering::Relaxed)));
        let blocks: u64 = counts.iter().sum();
        let at = |q: f64| {
            if blocks == 0 {
                return 0.0;
            }
            let rank = ((q * blocks as f64).ceil() as u64).clamp(1, blocks);
            let mut seen = 0;
            for (i, c) in counts.iter().enumerate() {
                seen += c;
                if seen >= rank {
                    return ((i as u64 + 1) * MIX_TIME_BUCKET_NS) as f64 / 1e6;
                }
            }
            (MIX_TIME_BUCKETS as u64 * MIX_TIME_BUCKET_NS) as f64 / 1e6
        };
        let max = self.max_ns.load(Ordering::Relaxed) as f64 / 1e6;
        (blocks, at(0.50), at(0.95), at(0.99), max)
    }
}

/// One mixer strip's level in [`AudioTelemetry`].
#[derive(Clone, Debug, PartialEq)]
pub struct StripLevel {
    pub id: String,
    pub meter: StripMeter,
}

/// What the worker last measured; the device callback never touches it.
#[derive(Default)]
struct MixSnapshot {
    strips: Vec<StripLevel>,
    loudness: LoudnessReading,
}

pub struct AudioClock {
    pos_and_epoch: AtomicU64,
    playing: AtomicBool,
    fps_bits: AtomicU64,
    peak_l_bits: AtomicU32,
    peak_r_bits: AtomicU32,
    rms_l_bits: AtomicU32,
    rms_r_bits: AtomicU32,
    underruns: AtomicU64,
    headless: AtomicBool,
    /// Whether the worker raised itself for a device (see [`AudioClock::realtime`]).
    realtime: AtomicBool,
    monitor_gain_bits: AtomicU32,
    monitor_muted: AtomicBool,
    flush_seq: AtomicU64,
    /// The epoch whose bounded span has been pushed to its last frame: once the ring empties, that span
    /// is over, and the silence after it is not an underrun.
    span_end_epoch: AtomicU64,
    /// The epoch the device callback last played a frame of: before the first frame of a new epoch (a
    /// seek, waiting for the worker to mix from the new position) silence is not an underrun either.
    played_epoch: AtomicU64,
    output_rate: AtomicU32,
    output_channels: AtomicU32,
    /// Total mixer PDC latency (samples) currently compensated in live presentation timestamps.
    pdc_latency_samples: AtomicU32,
    /// How long each `mix_block` of the worker took while playing, in wall time and in the worker's CPU
    /// time (see [`AudioClock::mix_timing`]).
    mix_wall: BlockTimes,
    mix_cpu: BlockTimes,
    inline_opens: AtomicU64,
    ahead_opens: AtomicU64,
    /// Written by the worker with `try_lock` (a reader holding it delays one publication), read by
    /// [`AudioClock::telemetry`].
    mix: Mutex<MixSnapshot>,
}

impl AudioClock {
    pub fn new(fps: f64) -> Self {
        Self {
            pos_and_epoch: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            fps_bits: AtomicU64::new(fps.max(1.0).to_bits()),
            peak_l_bits: AtomicU32::new(0),
            peak_r_bits: AtomicU32::new(0),
            rms_l_bits: AtomicU32::new(0),
            rms_r_bits: AtomicU32::new(0),
            underruns: AtomicU64::new(0),
            headless: AtomicBool::new(false),
            realtime: AtomicBool::new(false),
            monitor_gain_bits: AtomicU32::new(1.0_f32.to_bits()),
            monitor_muted: AtomicBool::new(false),
            flush_seq: AtomicU64::new(0),
            // No epoch is ever `u64::MAX`: nothing has ended or played yet.
            span_end_epoch: AtomicU64::new(u64::MAX),
            played_epoch: AtomicU64::new(u64::MAX),
            output_rate: AtomicU32::new(0),
            output_channels: AtomicU32::new(0),
            pdc_latency_samples: AtomicU32::new(0),
            mix_wall: BlockTimes::new(),
            mix_cpu: BlockTimes::new(),
            inline_opens: AtomicU64::new(0),
            ahead_opens: AtomicU64::new(0),
            mix: Mutex::new(MixSnapshot::default()),
        }
    }

    /// Total mixer PDC latency (samples) currently compensated in presentation timestamps.
    pub fn pdc_latency_samples(&self) -> u32 {
        self.pdc_latency_samples.load(Ordering::Acquire)
    }

    /// Whether the worker raised itself for a device: the time-constraint policy on macOS, the playback
    /// priority elsewhere. A headless worker does not.
    pub fn realtime(&self) -> bool {
        self.realtime.load(Ordering::Relaxed)
    }

    fn record_mix_time(
        &self,
        took: Duration,
        cpu: Option<Duration>,
        inline_opens: u64,
        ahead_opens: u64,
    ) {
        self.mix_wall.record(took);
        if let Some(cpu) = cpu {
            self.mix_cpu.record(cpu);
        }
        self.inline_opens.store(inline_opens, Ordering::Relaxed);
        self.ahead_opens.store(ahead_opens, Ordering::Relaxed);
    }

    /// The worker's mix time per block since the output started, from 50 µs histograms (percentiles are
    /// bucket upper edges, so they round up by at most 50 µs; the maxima are exact).
    pub fn mix_timing(&self) -> MixTiming {
        let (blocks, p50_ms, p95_ms, p99_ms, max_ms) = self.mix_wall.summary();
        let (cpu_blocks, cpu_p50_ms, cpu_p95_ms, cpu_p99_ms, cpu_max_ms) = self.mix_cpu.summary();
        MixTiming {
            blocks,
            p50_ms,
            p95_ms,
            p99_ms,
            max_ms,
            inline_opens: self.inline_opens.load(Ordering::Relaxed),
            ahead_opens: self.ahead_opens.load(Ordering::Relaxed),
            cpu_blocks,
            cpu_p50_ms,
            cpu_p95_ms,
            cpu_p99_ms,
            cpu_max_ms,
        }
    }

    fn pack(epoch: u64, sample: u64) -> u64 {
        (epoch << SAMPLE_BITS) | (sample & SAMPLE_MASK)
    }

    fn set_sample_position_and_bump_epoch(&self, sample: u64) -> u64 {
        let next_epoch = self.flush_seq.fetch_add(1, Ordering::AcqRel) + 1;
        self.pos_and_epoch
            .store(Self::pack(next_epoch, sample), Ordering::Release);
        next_epoch
    }

    fn bump_epoch_keep_sample(&self) -> u64 {
        let next_epoch = self.flush_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let _ = self
            .pos_and_epoch
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                Some(Self::pack(next_epoch, cur & SAMPLE_MASK))
            });
        next_epoch
    }

    fn advance_clock_if_epoch(&self, played_epoch: u64, next_sample: u64) {
        let _ = self
            .pos_and_epoch
            .try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
                if (cur >> SAMPLE_BITS) == played_epoch {
                    Some(Self::pack(played_epoch, next_sample))
                } else {
                    None
                }
            });
    }

    pub fn set_fps(&self, fps: f64) {
        self.fps_bits
            .store(fps.max(1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn fps(&self) -> f64 {
        f64::from_bits(self.fps_bits.load(Ordering::Relaxed)).max(1.0)
    }

    pub fn set_monitor(&self, volume: f32, muted: bool) {
        let clamped = if volume.is_finite() {
            volume.clamp(0.0, 2.0)
        } else {
            1.0
        };
        self.monitor_gain_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
        self.monitor_muted.store(muted, Ordering::Relaxed);
    }

    pub fn monitor(&self) -> (f32, bool) {
        (
            f32::from_bits(self.monitor_gain_bits.load(Ordering::Relaxed)),
            self.monitor_muted.load(Ordering::Relaxed),
        )
    }

    pub fn telemetry(&self) -> AudioTelemetry {
        let sample_position = self.pos_and_epoch.load(Ordering::Acquire) & SAMPLE_MASK;
        let time_seconds = (sample_position as f64) / (AUDIO_MIX_RATE as f64);
        let fps = self.fps();
        let (strips, loudness) = {
            let mix = self.mix.lock().unwrap_or_else(|e| e.into_inner());
            (mix.strips.clone(), mix.loudness)
        };
        AudioTelemetry {
            sample_position,
            time_seconds,
            frame: (time_seconds * fps).round().max(0.0) as usize,
            playing: self.playing.load(Ordering::Acquire),
            peak_l: f32::from_bits(self.peak_l_bits.load(Ordering::Relaxed)),
            peak_r: f32::from_bits(self.peak_r_bits.load(Ordering::Relaxed)),
            rms_l: f32::from_bits(self.rms_l_bits.load(Ordering::Relaxed)),
            rms_r: f32::from_bits(self.rms_r_bits.load(Ordering::Relaxed)),
            underruns: self.underruns.load(Ordering::Relaxed),
            headless: self.headless.load(Ordering::Relaxed),
            strips,
            loudness,
            output_rate: self.output_rate.load(Ordering::Relaxed),
            output_channels: self.output_channels.load(Ordering::Relaxed) as u16,
        }
    }

    fn set_output(&self, rate: u32, channels: u16) {
        self.output_rate.store(rate, Ordering::Relaxed);
        self.output_channels
            .store(u32::from(channels), Ordering::Relaxed);
    }
}

enum AudioCmd {
    Update(Arc<AudioPlan>, HashMap<String, PathBuf>),
    PlaySpan {
        from_frame: usize,
        end_frame: Option<usize>,
        rate: (u32, u32),
        repeat_frame: Option<usize>,
    },
    Seek(u64),
    Pause,
    Shutdown,
    Live {
        strip_id: String,
        volume_db: Option<f64>,
        pan: Option<f64>,
    },
    ReleaseLive(String),
}

fn frame_to_sample(frame: usize, fps: f64) -> u64 {
    ((frame as f64) * (AUDIO_MIX_RATE as f64) / fps.max(1.0))
        .round()
        .max(0.0) as u64
}

pub struct AudioOutput {
    tx: mpsc::Sender<AudioCmd>,
    clock: Arc<AudioClock>,
    thread: Option<JoinHandle<()>>,
}

impl AudioOutput {
    pub fn spawn(plan: Arc<AudioPlan>, files: HashMap<String, PathBuf>) -> Self {
        Self::spawn_with_mode(plan, files, false)
    }

    pub fn spawn_headless(plan: Arc<AudioPlan>, files: HashMap<String, PathBuf>) -> Self {
        Self::spawn_with_mode(plan, files, true)
    }

    fn spawn_with_mode(
        plan: Arc<AudioPlan>,
        files: HashMap<String, PathBuf>,
        force_headless: bool,
    ) -> Self {
        let clock = Arc::new(AudioClock::new(plan.fps));
        let (tx, rx) = mpsc::channel();
        let thread_clock = Arc::clone(&clock);
        let thread = thread::Builder::new()
            .name("engine audio".into())
            .spawn(move || audio_thread(plan, files, rx, thread_clock, force_headless))
            .ok();
        Self { tx, clock, thread }
    }

    pub fn clock(&self) -> &Arc<AudioClock> {
        &self.clock
    }

    pub fn telemetry(&self) -> AudioTelemetry {
        self.clock.telemetry()
    }

    pub fn set_monitor(&self, volume: f32, muted: bool) {
        self.clock.set_monitor(volume, muted);
    }

    pub fn update(&self, plan: Arc<AudioPlan>, files: HashMap<String, PathBuf>) {
        self.clock.set_fps(plan.fps);
        let _ = self.tx.send(AudioCmd::Update(plan, files));
    }

    pub fn play_from_frame(&self, frame: usize) {
        self.play_span(&Span::from(frame));
    }

    pub fn play_span(&self, span: &Span) {
        let _ = self.tx.send(AudioCmd::PlaySpan {
            from_frame: span.from,
            end_frame: span.end,
            rate: span.rate,
            repeat_frame: span.repeat,
        });
    }

    pub fn seek_frame(&self, frame: usize) {
        let sample = frame_to_sample(frame, self.clock.fps());
        let _ = self.tx.send(AudioCmd::Seek(sample));
    }

    pub fn pause(&self) {
        let _ = self.tx.send(AudioCmd::Pause);
    }

    /// Plays a fader or pan move on a mixer strip before the command that commits it (see
    /// [`AudioMixer::set_live`]).
    pub fn set_live(&self, strip_id: &str, volume_db: Option<f64>, pan: Option<f64>) {
        let _ = self.tx.send(AudioCmd::Live {
            strip_id: strip_id.to_owned(),
            volume_db,
            pan,
        });
    }

    /// Lets go of a live move (see [`AudioMixer::release_live`]).
    pub fn release_live(&self, strip_id: &str) {
        let _ = self.tx.send(AudioCmd::ReleaseLive(strip_id.to_owned()));
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        let _ = self.tx.send(AudioCmd::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct LiveStream {
    _stream: cpal::Stream,
    prod: RingProducer,
    disconnected: Arc<AtomicBool>,
}

struct FallbackResampler {
    out_rate: u32,
    out_ch: usize,
    scratch: Vec<RingFrame>,
    buffered_frames: usize,
    frac: f64,
    epoch: u64,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ResampleOutcome {
    last_epoch: Option<u64>,
    last_next_sample: Option<u64>,
    underrun: bool,
}

impl FallbackResampler {
    fn new(out_rate: u32, out_ch: usize) -> Self {
        Self {
            out_rate: out_rate.max(8000),
            out_ch: out_ch.max(1),
            scratch: vec![RingFrame::default(); RING_CAPACITY_FRAMES],
            buffered_frames: 0,
            frac: 0.0,
            epoch: 0,
        }
    }

    fn reset_for_epoch(&mut self, epoch: u64) {
        self.buffered_frames = 0;
        self.frac = 0.0;
        self.epoch = epoch;
    }

    fn render(
        &mut self,
        data: &mut [f32],
        target_epoch: u64,
        mut pull: impl FnMut(&mut [RingFrame], u64, u64) -> (usize, Option<u64>),
    ) -> ResampleOutcome {
        let out_frames = data.len() / self.out_ch;
        if out_frames == 0 {
            return ResampleOutcome::default();
        }
        if self.epoch < target_epoch {
            self.reset_for_epoch(target_epoch);
        }

        let ratio = (AUDIO_MIX_RATE as f64) / (self.out_rate as f64);
        let max_chunk_out = ((RING_CAPACITY_FRAMES.saturating_sub(4)) as f64 / ratio)
            .floor()
            .max(1.0) as usize;
        let max_chunk_floats = max_chunk_out * self.out_ch;

        let mut outcome = ResampleOutcome::default();
        let mut offset = 0usize;
        while offset < out_frames * self.out_ch {
            let remaining_floats = out_frames * self.out_ch - offset;
            let chunk_floats = remaining_floats.min(max_chunk_floats);
            let chunk = &mut data[offset..offset + chunk_floats];
            let chunk_out = chunk_floats / self.out_ch;

            let next_pos = self.frac + (chunk_out as f64) * ratio;
            let need_frames = (next_pos.floor() as usize + 2).min(RING_CAPACITY_FRAMES);
            if self.buffered_frames < need_frames {
                let want = need_frames - self.buffered_frames;
                let start = self.buffered_frames;
                let (got, seen_epoch) = pull(
                    &mut self.scratch[start..start + want],
                    target_epoch,
                    self.epoch,
                );
                if let Some(ep) = seen_epoch {
                    self.epoch = ep;
                }
                self.buffered_frames += got;
            }

            if self.buffered_frames == 0 {
                data[offset..].fill(0.0);
                self.frac = 0.0;
                outcome.underrun = true;
                break;
            }

            let mut hit_eof = false;
            for f in 0..chunk_out {
                let pos = self.frac + (f as f64) * ratio;
                let i0 = pos.floor() as usize;
                if i0 >= self.buffered_frames {
                    data[offset + f * self.out_ch..].fill(0.0);
                    hit_eof = true;
                    break;
                }
                let i1 = (i0 + 1).min(self.buffered_frames - 1);
                let t = (pos - i0 as f64) as f32;
                let f0 = self.scratch[i0];
                let f1 = self.scratch[i1];
                let l = f0.l * (1.0 - t) + f1.l * t;
                let r = f0.r * (1.0 - t) + f1.r * t;
                match self.out_ch {
                    1 => chunk[f] = 0.5 * (l + r),
                    2 => {
                        chunk[f * 2] = l;
                        chunk[f * 2 + 1] = r;
                    }
                    ch => {
                        let base = f * ch;
                        chunk[base] = l;
                        chunk[base + 1] = r;
                        chunk[base + 2..base + ch].fill(0.0);
                    }
                }
            }

            if hit_eof {
                let last = self.scratch[self.buffered_frames - 1];
                outcome.last_epoch = Some(last.epoch);
                outcome.last_next_sample = Some(last.next_sample);
                self.buffered_frames = 0;
                self.frac = 0.0;
                outcome.underrun = true;
                break;
            }

            let floor_next = next_pos.floor() as usize;
            let consumed = floor_next.min(self.buffered_frames);
            if consumed > 0 {
                let last = self.scratch[consumed - 1];
                outcome.last_epoch = Some(last.epoch);
                outcome.last_next_sample = Some(last.next_sample);
            }
            let rem = self.buffered_frames - consumed;
            if rem > 0 {
                self.scratch.copy_within(consumed..self.buffered_frames, 0);
            }
            self.buffered_frames = rem;
            if floor_next <= consumed {
                self.frac = next_pos - (consumed as f64);
            } else {
                self.frac = 0.0;
                outcome.underrun = true;
            }
            offset += chunk_floats;
        }
        outcome
    }
}

fn drain_stale_frames(cons: &mut RingConsumer, target_epoch: u64) {
    while let Some(front) = cons.try_peek() {
        if front.epoch < target_epoch {
            let _ = cons.try_pop();
        } else {
            break;
        }
    }
}

/// Whether silence the callback had to write is an underrun: the ring ran dry after the epoch's first
/// frame was played and before its span's last frame was pushed. A seek's new epoch waiting for its
/// first frames, a span boundary within one buffer, and the end of a bounded span are not.
fn is_underrun(
    clock: &AudioClock,
    ring_ran_dry: bool,
    epoch: u64,
    played_now: bool,
    ended: u64,
) -> bool {
    let started = played_now || clock.played_epoch.load(Ordering::Relaxed) == epoch;
    ring_ran_dry && started && ended != epoch
}

fn consume_48k_stereo(cons: &mut RingConsumer, clock: &AudioClock, data: &mut [f32]) {
    let target_epoch = clock.flush_seq.load(Ordering::Acquire);
    // Read before the ring: a marker set before this load means the span's last frame was already pushed.
    let ended_epoch = clock.span_end_epoch.load(Ordering::Acquire);
    drain_stale_frames(cons, target_epoch);
    if !clock.playing.load(Ordering::Acquire) {
        data.fill(0.0);
        return;
    }
    let out_frames = data.len() / 2;
    let mut written = 0usize;
    let mut played_epoch: Option<u64> = None;
    let mut last_next_sample: Option<u64> = None;
    let mut ring_ran_dry = false;
    while written < out_frames {
        let Some(front) = cons.try_peek() else {
            ring_ran_dry = true;
            break;
        };
        if front.epoch < target_epoch {
            let _ = cons.try_pop();
            continue;
        }
        if let Some(ep) = played_epoch
            && front.epoch != ep
        {
            break;
        }
        let Some(frame) = cons.try_pop() else {
            break;
        };
        played_epoch = Some(frame.epoch);
        last_next_sample = Some(frame.next_sample);
        data[written * 2] = frame.l;
        data[written * 2 + 1] = frame.r;
        written += 1;
    }
    if written < out_frames {
        data[written * 2..].fill(0.0);
        let epoch = played_epoch.unwrap_or(target_epoch);
        if is_underrun(
            clock,
            ring_ran_dry,
            epoch,
            played_epoch.is_some(),
            ended_epoch,
        ) {
            clock.underruns.fetch_add(1, Ordering::Relaxed);
        }
    }
    if let Some(ep) = played_epoch {
        clock.played_epoch.store(ep, Ordering::Relaxed);
    }
    if let (Some(ep), Some(next_s)) = (played_epoch, last_next_sample) {
        clock.advance_clock_if_epoch(ep, next_s);
    }
}

fn consume_resampled(
    cons: &mut RingConsumer,
    clock: &AudioClock,
    resampler: &mut FallbackResampler,
    data: &mut [f32],
) {
    let target_epoch = clock.flush_seq.load(Ordering::Acquire);
    let ended_epoch = clock.span_end_epoch.load(Ordering::Acquire);
    drain_stale_frames(cons, target_epoch);
    if resampler.epoch < target_epoch {
        resampler.reset_for_epoch(target_epoch);
    }
    if !clock.playing.load(Ordering::Acquire) {
        data.fill(0.0);
        return;
    }
    let already_buffered = resampler.buffered_frames > 0;
    let mut ring_ran_dry = false;
    let outcome = resampler.render(data, target_epoch, |dst, target_ep, cur_ep| {
        let mut count = 0usize;
        let mut active_ep = if already_buffered || cur_ep > 0 {
            Some(cur_ep)
        } else {
            None
        };
        while count < dst.len() {
            let Some(front) = cons.try_peek() else {
                ring_ran_dry = true;
                break;
            };
            if front.epoch < target_ep {
                let _ = cons.try_pop();
                continue;
            }
            match active_ep {
                Some(ep) if front.epoch != ep => {
                    if count == 0 && !already_buffered {
                        active_ep = Some(front.epoch);
                    } else {
                        break;
                    }
                }
                None => active_ep = Some(front.epoch),
                Some(_) => {}
            }
            let Some(frame) = cons.try_pop() else {
                break;
            };
            dst[count] = frame;
            count += 1;
        }
        (count, active_ep)
    });
    if outcome.underrun {
        let epoch = outcome.last_epoch.unwrap_or(resampler.epoch);
        let played_now = outcome.last_epoch.is_some();
        if is_underrun(clock, ring_ran_dry, epoch, played_now, ended_epoch) {
            clock.underruns.fetch_add(1, Ordering::Relaxed);
        }
    }
    if let Some(ep) = outcome.last_epoch {
        clock.played_epoch.store(ep, Ordering::Relaxed);
    }
    if let (Some(ep), Some(next_s)) = (outcome.last_epoch, outcome.last_next_sample) {
        clock.advance_clock_if_epoch(ep, next_s);
    }
}

/// The body of the device callback when the device runs at 48 kHz stereo. The callback only pops frames
/// from the preallocated ring, writes the device buffer and stores atomics: no allocation, lock, syscall
/// or I/O. Debug builds run it inside `assert_no_alloc`, so the test binary, which installs the
/// counting `AllocDisabler` as its global allocator, catches any allocator call on this path; release
/// builds compile the wrapper to a plain call.
fn device_callback_48k_stereo(cons: &mut RingConsumer, clock: &AudioClock, data: &mut [f32]) {
    assert_no_alloc::assert_no_alloc(|| consume_48k_stereo(cons, clock, data));
}

/// The body of the device callback for any other device rate or channel count (see
/// [`device_callback_48k_stereo`]); the resampler's scratch buffer is sized before the stream starts.
fn device_callback_resampled(
    cons: &mut RingConsumer,
    clock: &AudioClock,
    resampler: &mut FallbackResampler,
    data: &mut [f32],
) {
    assert_no_alloc::assert_no_alloc(|| consume_resampled(cons, clock, resampler, data));
}

/// The worker's budget for one block, as the mixer's perf gate states it (p99 per 512-frame block).
#[cfg(target_os = "macos")]
const MIX_BLOCK_BUDGET: Duration = Duration::from_micros(3_500);

/// The worker's own audio work interval (macOS): each block is one cycle due within `MIX_BLOCK_BUDGET`,
/// and the scheduler picks cores and clocks to meet that deadline. Per-block traces on a quiet M4: without
/// the interval about three blocks in four ran on efficiency cores at about 1.5 ms of CPU each (p99 3.5 to
/// 4.0 ms); with it all but one block in 5,500 ran on performance cores (p99 0.83 to 0.99 ms). A deadline
/// of the whole 10.7 ms period kept them on efficiency cores (p99 4.2 to 4.5 ms), and so did joining the
/// device's IO workgroup, which is meant for threads the IO thread triggers.
struct MixInterval {
    #[cfg(target_os = "macos")]
    joined: Option<editor_media::thread::AudioWorkInterval>,
    #[cfg(target_os = "macos")]
    failed: bool,
}

impl MixInterval {
    fn join() -> Self {
        #[cfg(target_os = "macos")]
        {
            match editor_media::thread::AudioWorkInterval::join_new(c"editor audio mix") {
                Ok(joined) => Self {
                    joined: Some(joined),
                    failed: false,
                },
                Err(e) => {
                    eprintln!("[rust-diag] audio_worker_interval_not_joined {e}");
                    Self {
                        joined: None,
                        failed: true,
                    }
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        Self {}
    }

    /// No interval: `start` and `finish` do nothing.
    fn none() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            joined: None,
            #[cfg(target_os = "macos")]
            failed: false,
        }
    }

    fn start(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(i) = self.joined.as_mut()
            && let Err(e) = i.start(MIX_BLOCK_BUDGET)
        {
            self.report(e);
        }
    }

    fn finish(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(i) = self.joined.as_mut()
            && let Err(e) = i.finish()
        {
            self.report(e);
        }
    }

    /// Logs the first failure only: one per block would flood the log.
    #[cfg(target_os = "macos")]
    fn report(&mut self, errno: i32) {
        if !self.failed {
            self.failed = true;
            eprintln!("[rust-diag] audio_worker_interval_failed errno {errno}");
        }
    }
}

/// Puts the worker under the time-constraint policy and in its own audio work interval, once it feeds a
/// device and its setup is done. The worker mixes a block about every 10.7 ms; under the policy it may take
/// half of each period (the least the kernel grants, over the 3.5 ms p99 budget) ahead of ordinary threads,
/// so other work delays it less: on an M4 with 4 busy processes, p99 0.9 ms against 2.2 ms without (one
/// 60 s run each).
///
/// Only a device has a deadline: each IO cycle takes frames from the ring. A headless worker paces itself
/// on the wall clock and nothing waits on its blocks, so it stays at the playback QoS class. Under the
/// policy, a worker running past its declared computation (the first `AudioWorkIntervalCreate` in a
/// process takes 55 to 100 ms, hence the join first; a debug build mixes a block in 8 to 23 ms) goes
/// behind every real-time thread still within its own: beside eight such threads (4 ms of every 10 ms
/// each) a headless worker had mixed no block 120 ms after play in 20 runs of 20 (quiet, its first block
/// lands in about 20 ms).
fn raise_for_device(clock: &AudioClock) -> MixInterval {
    // Joining makes the interval, the slow step, so it comes before the policy.
    let interval = MixInterval::join();
    let block = Duration::from_secs_f64(BLOCK_FRAMES as f64 / f64::from(AUDIO_MIX_RATE));
    let raised = editor_media::thread::mark_realtime(block, block / 2);
    if !raised {
        eprintln!("[rust-diag] audio_worker_priority_not_raised");
    }
    clock.realtime.store(raised, Ordering::Relaxed);
    interval
}

/// Undoes [`raise_for_device`] when the device goes and the worker carries on headless.
fn lower_for_headless(clock: &AudioClock, interval: &mut MixInterval) {
    *interval = MixInterval::none();
    editor_media::thread::clear_realtime();
    clock.realtime.store(false, Ordering::Relaxed);
}

fn try_open_cpal(clock: &Arc<AudioClock>) -> Option<LiveStream> {
    if std::env::var_os("EDITOR_AUDIO_HEADLESS").is_some_and(|v| v != "0" && !v.is_empty()) {
        return None;
    }
    let host = cpal::default_host();
    let device = host.default_output_device()?;
    let default_cfg = device.default_output_config().ok()?;
    let preferred = cpal::StreamConfig {
        channels: 2,
        sample_rate: AUDIO_MIX_RATE,
        buffer_size: cpal::BufferSize::Default,
    };

    let (prod, cons) = frame_ring(RING_CAPACITY_FRAMES);
    let disconnected = Arc::new(AtomicBool::new(false));
    let err_flag = Arc::clone(&disconnected);
    let cb_clock = Arc::clone(clock);

    let err_cb = move |_err| {
        err_flag.store(true, Ordering::Release);
    };

    if let Ok(stream) = build_48k_stereo_stream(&device, &preferred, cons, cb_clock, err_cb) {
        let _ = stream.play();
        clock.headless.store(false, Ordering::Relaxed);
        clock.set_output(AUDIO_MIX_RATE, 2);
        return Some(LiveStream {
            _stream: stream,
            prod,
            disconnected,
        });
    }

    let (prod2, mut cons2) = frame_ring(RING_CAPACITY_FRAMES);
    let err_flag2 = Arc::clone(&disconnected);
    let cb_clock2 = Arc::clone(clock);
    let cfg2 = default_cfg.config();
    let mut resampler = FallbackResampler::new(cfg2.sample_rate, cfg2.channels as usize);
    let stream = device
        .build_output_stream(
            cfg2,
            move |data: &mut [f32], _| {
                device_callback_resampled(&mut cons2, &cb_clock2, &mut resampler, data);
            },
            move |_| err_flag2.store(true, Ordering::Release),
            None,
        )
        .ok()?;
    let _ = stream.play();
    clock.headless.store(false, Ordering::Relaxed);
    clock.set_output(cfg2.sample_rate, cfg2.channels);
    Some(LiveStream {
        _stream: stream,
        prod: prod2,
        disconnected,
    })
}

fn build_48k_stereo_stream(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut cons: RingConsumer,
    clock: Arc<AudioClock>,
    err_cb: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error> {
    device.build_output_stream(
        *config,
        move |data: &mut [f32], _| {
            device_callback_48k_stereo(&mut cons, &clock, data);
        },
        err_cb,
        None,
    )
}

#[derive(Clone, Copy)]
struct ActiveSpan {
    start_sample: u64,
    end_sample: Option<u64>,
    repeat_sample: Option<u64>,
    rate_num: u32,
    rate_den: u32,
    timeline_frac: f64,
}

impl Default for ActiveSpan {
    fn default() -> Self {
        Self {
            start_sample: 0,
            end_sample: None,
            repeat_sample: None,
            rate_num: 1,
            rate_den: 1,
            timeline_frac: 0.0,
        }
    }
}

/// Converts a raw mixed timeline sample position into the audible presentation sample after
/// subtracting the mixer's cumulative PDC pipeline latency (clamped at `0` and at the active
/// playback start so live A/V stays synced without jumping backwards on non-zero play/seek).
#[inline]
fn pdc_presentation_sample(raw_next: u64, pdc_latency_samples: u32, span_start: u64) -> u64 {
    raw_next
        .saturating_sub(u64::from(pdc_latency_samples))
        .max(span_start)
}

fn resolve_span_bounds(
    end_frame: Option<usize>,
    repeat_frame: Option<usize>,
    rate: (u32, u32),
    total_frames: usize,
    fps: f64,
) -> (Option<u64>, Option<u64>) {
    let end_sample = end_frame.map(|e| frame_to_sample(e, fps));
    let Some(r) = repeat_frame else {
        return (end_sample, None);
    };
    let loop_end_frame = match end_frame {
        Some(e) => e,
        None if total_frames > 0 => total_frames,
        None => return (None, None),
    };
    if r.saturating_add(1) >= loop_end_frame {
        return (end_sample, None);
    }
    let num = u128::from(rate.0.max(1));
    let den = u128::from(rate.1.max(1));
    let len = (loop_end_frame - r) as u128;
    if num.is_multiple_of(den * len) {
        return (end_sample, None);
    }
    (
        Some(frame_to_sample(loop_end_frame, fps)),
        Some(frame_to_sample(r, fps)),
    )
}

fn clear_meters(clock: &AudioClock) {
    clock
        .peak_l_bits
        .store(0.0_f32.to_bits(), Ordering::Relaxed);
    clock
        .peak_r_bits
        .store(0.0_f32.to_bits(), Ordering::Relaxed);
    clock.rms_l_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
    clock.rms_r_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
    // Levels and the momentary and short-term windows drop; the integrated loudness of what played stays.
    let mut mix = clock.mix.lock().unwrap_or_else(|e| e.into_inner());
    for s in &mut mix.strips {
        s.meter = StripMeter {
            integrated: s.meter.integrated,
            volume_db: s.meter.volume_db,
            pan: s.meter.pan,
            ..StripMeter::default()
        };
    }
    mix.loudness.momentary = f64::NEG_INFINITY;
    mix.loudness.short_term = f64::NEG_INFINITY;
}

/// Publishes the strips' meters and the master loudness after a block; skipped (not waited for) while a
/// reader holds the snapshot. Allocates only when the strips changed.
fn publish_mix(clock: &AudioClock, mixer: &AudioMixer) {
    let Ok(mut mix) = clock.mix.try_lock() else {
        return;
    };
    let strips = &mixer.plan().strips;
    let meters = mixer.strip_meters();
    let same = mix.strips.len() == strips.len()
        && mix
            .strips
            .iter()
            .zip(strips.iter())
            .all(|(a, b)| a.id == b.id);
    if same {
        for (a, m) in mix.strips.iter_mut().zip(meters) {
            a.meter = *m;
        }
    } else {
        mix.strips = strips
            .iter()
            .zip(meters)
            .map(|(s, m)| StripLevel {
                id: s.id.clone(),
                meter: *m,
            })
            .collect();
    }
    mix.loudness = mixer.loudness();
}

fn store_meters(clock: &AudioClock, meter: MixMeter) {
    clock
        .peak_l_bits
        .store(meter.peak_l.to_bits(), Ordering::Relaxed);
    clock
        .peak_r_bits
        .store(meter.peak_r.to_bits(), Ordering::Relaxed);
    clock
        .rms_l_bits
        .store(meter.rms_l.to_bits(), Ordering::Relaxed);
    clock
        .rms_r_bits
        .store(meter.rms_r.to_bits(), Ordering::Relaxed);
}

fn audio_thread(
    plan: Arc<AudioPlan>,
    files: HashMap<String, PathBuf>,
    rx: mpsc::Receiver<AudioCmd>,
    clock: Arc<AudioClock>,
    force_headless: bool,
) {
    editor_media::thread::mark_playback();
    let mut mixer = AudioMixer::new(plan, files);
    mixer.enable_open_ahead();
    clock
        .pdc_latency_samples
        .store(mixer.total_pdc_latency_samples(), Ordering::Release);
    let mut live = if force_headless {
        None
    } else {
        try_open_cpal(&clock)
    };
    let mut interval = if live.is_some() {
        raise_for_device(&clock)
    } else {
        clock.headless.store(true, Ordering::Relaxed);
        MixInterval::none()
    };

    let mut playing = false;
    let mut pending_start_clock = false;
    let mut prefilled_frames: usize = 0;
    let mut waiting_decoders_since: Option<Instant> = None;
    let mut mix_sample: u64 = 0;
    let mut epoch: u64 = clock.flush_seq.load(Ordering::Acquire);
    let mut span = ActiveSpan::default();
    let mut draining_end_since: Option<Instant> = None;
    let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
    let mut rate_block = vec![0.0_f32; BLOCK_FRAMES * 8];
    let mut push_frames = vec![RingFrame::default(); BLOCK_FRAMES];
    let mut next_headless_tick = Instant::now();
    let mut last_reconnect = Instant::now();

    'outer: loop {
        loop {
            let cmd = if playing {
                match rx.try_recv() {
                    Ok(c) => c,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => break 'outer,
                }
            } else {
                match rx.recv() {
                    Ok(c) => c,
                    Err(_) => break 'outer,
                }
            };
            match cmd {
                AudioCmd::Update(p, f) => {
                    mixer.update(p, f);
                    clock
                        .pdc_latency_samples
                        .store(mixer.total_pdc_latency_samples(), Ordering::Release);
                    if playing {
                        mixer.prepare_at(mix_sample);
                    }
                    publish_mix(&clock, &mixer);
                    if !playing {
                        clear_meters(&clock);
                    }
                }
                AudioCmd::PlaySpan {
                    from_frame,
                    end_frame,
                    rate,
                    repeat_frame,
                } => {
                    let fps = clock.fps();
                    let start_sample = frame_to_sample(from_frame, fps);
                    let total_frames = mixer.plan().duration_in_frames.max(0) as usize;
                    let (end_sample, repeat_sample) =
                        resolve_span_bounds(end_frame, repeat_frame, rate, total_frames, fps);
                    mix_sample = start_sample;
                    span = ActiveSpan {
                        start_sample,
                        end_sample,
                        repeat_sample,
                        rate_num: rate.0.max(1),
                        rate_den: rate.1.max(1),
                        timeline_frac: 0.0,
                    };
                    draining_end_since = None;
                    mixer.seek(start_sample);
                    waiting_decoders_since = Some(Instant::now());
                    epoch = clock.set_sample_position_and_bump_epoch(start_sample);
                    playing = true;
                    if live.is_some() {
                        pending_start_clock = true;
                        prefilled_frames = 0;
                        clock.playing.store(false, Ordering::Release);
                    } else {
                        pending_start_clock = false;
                        prefilled_frames = 0;
                        clock.playing.store(true, Ordering::Release);
                    }
                    next_headless_tick = Instant::now();
                }
                AudioCmd::Seek(s) => {
                    mix_sample = s;
                    span.start_sample = s;
                    span.timeline_frac = 0.0;
                    draining_end_since = None;
                    mixer.seek(s);
                    waiting_decoders_since = playing.then(Instant::now);
                    epoch = clock.set_sample_position_and_bump_epoch(s);
                    if pending_start_clock {
                        prefilled_frames = 0;
                    }
                    if !playing {
                        clear_meters(&clock);
                    }
                }
                AudioCmd::Pause => {
                    playing = false;
                    pending_start_clock = false;
                    prefilled_frames = 0;
                    waiting_decoders_since = None;
                    draining_end_since = None;
                    clock.playing.store(false, Ordering::Release);
                    epoch = clock.bump_epoch_keep_sample();
                    clear_meters(&clock);
                }
                AudioCmd::Shutdown => break 'outer,
                AudioCmd::Live {
                    strip_id,
                    volume_db,
                    pan,
                } => mixer.set_live(&strip_id, volume_db, pan),
                AudioCmd::ReleaseLive(strip_id) => mixer.release_live(&strip_id),
            }
        }

        if !playing {
            continue;
        }

        let pdc_pre = mixer.total_pdc_latency_samples();
        let effective_end = match (span.end_sample, span.repeat_sample) {
            (Some(end_s), None) => Some(end_s.saturating_add(u64::from(pdc_pre))),
            (end, _) => end,
        };

        if let Some(end_s) = effective_end
            && mix_sample >= end_s
        {
            if let Some(rep_s) = span.repeat_sample {
                mix_sample = rep_s;
                span.start_sample = rep_s;
                span.timeline_frac = 0.0;
                draining_end_since = None;
                mixer.seek(rep_s);
                waiting_decoders_since = Some(Instant::now());
            } else {
                if let Some(ref l) = live
                    && !l.disconnected.load(Ordering::Acquire)
                    && l.prod.occupied_len() > 0
                {
                    let started = draining_end_since.get_or_insert_with(Instant::now);
                    if started.elapsed() < Duration::from_millis(120) {
                        thread::sleep(Duration::from_millis(3));
                        continue;
                    }
                }
                playing = false;
                pending_start_clock = false;
                prefilled_frames = 0;
                waiting_decoders_since = None;
                draining_end_since = None;
                clock.playing.store(false, Ordering::Release);
                clear_meters(&clock);
                continue;
            }
        }

        if let Some(ref l) = live
            && l.disconnected.load(Ordering::Acquire)
            && last_reconnect.elapsed() > Duration::from_millis(500)
        {
            live = try_open_cpal(&clock);
            if live.is_none() {
                clock.headless.store(true, Ordering::Relaxed);
                lower_for_headless(&clock, &mut interval);
                if pending_start_clock {
                    pending_start_clock = false;
                    prefilled_frames = 0;
                    clock.playing.store(true, Ordering::Release);
                }
            }
            last_reconnect = Instant::now();
        }

        let rate_f64 = (span.rate_num as f64) / (span.rate_den as f64);
        let is_unit_rate = span.rate_num == span.rate_den;

        // On play or seek, hold mixing until the opener thread delivers decoders for clips under
        // the playhead (bounded timeout; waking every <= 2 ms so commands cancel immediately).
        if let Some(since) = waiting_decoders_since {
            let ready_frames = if is_unit_rate {
                match span.end_sample {
                    Some(end_s) => {
                        end_s.saturating_sub(mix_sample).min(BLOCK_FRAMES as u64) as usize
                    }
                    None => BLOCK_FRAMES,
                }
            } else {
                let raw = ((BLOCK_FRAMES as f64) * rate_f64).ceil().max(1.0) as usize;
                let capped = raw.min(BLOCK_FRAMES * 4);
                match span.end_sample {
                    Some(end_s) => (end_s.saturating_sub(mix_sample) as usize).min(capped),
                    None => capped,
                }
            };
            if mixer.decoders_ready_at(mix_sample, ready_frames)
                || since.elapsed() >= DECODER_READY_TIMEOUT
            {
                waiting_decoders_since = None;
                next_headless_tick = Instant::now();
            } else {
                let remaining = DECODER_READY_TIMEOUT.saturating_sub(since.elapsed());
                mixer.wait_opened_step(remaining.min(Duration::from_millis(2)));
                continue;
            }
        }

        if live.is_none() {
            let now = Instant::now();
            if now < next_headless_tick {
                thread::sleep((next_headless_tick - now).min(Duration::from_millis(5)));
                continue;
            }
        } else if let Some(ref l) = live
            && l.prod.vacant_len() < BLOCK_FRAMES
        {
            thread::sleep(Duration::from_millis(3));
            continue;
        }

        let out_frames = if is_unit_rate {
            match effective_end {
                Some(end_s) => (end_s - mix_sample).min(BLOCK_FRAMES as u64) as usize,
                None => BLOCK_FRAMES,
            }
        } else if let Some(end_s) = effective_end {
            let rem = (end_s.saturating_sub(mix_sample) as f64) - span.timeline_frac;
            let max_out = (rem / rate_f64).ceil().max(1.0) as usize;
            BLOCK_FRAMES.min(max_out)
        } else {
            BLOCK_FRAMES
        };
        if out_frames == 0 {
            if pending_start_clock {
                pending_start_clock = false;
                prefilled_frames = 0;
                clock.playing.store(true, Ordering::Release);
            }
            continue;
        }

        let (mon_g, mon_m) = clock.monitor();
        interval.start();
        let cpu_started = editor_media::thread::thread_cpu_time();
        let mix_started = Instant::now();
        let (meter, src_frames, next_frac, pdc_latency) = if is_unit_rate {
            let meter = mixer.mix_block(mix_sample, &mut block[..out_frames * 2], mon_g, mon_m);
            let pdc = mixer.total_pdc_latency_samples();
            for i in 0..out_frames {
                let raw_next = mix_sample + i as u64 + 1;
                push_frames[i] = RingFrame {
                    epoch,
                    next_sample: pdc_presentation_sample(raw_next, pdc, span.start_sample),
                    l: block[i * 2],
                    r: block[i * 2 + 1],
                };
            }
            (meter, out_frames, 0.0, pdc)
        } else {
            let adv = span.timeline_frac + (out_frames as f64) * rate_f64;
            let mut src_frames = adv.floor() as usize;
            let mut next_frac = adv - (src_frames as f64);
            if let Some(end_s) = effective_end {
                let max_src = (end_s - mix_sample) as usize;
                if src_frames >= max_src {
                    src_frames = max_src;
                    next_frac = 0.0;
                }
            }
            let meter = if src_frames > 0 && rate_f64 <= 4.0 {
                rate_block.resize(src_frames * 2, 0.0);
                let m =
                    mixer.mix_block(mix_sample, &mut rate_block[..src_frames * 2], mon_g, mon_m);
                let max_idx = src_frames - 1;
                for i in 0..out_frames {
                    let pos = if out_frames > 1 {
                        (i as f64) * (max_idx as f64) / ((out_frames - 1) as f64)
                    } else {
                        0.0
                    };
                    let i0 = (pos.floor() as usize).min(max_idx);
                    let i1 = (i0 + 1).min(max_idx);
                    let t = (pos - i0 as f64) as f32;
                    block[i * 2] = rate_block[i0 * 2] * (1.0 - t) + rate_block[i1 * 2] * t;
                    block[i * 2 + 1] =
                        rate_block[i0 * 2 + 1] * (1.0 - t) + rate_block[i1 * 2 + 1] * t;
                }
                m
            } else {
                block[..out_frames * 2].fill(0.0);
                MixMeter::default()
            };
            let pdc = mixer.total_pdc_latency_samples();
            for i in 0..out_frames {
                let step = ((span.timeline_frac + ((i + 1) as f64) * rate_f64).floor() as usize)
                    .min(src_frames);
                let raw_next = mix_sample + step as u64;
                push_frames[i] = RingFrame {
                    epoch,
                    next_sample: pdc_presentation_sample(raw_next, pdc, span.start_sample),
                    l: block[i * 2],
                    r: block[i * 2 + 1],
                };
            }
            (meter, src_frames, next_frac, pdc)
        };
        clock
            .pdc_latency_samples
            .store(pdc_latency, Ordering::Release);
        let took = mix_started.elapsed();
        let cpu = cpu_started.zip(editor_media::thread::thread_cpu_time());
        interval.finish();
        clock.record_mix_time(
            took,
            cpu.map(|(a, b)| b.saturating_sub(a)),
            mixer.inline_opens(),
            mixer.opens_requested(),
        );

        store_meters(&clock, meter);
        publish_mix(&clock, &mixer);
        if let Some(ref mut l) = live {
            let pushed = l.prod.push_slice(&push_frames[..out_frames]);
            if pushed > 0 {
                if is_unit_rate {
                    mix_sample += pushed as u64;
                } else {
                    let pushed_src = ((span.timeline_frac + (pushed as f64) * rate_f64).floor()
                        as usize)
                        .min(src_frames);
                    mix_sample += pushed_src as u64;
                }
                span.timeline_frac = if pushed == out_frames { next_frac } else { 0.0 };
            }
            if span.repeat_sample.is_none() && effective_end.is_some_and(|e| mix_sample >= e) {
                clock.span_end_epoch.store(epoch, Ordering::Release);
            }
            if pending_start_clock {
                prefilled_frames += pushed;
                if prefilled_frames >= LIVE_START_PREFILL_FRAMES
                    || effective_end.is_some_and(|e| mix_sample >= e)
                    || l.prod.vacant_len() < BLOCK_FRAMES
                {
                    pending_start_clock = false;
                    prefilled_frames = 0;
                    clock.playing.store(true, Ordering::Release);
                }
            }
        } else {
            mix_sample += src_frames as u64;
            span.timeline_frac = next_frac;
            let presented = pdc_presentation_sample(mix_sample, pdc_latency, span.start_sample);
            clock.advance_clock_if_epoch(epoch, presented);
            let block_dur = Duration::from_secs_f64((out_frames as f64) / (AUDIO_MIX_RATE as f64));
            next_headless_tick += block_dur;
            if next_headless_tick + Duration::from_millis(100) < Instant::now() {
                next_headless_tick = Instant::now();
            }
        }
    }

    clock.playing.store(false, Ordering::Release);
    drop(live);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_sine_frames(
        prod: &mut RingProducer,
        epoch: u64,
        start_sample: u64,
        count: usize,
        freq: f64,
    ) {
        let frames: Vec<RingFrame> = (0..count)
            .map(|i| {
                let s = start_sample + i as u64;
                let phase =
                    2.0 * std::f64::consts::PI * freq * (s as f64) / (AUDIO_MIX_RATE as f64);
                let l = phase.sin() as f32;
                let r = (phase * 0.5).cos() as f32;
                RingFrame {
                    epoch,
                    next_sample: s + 1,
                    l,
                    r,
                }
            })
            .collect();
        assert_eq!(prod.push_slice(&frames), count);
    }

    #[test]
    fn resampler_44100_96000_mono_and_surround_preserve_phase_and_clock() {
        let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
        let clock = Arc::new(AudioClock::new(30.0));
        clock.playing.store(true, Ordering::Release);
        let mut resampler = FallbackResampler::new(44_100, 2);
        push_sine_frames(&mut prod, 0, 0, 3_000, 440.0);

        let mut prev_l: Option<f32> = None;
        for _ in 0..4 {
            let mut out = vec![0.0_f32; 512 * 2];
            consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
            assert_eq!(clock.underruns.load(Ordering::Relaxed), 0);
            if let Some(pl) = prev_l {
                assert!(
                    (out[0] - pl).abs() < 0.08,
                    "callback boundary discontinuity: {pl} -> {}",
                    out[0]
                );
            }
            prev_l = Some(out[511 * 2]);
        }
        assert_eq!(clock.telemetry().sample_position, 2229);

        let (mut prod96, mut cons96) = frame_ring(RING_CAPACITY_FRAMES);
        let clock96 = Arc::new(AudioClock::new(30.0));
        clock96.playing.store(true, Ordering::Release);
        let mut resampler96 = FallbackResampler::new(96_000, 2);
        push_sine_frames(&mut prod96, 0, 0, 1_024, 440.0);
        let mut out96 = vec![0.0_f32; 1024 * 2];
        consume_resampled(&mut cons96, &clock96, &mut resampler96, &mut out96);
        assert_eq!(clock96.underruns.load(Ordering::Relaxed), 0);
        assert_eq!(clock96.telemetry().sample_position, 512);

        let (mut prod_ch, mut cons_ch) = frame_ring(RING_CAPACITY_FRAMES);
        let clock_ch = Arc::new(AudioClock::new(30.0));
        clock_ch.playing.store(true, Ordering::Release);
        prod_ch.push_slice(&[
            RingFrame {
                epoch: 0,
                next_sample: 1,
                l: 0.4,
                r: -0.2,
            },
            RingFrame {
                epoch: 0,
                next_sample: 2,
                l: 0.8,
                r: 0.2,
            },
        ]);
        let mut mono_resampler = FallbackResampler::new(48_000, 1);
        let mut mono_out = vec![99.0_f32; 4];
        consume_resampled(&mut cons_ch, &clock_ch, &mut mono_resampler, &mut mono_out);
        assert!((mono_out[0] - 0.1).abs() < 1e-6);
        assert!((mono_out[1] - 0.5).abs() < 1e-6);
        assert_eq!(mono_out[2], 0.0, "short read tail must be zero-filled");
        assert_eq!(mono_out[3], 0.0);
        assert_eq!(clock_ch.underruns.load(Ordering::Relaxed), 1);

        let (mut prod_4ch, mut cons_4ch) = frame_ring(RING_CAPACITY_FRAMES);
        let clock_4ch = Arc::new(AudioClock::new(30.0));
        clock_4ch.playing.store(true, Ordering::Release);
        prod_4ch.push_slice(&[
            RingFrame {
                epoch: 0,
                next_sample: 1,
                l: 0.3,
                r: -0.7,
            },
            RingFrame {
                epoch: 0,
                next_sample: 2,
                l: 0.5,
                r: -0.1,
            },
            RingFrame {
                epoch: 0,
                next_sample: 3,
                l: 0.0,
                r: 0.0,
            },
        ]);
        let mut resampler_4ch = FallbackResampler::new(48_000, 4);
        let mut out_4ch = vec![99.0_f32; 2 * 4];
        consume_resampled(&mut cons_4ch, &clock_4ch, &mut resampler_4ch, &mut out_4ch);
        assert!((out_4ch[0] - 0.3).abs() < 1e-6);
        assert!((out_4ch[1] + 0.7).abs() < 1e-6);
        assert_eq!(out_4ch[2], 0.0);
        assert_eq!(out_4ch[3], 0.0);
        assert!((out_4ch[4] - 0.5).abs() < 1e-6);
        assert!((out_4ch[5] + 0.1).abs() < 1e-6);
        assert_eq!(out_4ch[6], 0.0);
        assert_eq!(out_4ch[7], 0.0);
    }

    /// The test binary's allocator: counts (with the `warn_debug` dev feature) every allocator call made
    /// inside `assert_no_alloc` on the calling thread. Release test builds have no checker to install.
    #[cfg(debug_assertions)]
    #[global_allocator]
    static ALLOCATIONS: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

    #[cfg(debug_assertions)]
    #[test]
    fn the_device_callbacks_never_call_the_allocator() {
        // Negative control: the checker sees an allocation made inside the scope.
        assert_no_alloc::reset_violation_count();
        let boxed = assert_no_alloc::assert_no_alloc(|| std::hint::black_box(vec![1u8; 64]));
        assert!(
            assert_no_alloc::violation_count() > 0,
            "the allocation checker is not installed"
        );
        drop(boxed);

        // Everything the callbacks touch is made before the stream starts, as in `try_open_cpal`.
        let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
        let clock = Arc::new(AudioClock::new(30.0));
        clock.playing.store(true, Ordering::Release);
        let mut out = vec![0.0_f32; 512 * 2];
        let (mut prod_rs, mut cons_rs) = frame_ring(RING_CAPACITY_FRAMES);
        let clock_rs = Arc::new(AudioClock::new(30.0));
        clock_rs.playing.store(true, Ordering::Release);
        let mut resampler = FallbackResampler::new(44_100, 6);
        let mut out_rs = vec![0.0_f32; 470 * 6];

        assert_no_alloc::reset_violation_count();
        // Steady playback, a seek that flushes stale frames, a short read (underrun) and a paused clock.
        push_sine_frames(&mut prod, 0, 0, 1_024, 440.0);
        push_sine_frames(&mut prod_rs, 0, 0, 1_024, 440.0);
        let before = assert_no_alloc::violation_count();
        device_callback_48k_stereo(&mut cons, &clock, &mut out);
        device_callback_resampled(&mut cons_rs, &clock_rs, &mut resampler, &mut out_rs);
        assert_eq!(assert_no_alloc::violation_count(), before);

        let epoch = clock.set_sample_position_and_bump_epoch(96_000);
        let epoch_rs = clock_rs.set_sample_position_and_bump_epoch(96_000);
        push_sine_frames(&mut prod, epoch, 96_000, 700, 440.0);
        push_sine_frames(&mut prod_rs, epoch_rs, 96_000, 700, 440.0);
        let before = assert_no_alloc::violation_count();
        for _ in 0..3 {
            device_callback_48k_stereo(&mut cons, &clock, &mut out);
            device_callback_resampled(&mut cons_rs, &clock_rs, &mut resampler, &mut out_rs);
        }
        clock.playing.store(false, Ordering::Release);
        clock_rs.playing.store(false, Ordering::Release);
        device_callback_48k_stereo(&mut cons, &clock, &mut out);
        device_callback_resampled(&mut cons_rs, &clock_rs, &mut resampler, &mut out_rs);
        assert_eq!(
            assert_no_alloc::violation_count(),
            before,
            "a device callback called the allocator"
        );
        assert!(
            clock.underruns.load(Ordering::Relaxed) > 0,
            "the underrun path did not run"
        );
        assert!(clock_rs.underruns.load(Ordering::Relaxed) > 0);
    }

    #[test]
    fn flush_epoch_discards_only_pre_seek_frames_and_keeps_post_seek_blocks() {
        let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
        let clock = Arc::new(AudioClock::new(30.0));
        clock.playing.store(true, Ordering::Release);

        let stale: Vec<RingFrame> = (0..256)
            .map(|i| RingFrame {
                epoch: 0,
                next_sample: i + 1,
                l: -1.0,
                r: -1.0,
            })
            .collect();
        prod.push_slice(&stale);

        let new_epoch = clock.set_sample_position_and_bump_epoch(48_000);
        let post_seek: Vec<RingFrame> = (0..512)
            .map(|i| RingFrame {
                epoch: new_epoch,
                next_sample: 48_000 + i + 1,
                l: 0.25,
                r: 0.75,
            })
            .collect();
        prod.push_slice(&post_seek);

        let mut out = vec![0.0_f32; 512 * 2];
        consume_48k_stereo(&mut cons, &clock, &mut out);
        assert_eq!(clock.underruns.load(Ordering::Relaxed), 0);
        assert!((out[0] - 0.25).abs() < 1e-6);
        assert!((out[1] - 0.75).abs() < 1e-6);
        assert!((out[511 * 2] - 0.25).abs() < 1e-6);
        assert_eq!(clock.telemetry().sample_position, 48_512);
    }

    fn frames(epoch: u64, from: u64, n: u64) -> Vec<RingFrame> {
        (0..n)
            .map(|i| RingFrame {
                epoch,
                next_sample: from + i + 1,
                l: 0.1,
                r: 0.1,
            })
            .collect()
    }

    #[test]
    fn only_a_ring_that_runs_dry_in_the_middle_of_a_span_counts_as_an_underrun() {
        let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
        let clock = Arc::new(AudioClock::new(30.0));
        clock.playing.store(true, Ordering::Release);
        let underruns = || clock.underruns.load(Ordering::Relaxed);
        let mut out = vec![0.0_f32; 512 * 2];
        let e1 = clock.set_sample_position_and_bump_epoch(0);

        // Waiting for a new position's first frames (the worker is still mixing them).
        consume_48k_stereo(&mut cons, &clock, &mut out);
        assert_eq!(underruns(), 0, "waiting for the first frames");

        // A seek lands inside the buffer: the old position's frames stop, the new ones start next time.
        prod.push_slice(&frames(e1, 0, 256));
        prod.push_slice(&frames(e1 + 1, 48_000, 512));
        consume_48k_stereo(&mut cons, &clock, &mut out);
        assert_eq!(underruns(), 0, "a span boundary inside the buffer");
        assert_eq!(out[255 * 2], 0.1);
        assert_eq!(out[256 * 2], 0.0);

        // Playing, then the ring runs dry: an underrun.
        let e2 = clock.set_sample_position_and_bump_epoch(48_000);
        assert_eq!(e2, e1 + 1);
        consume_48k_stereo(&mut cons, &clock, &mut out);
        assert_eq!(underruns(), 0);
        consume_48k_stereo(&mut cons, &clock, &mut out);
        assert_eq!(underruns(), 1, "the ring ran dry while playing");

        // The end of a bounded span: the worker marked its last frame as pushed.
        prod.push_slice(&frames(e2, 48_512, 100));
        clock.span_end_epoch.store(e2, Ordering::Release);
        consume_48k_stereo(&mut cons, &clock, &mut out);
        consume_48k_stereo(&mut cons, &clock, &mut out);
        assert_eq!(underruns(), 1, "the span ended");
    }

    #[test]
    fn the_resampling_callback_counts_underruns_the_same_way() {
        let (mut prod, mut cons) = frame_ring(RING_CAPACITY_FRAMES);
        let clock = Arc::new(AudioClock::new(30.0));
        clock.playing.store(true, Ordering::Release);
        let underruns = || clock.underruns.load(Ordering::Relaxed);
        let mut resampler = FallbackResampler::new(44_100, 2);
        let mut out = vec![0.0_f32; 441 * 2];
        let e1 = clock.set_sample_position_and_bump_epoch(0);

        consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
        assert_eq!(underruns(), 0, "waiting for the first frames");

        prod.push_slice(&frames(e1, 0, 2_000));
        for _ in 0..3 {
            consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
        }
        assert_eq!(underruns(), 0);
        for _ in 0..3 {
            consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
        }
        assert!(underruns() >= 1, "the ring ran dry while playing");

        let before = underruns();
        let e2 = clock.set_sample_position_and_bump_epoch(96_000);
        prod.push_slice(&frames(e2, 96_000, 700));
        clock.span_end_epoch.store(e2, Ordering::Release);
        for _ in 0..4 {
            consume_resampled(&mut cons, &clock, &mut resampler, &mut out);
        }
        assert_eq!(underruns(), before, "the span ended");
    }

    #[test]
    fn pdc_presentation_sample_subtracts_latency_and_clamps_cleanly() {
        assert_eq!(pdc_presentation_sample(0, 256, 0), 0);
        assert_eq!(pdc_presentation_sample(100, 256, 0), 0);
        assert_eq!(pdc_presentation_sample(256, 256, 0), 0);
        assert_eq!(pdc_presentation_sample(512, 256, 0), 256);
        assert_eq!(pdc_presentation_sample(48_100, 256, 48_000), 48_000);
        assert_eq!(pdc_presentation_sample(48_512, 256, 48_000), 48_256);
    }

    #[test]
    fn headless_playback_compensates_audio_clock_for_mixer_pdc_latency() {
        use editor_core::audio::mixer::{MixStrip, StripKind};
        use editor_core::audio_dsp::ChannelStripDsp;
        use editor_core::time::Rate;

        let mut dsp = ChannelStripDsp::default();
        dsp.voice_isolation.enabled = true;
        dsp.voice_isolation.amount = 1.0; // 256-sample latency

        let plan = AudioPlan {
            fps: 30.0,
            rate: Rate::new(30, 1),
            duration_in_frames: 30,
            master_db: 0.0,
            bus_audio_eq: None,
            clips: Vec::new(),
            transitions: Vec::new(),
            strips: vec![MixStrip {
                id: "track-vi".into(),
                kind: StripKind::Track,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                output: None,
                sends: Vec::new(),
                volume_lane: Vec::new(),
                pan_lane: Vec::new(),
                dsp,
                sidechain_source: None,
                plugins: Vec::new(),
            }],
        };

        let output = AudioOutput::spawn_headless(Arc::new(plan), HashMap::new());
        let deadline = Instant::now() + Duration::from_secs(2);
        while output.clock().pdc_latency_samples() != 256 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(output.clock().pdc_latency_samples(), 256);

        // Play bounded 1-frame span (1600 samples @ 30fps): with 256-sample PDC tail flush,
        // clock must converge to 1600 (never running 256 samples ahead).
        output.play_span(&Span {
            from: 0,
            end: Some(1),
            rate: (1, 1),
            repeat: None,
        });
        let play_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < play_deadline {
            let t = output.telemetry();
            if !t.playing && t.sample_position >= 1_600 {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let tel = output.telemetry();
        assert_eq!(tel.sample_position, 1_600);
    }
}
