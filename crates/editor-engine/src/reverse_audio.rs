//! Reverse audio for J/K/L shuttle at -1x, -2x and -4x.
//!
//! The forward mixer only plays forwards, and it re-arms a fade-in whenever a block does not follow the previous one.
//! So reverse audio is made in chunks: each chunk mixes a short forward window with a pre-roll in front (the re-armed
//! ramp and the EQ settle inside the pre-roll, which is dropped), reverses it, averages `speed` source samples into one
//! output sample, and crossfades its head over the previous chunk's tail. A thread of its own stays a few chunks ahead
//! of an output stream of its own, so the forward output and its clock are never touched.
//!
//! The [`ReverseClock`] is the playhead: the source sample under the audio the device has played, which the producer
//! follows to draw the matching video frame.

use crate::audio_mixer::{AUDIO_MIX_RATE, AudioMixer, BLOCK_FRAMES};
use crate::audio_out::AudioTelemetry;
use crate::audio_ring::{RingConsumer, RingFrame, RingProducer, frame_ring};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use editor_core::audio::AudioPlan;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The shuttle speeds reverse play accepts.
pub const REVERSE_SPEEDS: [u32; 3] = [1, 2, 4];
/// Output frames per chunk. Each chunk costs one backward decoder seek, so a longer chunk mixes faster; a shorter one
/// answers a stop sooner. Chosen from the measured sweep (`media_viewer_bench`, reverse audio section).
pub const CHUNK_FRAMES: usize = 4096;
/// Output frames each chunk overlaps the next by, for the crossfade.
pub const CROSSFADE_FRAMES: usize = 256;
/// Source frames mixed and dropped in front of each window: longer than the mixer's 240-sample ramp, so the ramp and
/// the EQ filters settle before the samples that are kept.
pub const PREROLL_FRAMES: usize = 1024;
const AHEAD_CHUNKS: u64 = 3;
const RING_FRAMES: usize = CHUNK_FRAMES * (AHEAD_CHUNKS as usize + 2);
const DECLICK_STEP: f32 = 1.0 / 128.0;
const POLL: Duration = Duration::from_millis(2);
const EPOCH_SHIFT: u32 = 42;
const INDEX_MASK: u64 = (1_u64 << EPOCH_SHIFT) - 1;

pub fn is_reverse_speed(speed: u32) -> bool {
    REVERSE_SPEEDS.contains(&speed)
}

/// The first 48 kHz timeline sample of `frame` (the forward output's mapping).
pub fn frame_to_sample(frame: usize, fps: f64) -> u64 {
    ((frame as f64) * f64::from(AUDIO_MIX_RATE) / fps.max(1.0))
        .round()
        .max(0.0) as u64
}

/// The frame a reverse playhead at `sample` shows: the frame whose first sample it is, or the frame it is inside. Half
/// a sample of slack absorbs the rounding in [`frame_to_sample`], so `sample_to_frame(frame_to_sample(f)) == f`.
pub fn sample_to_frame(sample: u64, fps: f64) -> usize {
    (((sample as f64) + 0.5) * fps.max(1.0) / f64::from(AUDIO_MIX_RATE))
        .floor()
        .max(0.0) as usize
}

/// The timeline samples a chunk needs, `[start, end)`; `start` is negative near the timeline start (silence).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkWindow {
    pub start: i64,
    pub end: i64,
}

/// Chunk `k` of a reverse play from `origin` at `speed`: its output frames are `[k * chunk, (k + 1) * chunk + overlap)`,
/// and output frame `t` plays the `speed` source samples just below `origin - speed * t`.
pub fn chunk_window(origin: u64, speed: u32, chunk: usize, overlap: usize, k: u64) -> ChunkWindow {
    let s = i64::from(speed);
    let end = origin as i64 - s * (k as i64) * chunk as i64;
    ChunkWindow {
        start: end - s * (chunk + overlap) as i64,
        end,
    }
}

/// Reverses a forward window (interleaved stereo, `speed` times as long as `out`) into `out`, averaging each `speed`
/// source frames into one output frame: output frame `j` is the mean of source frames `[(len-1-j)*speed, (len-j)*speed)`.
pub fn reverse_decimate(forward: &[f32], speed: usize, out: &mut [f32]) {
    let len = out.len() / 2;
    let speed = speed.max(1);
    let inv = 1.0 / speed as f32;
    for j in 0..len {
        let base = (len - 1 - j) * speed;
        let (mut l, mut r) = (0.0_f32, 0.0_f32);
        for i in base..(base + speed).min(forward.len() / 2) {
            l += forward[2 * i];
            r += forward[2 * i + 1];
        }
        out[2 * j] = l * inv;
        out[2 * j + 1] = r * inv;
    }
}

/// Fades `head` in over the previous chunk's `tail` (interleaved stereo, same length). Both hold the same source
/// samples, mixed twice, so a linear (equal-gain) crossfade keeps the level flat.
pub fn crossfade(tail: &[f32], head: &mut [f32]) {
    let n = (head.len() / 2).min(tail.len() / 2);
    for j in 0..n {
        let w = (j as f32 + 0.5) / n as f32;
        for c in 0..2 {
            head[2 * j + c] = tail[2 * j + c] * (1.0 - w) + head[2 * j + c] * w;
        }
    }
}

/// The chunks of one reverse play, rendered in order through a forward mixer.
pub struct ReverseChunks {
    origin: u64,
    speed: u32,
    chunk: usize,
    overlap: usize,
    preroll: usize,
    next: u64,
    done: bool,
    tail: Vec<f32>,
    forward: Vec<f32>,
    block: Vec<f32>,
    reversed: Vec<f32>,
}

impl ReverseChunks {
    pub fn new(origin: u64, speed: u32, chunk: usize, overlap: usize, preroll: usize) -> Self {
        let chunk = chunk.max(1);
        let overlap = overlap.min(chunk);
        Self {
            origin,
            speed: speed.max(1),
            chunk,
            overlap,
            preroll,
            next: 0,
            done: origin == 0,
            tail: Vec::new(),
            forward: Vec::new(),
            block: vec![0.0; BLOCK_FRAMES * 2],
            reversed: Vec::new(),
        }
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Appends the next chunk's output frames (interleaved stereo) to `out`: `chunk` frames, fewer at the timeline
    /// start. Returns false once the playhead has reached sample 0.
    pub fn next_chunk(&mut self, mixer: &mut AudioMixer, out: &mut Vec<f32>) -> bool {
        if self.done {
            return false;
        }
        let w = chunk_window(self.origin, self.speed, self.chunk, self.overlap, self.next);
        if w.end <= 0 {
            self.done = true;
            return false;
        }
        let s = self.speed as usize;
        let len = self.chunk + self.overlap;
        self.forward.clear();
        self.forward.resize(len * s * 2, 0.0);
        let mix_from = (w.start - self.preroll as i64).max(0);
        mixer.seek(mix_from as u64);
        let mut pos = mix_from;
        while pos < w.end {
            let n = BLOCK_FRAMES.min((w.end - pos) as usize);
            let block = &mut self.block[..n * 2];
            mixer.mix_block(pos as u64, block, 1.0, false);
            let keep_from = pos.max(w.start);
            if keep_from < pos + n as i64 {
                let src = (keep_from - pos) as usize;
                let dst = (keep_from - w.start) as usize;
                let count = n - src;
                self.forward[dst * 2..(dst + count) * 2].copy_from_slice(&block[src * 2..n * 2]);
            }
            pos += n as i64;
        }
        self.reversed.clear();
        self.reversed.resize(len * 2, 0.0);
        reverse_decimate(&self.forward, s, &mut self.reversed);
        if self.next > 0 {
            crossfade(&self.tail, &mut self.reversed[..self.overlap * 2]);
        }
        let valid = (w.end as usize).div_ceil(s).min(self.chunk);
        out.extend_from_slice(&self.reversed[..valid * 2]);
        self.tail.clear();
        self.tail
            .extend_from_slice(&self.reversed[self.chunk * 2..len * 2]);
        self.next += 1;
        if w.end <= (s * self.chunk) as i64 {
            self.done = true;
        }
        true
    }
}

/// The reverse playhead, shared by the reverse thread, its output callback, the producer and telemetry.
pub struct ReverseClock {
    running: AtomicBool,
    rendering: AtomicBool,
    gate: AtomicBool,
    origin: AtomicU64,
    speed: AtomicU32,
    epoch: AtomicU64,
    played: AtomicU64,
    fps_bits: AtomicU64,
    headless: AtomicBool,
    /// The open output stream's rate and channel count (0 while headless).
    output_rate: AtomicU32,
    output_channels: AtomicU32,
    underruns: AtomicU64,
    peak_l_bits: AtomicU32,
    peak_r_bits: AtomicU32,
    rms_l_bits: AtomicU32,
    rms_r_bits: AtomicU32,
    gain_bits: AtomicU32,
    muted: AtomicBool,
}

impl Default for ReverseClock {
    fn default() -> Self {
        Self {
            running: AtomicBool::new(false),
            rendering: AtomicBool::new(false),
            gate: AtomicBool::new(false),
            origin: AtomicU64::new(0),
            speed: AtomicU32::new(1),
            epoch: AtomicU64::new(0),
            played: AtomicU64::new(0),
            fps_bits: AtomicU64::new(30.0_f64.to_bits()),
            headless: AtomicBool::new(true),
            output_rate: AtomicU32::new(0),
            output_channels: AtomicU32::new(0),
            underruns: AtomicU64::new(0),
            peak_l_bits: AtomicU32::new(0),
            peak_r_bits: AtomicU32::new(0),
            rms_l_bits: AtomicU32::new(0),
            rms_r_bits: AtomicU32::new(0),
            gain_bits: AtomicU32::new(1.0_f32.to_bits()),
            muted: AtomicBool::new(false),
        }
    }
}

fn pack(epoch: u64, index: u64) -> u64 {
    (epoch << EPOCH_SHIFT) | (index & INDEX_MASK)
}

impl ReverseClock {
    pub fn new(fps: f64) -> Self {
        let clock = Self::default();
        clock.set_fps(fps);
        clock
    }

    pub fn set_fps(&self, fps: f64) {
        self.fps_bits
            .store(fps.max(1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn fps(&self) -> f64 {
        f64::from_bits(self.fps_bits.load(Ordering::Relaxed))
    }

    pub fn set_monitor(&self, volume: f32, muted: bool) {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 4.0)
        } else {
            1.0
        };
        self.gain_bits.store(volume.to_bits(), Ordering::Relaxed);
        self.muted.store(muted, Ordering::Relaxed);
    }

    fn gain(&self) -> f32 {
        if self.muted.load(Ordering::Relaxed) {
            0.0
        } else {
            f32::from_bits(self.gain_bits.load(Ordering::Relaxed))
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    /// Lets the playhead move. A session starts held, so its first frame is the one it starts on however long that
    /// frame takes to draw; the producer opens the gate once it has drawn it, and the audio starts with the picture.
    pub fn open_gate(&self) {
        self.gate.store(true, Ordering::Release);
    }

    fn gate_open(&self) -> bool {
        self.gate.load(Ordering::Acquire)
    }

    fn epoch_value(&self) -> u64 {
        self.epoch.load(Ordering::Acquire) & (u64::MAX >> EPOCH_SHIFT)
    }

    /// Output frames the device has played in session `epoch`.
    fn played_in(&self, epoch: u64) -> u64 {
        let packed = self.played.load(Ordering::Acquire);
        if packed >> EPOCH_SHIFT == epoch {
            packed & INDEX_MASK
        } else {
            0
        }
    }

    fn mark_played(&self, epoch: u64, index: u64) {
        let _ = self
            .played
            .try_update(Ordering::AcqRel, Ordering::Acquire, |v| {
                (v >> EPOCH_SHIFT == epoch && v & INDEX_MASK < index).then_some(pack(epoch, index))
            });
    }

    /// Starts a session at `origin` and returns its epoch; anything still queued from an earlier one goes stale.
    pub fn start(&self, origin: u64, speed: u32) -> u64 {
        let epoch = (self.epoch_value() + 1) & (u64::MAX >> EPOCH_SHIFT);
        self.origin.store(origin, Ordering::Release);
        self.speed.store(speed.max(1), Ordering::Release);
        self.played.store(pack(epoch, 0), Ordering::Release);
        self.gate.store(false, Ordering::Release);
        self.epoch.store(epoch, Ordering::Release);
        self.rendering.store(true, Ordering::Release);
        self.running.store(true, Ordering::Release);
        epoch
    }

    /// Stops the session where the playhead is; the position stays readable.
    pub fn stop(&self) {
        let at = self.position();
        let epoch = (self.epoch_value() + 1) & (u64::MAX >> EPOCH_SHIFT);
        self.running.store(false, Ordering::Release);
        self.rendering.store(false, Ordering::Release);
        self.origin.store(at, Ordering::Release);
        self.played.store(pack(epoch, 0), Ordering::Release);
        self.epoch.store(epoch, Ordering::Release);
    }

    fn finish(&self, epoch: u64) {
        if self.epoch_value() == epoch {
            self.running.store(false, Ordering::Release);
            self.rendering.store(false, Ordering::Release);
        }
    }

    /// The source sample under the playhead.
    pub fn position(&self) -> u64 {
        let epoch = self.epoch_value();
        let played = self.played_in(epoch);
        let speed = u64::from(self.speed.load(Ordering::Acquire));
        self.origin
            .load(Ordering::Acquire)
            .saturating_sub(played.saturating_mul(speed))
    }

    /// The timeline frame under the playhead.
    pub fn frame(&self) -> usize {
        sample_to_frame(self.position(), self.fps())
    }

    fn store_meters(&self, chunk: &[f32]) {
        let (mut peak_l, mut peak_r, mut sum_l, mut sum_r) = (0.0_f32, 0.0_f32, 0.0_f64, 0.0_f64);
        for f in chunk.as_chunks::<2>().0 {
            peak_l = peak_l.max(f[0].abs());
            peak_r = peak_r.max(f[1].abs());
            sum_l += f64::from(f[0]) * f64::from(f[0]);
            sum_r += f64::from(f[1]) * f64::from(f[1]);
        }
        let n = (chunk.len() / 2).max(1) as f64;
        let g = self.gain();
        self.peak_l_bits
            .store((peak_l * g).to_bits(), Ordering::Relaxed);
        self.peak_r_bits
            .store((peak_r * g).to_bits(), Ordering::Relaxed);
        self.rms_l_bits.store(
            (((sum_l / n).sqrt() as f32) * g).to_bits(),
            Ordering::Relaxed,
        );
        self.rms_r_bits.store(
            (((sum_r / n).sqrt() as f32) * g).to_bits(),
            Ordering::Relaxed,
        );
    }

    pub fn telemetry(&self) -> AudioTelemetry {
        let sample_position = self.position();
        let running = self.is_running();
        let headless = self.headless.load(Ordering::Relaxed);
        let meter = |bits: &AtomicU32| {
            if running {
                f32::from_bits(bits.load(Ordering::Relaxed))
            } else {
                0.0
            }
        };
        AudioTelemetry {
            sample_position,
            time_seconds: sample_position as f64 / f64::from(AUDIO_MIX_RATE),
            frame: sample_to_frame(sample_position, self.fps()),
            playing: running,
            peak_l: meter(&self.peak_l_bits),
            peak_r: meter(&self.peak_r_bits),
            rms_l: meter(&self.rms_l_bits),
            rms_r: meter(&self.rms_r_bits),
            underruns: self.underruns.load(Ordering::Relaxed),
            headless,
            output_rate: if headless {
                0
            } else {
                self.output_rate.load(Ordering::Relaxed)
            },
            output_channels: if headless {
                0
            } else {
                u16::try_from(self.output_channels.load(Ordering::Relaxed)).unwrap_or(0)
            },
            ..AudioTelemetry::default()
        }
    }
}

enum Command {
    Start { origin: u64, speed: u32, epoch: u64 },
    Update(Arc<AudioPlan>, HashMap<String, PathBuf>),
}

/// The reverse thread and its output stream. Dropping it joins the thread.
pub struct ReverseAudio {
    tx: Option<mpsc::Sender<Command>>,
    clock: Arc<ReverseClock>,
    thread: Option<JoinHandle<()>>,
}

impl ReverseAudio {
    /// `headless` paces by the wall clock instead of opening an output stream (a file without audio, or tests).
    pub fn spawn(
        clock: Arc<ReverseClock>,
        plan: Arc<AudioPlan>,
        files: HashMap<String, PathBuf>,
        headless: bool,
    ) -> Result<Self, String> {
        clock.set_fps(plan.fps);
        let (tx, rx) = mpsc::channel();
        let thread_clock = Arc::clone(&clock);
        let running = crate::playback::Running::new();
        let thread = std::thread::Builder::new()
            .name("engine reverse audio".into())
            .spawn(move || {
                let _running = running;
                run(thread_clock, rx, plan, files, headless);
            })
            .map_err(|e| format!("the reverse audio thread: {e}"))?;
        Ok(Self {
            tx: Some(tx),
            clock,
            thread: Some(thread),
        })
    }

    pub fn clock(&self) -> &Arc<ReverseClock> {
        &self.clock
    }

    /// Plays backwards from the first sample of `from_frame` at `speed` (1, 2 or 4).
    pub fn start(&self, from_frame: usize, speed: u32) {
        let origin = frame_to_sample(from_frame, self.clock.fps());
        let epoch = self.clock.start(origin, speed);
        if let Some(tx) = &self.tx {
            let _ = tx.send(Command::Start {
                origin,
                speed,
                epoch,
            });
        }
    }

    pub fn stop(&self) {
        self.clock.stop();
    }

    pub fn update(&self, plan: Arc<AudioPlan>, files: HashMap<String, PathBuf>) {
        self.clock.set_fps(plan.fps);
        if let Some(tx) = &self.tx {
            let _ = tx.send(Command::Update(plan, files));
        }
    }
}

impl Drop for ReverseAudio {
    fn drop(&mut self) {
        self.clock.stop();
        self.tx = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Session {
    epoch: u64,
    chunks: ReverseChunks,
    /// Output frames queued for the device (or paced, headless) in this session.
    rendered: u64,
    /// Frames of the current chunk already queued; the rest wait for room in the ring.
    queued: usize,
    paced_from: Instant,
    paced_base: u64,
}

impl Session {
    fn new(epoch: u64, origin: u64, speed: u32) -> Self {
        Self {
            epoch,
            chunks: ReverseChunks::new(
                origin,
                speed,
                CHUNK_FRAMES,
                CROSSFADE_FRAMES,
                PREROLL_FRAMES,
            ),
            rendered: 0,
            queued: 0,
            paced_from: Instant::now(),
            paced_base: 0,
        }
    }
}

/// Renders chunks and queues them on `ring` (none: headless, every frame counts as queued) until the output holds
/// `AHEAD_CHUNKS` chunks past the playhead. A chunk the ring has no room for stays in `chunk` and goes on from where
/// it stopped next time, so no frame is lost and `rendered` counts only frames the ring took.
fn render_ahead(
    s: &mut Session,
    mixer: &mut AudioMixer,
    chunk: &mut Vec<f32>,
    mut ring: Option<&mut RingProducer>,
    clock: &ReverseClock,
) {
    loop {
        let len = chunk.len() / 2;
        if s.queued < len {
            let n = match ring.as_deref_mut() {
                Some(prod) => push_frames(prod, &chunk[s.queued * 2..], s.epoch, s.rendered),
                None => len - s.queued,
            };
            s.queued += n;
            s.rendered += n as u64;
            if s.queued < len {
                return;
            }
        }
        if s.chunks.is_done()
            || s.rendered - clock.played_in(s.epoch).min(s.rendered)
                >= AHEAD_CHUNKS * CHUNK_FRAMES as u64
            || clock.epoch_value() != s.epoch
        {
            return;
        }
        chunk.clear();
        s.queued = 0;
        if !s.chunks.next_chunk(mixer, chunk) {
            return;
        }
        clock.store_meters(chunk);
    }
}

/// Queues as many frames of `chunk` (interleaved stereo) as `ring` has room for, numbered on from `first_index`, and
/// returns how many it took.
fn push_frames(ring: &mut RingProducer, chunk: &[f32], epoch: u64, first_index: u64) -> usize {
    let mut pushed = 0;
    for (i, f) in chunk.as_chunks::<2>().0.iter().enumerate() {
        let frame = RingFrame {
            l: f[0],
            r: f[1],
            epoch,
            next_sample: first_index + i as u64 + 1,
        };
        if ring.push_slice(&[frame]) == 0 {
            break;
        }
        pushed += 1;
    }
    pushed
}

fn run(
    clock: Arc<ReverseClock>,
    rx: mpsc::Receiver<Command>,
    plan: Arc<AudioPlan>,
    files: HashMap<String, PathBuf>,
    headless: bool,
) {
    let mut mixer = AudioMixer::new(plan, files);
    let mut output: Option<Output> = None;
    let mut session: Option<Session> = None;
    let mut chunk = Vec::with_capacity(CHUNK_FRAMES * 2);
    loop {
        let command = if session.is_some() {
            match rx.recv_timeout(POLL) {
                Ok(c) => Some(c),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        };
        match command {
            Some(Command::Start {
                origin,
                speed,
                epoch,
            }) => {
                if !headless && output.is_none() {
                    output = Output::open(Arc::clone(&clock));
                }
                clock.headless.store(output.is_none(), Ordering::Relaxed);
                chunk.clear();
                session = Some(Session::new(epoch, origin, speed));
            }
            Some(Command::Update(plan, files)) => mixer.update(plan, files),
            None => {}
        }
        let Some(s) = session.as_mut() else {
            continue;
        };
        if clock.epoch_value() != s.epoch {
            session = None;
            continue;
        }
        if output.as_ref().is_some_and(Output::lost) {
            output = None;
            clock.headless.store(true, Ordering::Relaxed);
            s.paced_base = clock.played_in(s.epoch);
            s.paced_from = Instant::now();
        }
        render_ahead(
            s,
            &mut mixer,
            &mut chunk,
            output.as_mut().map(|out| &mut out.prod),
            &clock,
        );
        let all_queued = s.chunks.is_done() && s.queued * 2 >= chunk.len();
        if all_queued {
            clock.rendering.store(false, Ordering::Release);
        }
        if !clock.gate_open() {
            s.paced_base = 0;
            s.paced_from = Instant::now();
        }
        if output.is_none() {
            let due = s.paced_base
                + (s.paced_from.elapsed().as_secs_f64() * f64::from(AUDIO_MIX_RATE)) as u64;
            if due > s.rendered && !all_queued {
                clock.underruns.fetch_add(1, Ordering::Relaxed);
            }
            clock.mark_played(s.epoch, due.min(s.rendered));
        }
        if all_queued && clock.played_in(s.epoch) >= s.rendered {
            clock.finish(s.epoch);
            session = None;
        }
    }
}

struct Output {
    _stream: cpal::Stream,
    prod: RingProducer,
    lost: Arc<AtomicBool>,
}

impl Output {
    fn open(clock: Arc<ReverseClock>) -> Option<Self> {
        if std::env::var_os("EDITOR_AUDIO_HEADLESS").is_some_and(|v| v != "0" && !v.is_empty()) {
            return None;
        }
        let device = cpal::default_host().default_output_device()?;
        let preferred = cpal::StreamConfig {
            channels: 2,
            sample_rate: AUDIO_MIX_RATE,
            buffer_size: cpal::BufferSize::Default,
        };
        let attempt = |config: cpal::StreamConfig| -> Option<Self> {
            let (prod, cons) = frame_ring(RING_FRAMES);
            let lost = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&lost);
            let mut feed = Feed::new(cons, Arc::clone(&clock), &config);
            let (rate, channels) = (config.sample_rate, u32::from(config.channels));
            let stream = device
                .build_output_stream(
                    config,
                    move |data: &mut [f32], _| feed_callback(&mut feed, data),
                    move |_| flag.store(true, Ordering::Release),
                    None,
                )
                .ok()?;
            stream.play().ok()?;
            clock.output_rate.store(rate, Ordering::Relaxed);
            clock.output_channels.store(channels, Ordering::Relaxed);
            Some(Self {
                _stream: stream,
                prod,
                lost,
            })
        };
        attempt(preferred).or_else(|| {
            let config = device.default_output_config().ok()?.config();
            attempt(config)
        })
    }

    fn lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }
}

/// The body of the output callback: it only pops frames from the preallocated ring, writes the device buffer and
/// stores atomics, with no allocation, lock or I/O. Debug builds run it inside `assert_no_alloc`, as the forward
/// output's callback is (`audio_out.rs`); release builds compile the wrapper to a plain call.
fn feed_callback(feed: &mut Feed, data: &mut [f32]) {
    assert_no_alloc::assert_no_alloc(|| feed.fill(data));
}

/// The output callback's state: pops 48 kHz stereo frames, fades across stops, resamples when the device will not
/// open at 48 kHz stereo.
struct Feed {
    cons: RingConsumer,
    clock: Arc<ReverseClock>,
    channels: usize,
    step: f64,
    frac: f64,
    prev: (f32, f32),
    cur: (f32, f32),
    level: f32,
    last_raw: (f32, f32),
    active_epoch: Option<u64>,
    heard_epoch: Option<u64>,
    starved: bool,
}

impl Feed {
    fn new(cons: RingConsumer, clock: Arc<ReverseClock>, config: &cpal::StreamConfig) -> Self {
        Self {
            cons,
            clock,
            channels: usize::from(config.channels.max(1)),
            step: f64::from(AUDIO_MIX_RATE) / f64::from(config.sample_rate.max(1)),
            frac: 0.0,
            prev: (0.0, 0.0),
            cur: (0.0, 0.0),
            level: 0.0,
            last_raw: (0.0, 0.0),
            active_epoch: None,
            heard_epoch: None,
            starved: false,
        }
    }

    /// Continues ramping the last emitted sample down to silence when old session frames run out
    /// before the 128-frame fade-out finishes, preventing a step click on restarts or stops.
    fn fade_tail(&mut self) -> (f32, f32) {
        self.level = (self.level - DECLICK_STEP).max(0.0);
        if self.level == 0.0 {
            self.last_raw = (0.0, 0.0);
            (0.0, 0.0)
        } else {
            (self.last_raw.0 * self.level, self.last_raw.1 * self.level)
        }
    }

    /// The next output frame. Frames of other sessions fade out and are dropped; when fewer than 128
    /// old frames remain, the fade-out continues smoothly from the last emitted sample to zero before
    /// going silent or starting the new session. While the gate is closed the new session's frames wait
    /// in the ring, so a restart fades the old audio out instead of cutting it, and none of it plays
    /// once the gate opens.
    fn next_frame(
        &mut self,
        epoch: u64,
        running: bool,
        open: bool,
        last: &mut Option<(u64, u64)>,
    ) -> (f32, f32) {
        loop {
            let Some(f) = self.cons.try_peek() else {
                self.starved = running && self.heard_epoch == Some(epoch);
                if self.level > 0.0 {
                    return self.fade_tail();
                }
                return (0.0, 0.0);
            };
            if running && f.epoch == epoch {
                if !open {
                    if self.level > 0.0 {
                        return self.fade_tail();
                    }
                    return (0.0, 0.0);
                }
                if self.active_epoch != Some(epoch) && self.level > 0.0 {
                    return self.fade_tail();
                }
                self.cons.try_pop();
                self.active_epoch = Some(epoch);
                self.level = (self.level + DECLICK_STEP).min(1.0);
                self.heard_epoch = Some(epoch);
                self.last_raw = (f.l, f.r);
                *last = Some((f.epoch, f.next_sample));
                return (f.l * self.level, f.r * self.level);
            }
            self.cons.try_pop();
            if self.level > 0.0 {
                self.level = (self.level - DECLICK_STEP).max(0.0);
                self.last_raw = (f.l, f.r);
                return (f.l * self.level, f.r * self.level);
            }
        }
    }

    fn fill(&mut self, data: &mut [f32]) {
        let epoch = self.clock.epoch_value();
        let running = self.clock.is_running();
        let open = self.clock.gate_open();
        let gain = self.clock.gain();
        let mut last = None;
        self.starved = false;
        for out in data.chunks_mut(self.channels) {
            let (l, r) = if self.step == 1.0 {
                self.next_frame(epoch, running, open, &mut last)
            } else {
                self.frac += self.step;
                while self.frac >= 1.0 {
                    self.prev = self.cur;
                    self.cur = self.next_frame(epoch, running, open, &mut last);
                    self.frac -= 1.0;
                }
                let t = self.frac as f32;
                (
                    self.prev.0 + (self.cur.0 - self.prev.0) * t,
                    self.prev.1 + (self.cur.1 - self.prev.1) * t,
                )
            };
            match out.len() {
                1 => out[0] = (l + r) * 0.5 * gain,
                _ => {
                    out[0] = l * gain;
                    out[1] = r * gain;
                    for extra in out.iter_mut().skip(2) {
                        *extra = 0.0;
                    }
                }
            }
        }
        if let Some((epoch, index)) = last {
            self.clock.mark_played(epoch, index);
        }
        if self.starved && self.clock.rendering.load(Ordering::Acquire) {
            self.clock.underruns.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_maps_to_its_first_sample_and_back_at_ntsc_rates() {
        for fps in [
            24000.0 / 1001.0,
            30000.0 / 1001.0,
            60000.0 / 1001.0,
            25.0,
            50.0,
            60.0,
        ] {
            for frame in [0_usize, 1, 2, 3, 29, 1001, 13_838, 107_892] {
                let sample = frame_to_sample(frame, fps);
                assert_eq!(
                    sample_to_frame(sample, fps),
                    frame,
                    "fps {fps} frame {frame}"
                );
                if sample > 0 {
                    assert_eq!(
                        sample_to_frame(sample - 1, fps),
                        frame - 1,
                        "one sample earlier is the previous frame (fps {fps} frame {frame})"
                    );
                }
            }
        }
    }

    #[test]
    fn chunk_windows_tile_backwards_with_the_overlap() {
        let (chunk, overlap) = (4096, 256);
        for speed in REVERSE_SPEEDS {
            let s = i64::from(speed);
            let w0 = chunk_window(1_000_000, speed, chunk, overlap, 0);
            assert_eq!(w0.end, 1_000_000);
            assert_eq!(w0.end - w0.start, s * (chunk + overlap) as i64);
            let w1 = chunk_window(1_000_000, speed, chunk, overlap, 1);
            assert_eq!(
                w1.end,
                w0.end - s * chunk as i64,
                "chunk k+1 ends where chunk k's kept part starts"
            );
            assert_eq!(
                w0.start,
                w1.end - s * overlap as i64,
                "chunk k's overlap is chunk k+1's head"
            );
        }
    }

    #[test]
    fn reversing_at_1x_mirrors_the_window() {
        let forward: Vec<f32> = (0..8).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let mut out = vec![0.0; 16];
        reverse_decimate(&forward, 1, &mut out);
        let left: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        assert_eq!(left, vec![7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0, 0.0]);
        assert_eq!(out[1], -7.0);
    }

    #[test]
    fn reversing_at_2x_and_4x_averages_each_group() {
        let forward: Vec<f32> = (0..8).flat_map(|i| [i as f32, 1.0]).collect();
        let mut half = vec![0.0; 8];
        reverse_decimate(&forward, 2, &mut half);
        let left: Vec<f32> = half.chunks(2).map(|f| f[0]).collect();
        assert_eq!(left, vec![6.5, 4.5, 2.5, 0.5]);
        assert!(
            half.chunks(2).all(|f| f[1] == 1.0),
            "a constant stays constant"
        );
        let mut quarter = vec![0.0; 4];
        reverse_decimate(&forward, 4, &mut quarter);
        assert_eq!(quarter[0], 5.5);
        assert_eq!(quarter[2], 1.5);
    }

    #[test]
    fn the_crossfade_keeps_a_shared_signal_flat_and_ends_on_the_new_chunk() {
        let tail = vec![0.5_f32; 512];
        let mut head = vec![0.5_f32; 512];
        crossfade(&tail, &mut head);
        assert!(
            head.iter().all(|v| (v - 0.5).abs() < 1e-6),
            "same samples in, same level out"
        );
        let tail = vec![1.0_f32; 512];
        let mut head = vec![0.0_f32; 512];
        crossfade(&tail, &mut head);
        assert!(
            head[0] > 0.99 && head[510] < 0.01,
            "starts on the tail, ends on the head"
        );
        assert!(
            head.chunks(2)
                .map(|f| f[0])
                .collect::<Vec<_>>()
                .windows(2)
                .all(|w| w[1] <= w[0])
        );
    }

    #[test]
    fn the_clock_runs_backwards_from_the_origin_and_holds_where_it_stops() {
        let clock = ReverseClock::new(30.0);
        let epoch = clock.start(frame_to_sample(100, 30.0), 2);
        assert_eq!(clock.frame(), 100);
        clock.mark_played(epoch, 1600);
        assert_eq!(clock.position(), 160_000 - 3200);
        assert_eq!(clock.frame(), 98);
        clock.mark_played(epoch.wrapping_sub(1), 9000);
        assert_eq!(
            clock.position(),
            160_000 - 3200,
            "a stale session cannot move the playhead"
        );
        clock.stop();
        assert!(!clock.is_running());
        assert_eq!(clock.position(), 160_000 - 3200);
        let again = clock.start(clock.position(), 4);
        assert_ne!(again, epoch);
        assert_eq!(clock.position(), 156_800);
    }

    #[test]
    fn a_restart_while_reversing_fades_the_old_audio_out_and_never_plays_it_after_the_gate() {
        let clock = Arc::new(ReverseClock::new(30.0));
        let (mut prod, cons) = frame_ring(RING_FRAMES);
        let config = cpal::StreamConfig {
            channels: 2,
            sample_rate: AUDIO_MIX_RATE,
            buffer_size: cpal::BufferSize::Default,
        };
        let mut feed = Feed::new(cons, Arc::clone(&clock), &config);
        let mut out = vec![0.0_f32; 512 * 2];
        let first = clock.start(96_000, 1);
        clock.open_gate();
        assert_eq!(push_frames(&mut prod, &[0.5; 2048 * 2], first, 0), 2048);
        feed_callback(&mut feed, &mut out);
        assert!(
            (out[out.len() - 2] - 0.5).abs() < 1e-6,
            "the first session plays"
        );

        // J again at another speed: the new session is held until its first picture is drawn.
        let second = clock.start(90_000, 2);
        assert_eq!(push_frames(&mut prod, &[-0.5; 2048 * 2], second, 0), 2048);
        #[cfg(debug_assertions)]
        let before = assert_no_alloc::violation_count();
        feed_callback(&mut feed, &mut out);
        let mut prev = 0.5_f32;
        for f in out.as_chunks::<2>().0 {
            assert!(
                (f[0] - prev).abs() <= 0.5 * DECLICK_STEP + 1e-6,
                "the old audio fades out, no step from {prev} to {}",
                f[0]
            );
            assert!(f[0] >= 0.0, "nothing of the held session plays");
            prev = f[0];
        }
        assert_eq!(prev, 0.0);
        assert_eq!(
            feed.cons.try_peek().map(|f| f.epoch),
            Some(second),
            "the old session's frames are drained"
        );

        clock.open_gate();
        feed_callback(&mut feed, &mut out);
        #[cfg(debug_assertions)]
        assert_eq!(
            assert_no_alloc::violation_count(),
            before,
            "the output callback called the allocator"
        );
        assert!(
            out.iter().all(|&v| v <= 0.0),
            "no old audio once the gate opens"
        );
        assert!(out[0].abs() <= 0.5 * DECLICK_STEP + 1e-6, "it fades in");
        assert!((out[out.len() - 2] + 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_restart_with_fewer_than_128_old_frames_left_decays_smoothly_without_clicking() {
        let config = cpal::StreamConfig {
            channels: 2,
            sample_rate: AUDIO_MIX_RATE,
            buffer_size: cpal::BufferSize::Default,
        };

        // Test both 0 and 16 remaining old frames with gate closed, and 12 remaining old frames
        // with the gate already open at the restart boundary.
        for (old_remaining, open_immediately) in [(16_usize, false), (0, false), (12, true)] {
            let clock = Arc::new(ReverseClock::new(30.0));
            let (mut prod, cons) = frame_ring(RING_FRAMES);
            let mut feed = Feed::new(cons, Arc::clone(&clock), &config);
            let mut out = vec![0.0_f32; 512 * 2];

            let first = clock.start(96_000, 1);
            clock.open_gate();
            let first_total = 512 + old_remaining;
            let first_samples = vec![0.5_f32; first_total * 2];
            assert_eq!(
                push_frames(&mut prod, &first_samples, first, 0),
                first_total
            );
            feed_callback(&mut feed, &mut out);
            assert!(
                (out[out.len() - 2] - 0.5).abs() < 1e-6,
                "first session reached steady level (old_remaining={old_remaining})"
            );

            // Restart into a new session with opposite polarity (-0.5) so any un-faded jump stands out.
            let second = clock.start(90_000, 2);
            if open_immediately {
                clock.open_gate();
            }
            assert_eq!(push_frames(&mut prod, &[-0.5; 512 * 2], second, 0), 512);

            #[cfg(debug_assertions)]
            let before = assert_no_alloc::violation_count();
            feed_callback(&mut feed, &mut out);
            #[cfg(debug_assertions)]
            assert_eq!(
                assert_no_alloc::violation_count(),
                before,
                "the output callback called the allocator"
            );

            let mut prev = 0.5_f32;
            let mut saw_zero = false;
            for (idx, f) in out.as_chunks::<2>().0.iter().enumerate() {
                assert!(
                    (f[0] - prev).abs() <= 0.5 * DECLICK_STEP + 1e-6,
                    "click at sample {idx} (old_remaining={old_remaining}, open={open_immediately}): {prev} -> {}",
                    f[0]
                );
                if f[0] == 0.0 {
                    saw_zero = true;
                }
                if !open_immediately {
                    assert!(
                        f[0] >= 0.0,
                        "nothing of the held new session plays before gate opens"
                    );
                }
                prev = f[0];
            }
            assert!(
                saw_zero,
                "fade-out reached zero cleanly (old_remaining={old_remaining}, open={open_immediately})"
            );

            if !open_immediately {
                assert_eq!(prev, 0.0);
                assert_eq!(
                    feed.cons.try_peek().map(|f| f.epoch),
                    Some(second),
                    "new session frames stayed queued while old tail faded out"
                );
                clock.open_gate();
                feed_callback(&mut feed, &mut out);
                assert!(
                    out[0].abs() <= 0.5 * DECLICK_STEP + 1e-6,
                    "new session fades in"
                );
                assert!((out[out.len() - 2] + 0.5).abs() < 1e-6);
            } else {
                // With gate open, old audio faded smoothly to 0 and new session faded smoothly to -0.5.
                assert!(
                    (prev + 0.5).abs() < 1e-6,
                    "new session faded in to -0.5 after old tail finished, got {prev}"
                );
            }
        }
    }

    #[test]
    fn a_full_ring_keeps_the_rest_of_a_chunk_and_counts_only_what_it_took() {
        let dir = std::env::temp_dir().join(format!("reverse-audio-ring-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (plan, files) = sine_plan(&dir, 4.0);
        let mut reference = Vec::new();
        let mut ref_mixer = AudioMixer::new(plan.clone(), files.clone());
        let mut ref_chunks =
            ReverseChunks::new(96_000, 1, CHUNK_FRAMES, CROSSFADE_FRAMES, PREROLL_FRAMES);
        while reference.len() < 5 * CHUNK_FRAMES * 2
            && ref_chunks.next_chunk(&mut ref_mixer, &mut reference)
        {}

        let clock = ReverseClock::new(30.0);
        let epoch = clock.start(96_000, 1);
        let mut session = Session::new(epoch, 96_000, 1);
        let mut mixer = AudioMixer::new(plan, files);
        let mut chunk = Vec::new();
        // A ring a quarter of a chunk long, as one left full by sessions that went before.
        let (mut prod, mut cons) = frame_ring(CHUNK_FRAMES / 4);
        let mut got = Vec::new();
        while got.len() < reference.len() {
            render_ahead(
                &mut session,
                &mut mixer,
                &mut chunk,
                Some(&mut prod),
                &clock,
            );
            assert_eq!(
                session.rendered as usize,
                got.len() / 2 + prod.occupied_len(),
                "only the frames the ring took count as rendered"
            );
            while let Some(f) = cons.try_pop() {
                assert_eq!(f.epoch, epoch);
                assert_eq!(
                    f.next_sample as usize,
                    got.len() / 2 + 1,
                    "no frame is skipped"
                );
                got.extend_from_slice(&[f.l, f.r]);
            }
            clock.mark_played(epoch, (got.len() / 2) as u64);
        }
        assert_eq!(&got[..reference.len()], &reference[..]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_playhead_never_passes_sample_zero() {
        let clock = ReverseClock::new(30.0);
        let epoch = clock.start(1000, 4);
        clock.mark_played(epoch, 10_000);
        assert_eq!(clock.position(), 0);
        assert_eq!(clock.frame(), 0);
    }

    fn sine_plan(
        dir: &std::path::Path,
        seconds: f64,
    ) -> (Arc<AudioPlan>, HashMap<String, PathBuf>) {
        let path = dir.join("tone.wav");
        let rate = 48_000_u32;
        let frames = (seconds * f64::from(rate)) as usize;
        let mut data = Vec::with_capacity(44 + frames * 4);
        let bytes = (frames * 4) as u32;
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&(36 + bytes).to_le_bytes());
        data.extend_from_slice(b"WAVEfmt ");
        data.extend_from_slice(&16_u32.to_le_bytes());
        data.extend_from_slice(&1_u16.to_le_bytes());
        data.extend_from_slice(&2_u16.to_le_bytes());
        data.extend_from_slice(&rate.to_le_bytes());
        data.extend_from_slice(&(rate * 4).to_le_bytes());
        data.extend_from_slice(&4_u16.to_le_bytes());
        data.extend_from_slice(&16_u16.to_le_bytes());
        data.extend_from_slice(b"data");
        data.extend_from_slice(&bytes.to_le_bytes());
        for i in 0..frames {
            // A ramp on the left (its slope reverses in reverse play), a 440 Hz tone on the right.
            let l = ((i % 48_000) as f64 / 48_000.0 * 2.0 - 1.0) * 0.5;
            let r = (i as f64 * 440.0 * std::f64::consts::TAU / 48_000.0).sin() * 0.5;
            for v in [l, r] {
                data.extend_from_slice(&((v * 32767.0) as i16).to_le_bytes());
            }
        }
        std::fs::write(&path, data).expect("wav");
        let spec = crate::viewer::MediaViewerSpec {
            media_id: "tone".into(),
            path: path.clone(),
            frames: (seconds * 30.0) as usize,
            rate: editor_core::time::Rate::new(30, 1),
            size: (64, 64),
            has_audio: true,
            render_size: (64, 64),
        };
        let plan = spec.project().expect("project").audio().expect("plan");
        (Arc::new(plan), spec.files())
    }

    #[test]
    fn reverse_chunks_play_the_source_backwards_without_seams() {
        let dir = std::env::temp_dir().join(format!("reverse-audio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (plan, files) = sine_plan(&dir, 4.0);
        // The forward reference starts a pre-roll early, so its own fade-in ramp is not compared.
        let first = 48_000 - PREROLL_FRAMES;
        let mut mixer = AudioMixer::new(plan.clone(), files.clone());
        let mut forward = vec![0.0_f32; (48_000 + PREROLL_FRAMES) * 2];
        let mut pos = first as u64;
        for block in forward.chunks_mut(BLOCK_FRAMES * 2) {
            mixer.mix_block(pos, block, 1.0, false);
            pos += (block.len() / 2) as u64;
        }
        // Reverse play from 2 s back to 1 s, 1x: output frame t is source sample 2 s - 1 - t.
        let mut mixer = AudioMixer::new(plan, files);
        let mut chunks = ReverseChunks::new(96_000, 1, 2048, 256, PREROLL_FRAMES);
        let mut out = Vec::new();
        while out.len() < 48_000 * 2 && chunks.next_chunk(&mut mixer, &mut out) {}
        let mut worst = 0.0_f32;
        for t in 0..48_000 {
            let expect = forward[(96_000 - 1 - t - first) * 2];
            worst = worst.max((out[t * 2] - expect).abs());
        }
        assert!(
            worst < 2e-3,
            "reverse matches the forward mix sample for sample (worst {worst})"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reverse_play_ends_exactly_at_the_timeline_start() {
        let dir = std::env::temp_dir().join(format!("reverse-audio-end-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (plan, files) = sine_plan(&dir, 1.0);
        for speed in REVERSE_SPEEDS {
            let mut mixer = AudioMixer::new(plan.clone(), files.clone());
            let mut chunks = ReverseChunks::new(10_000, speed, 2048, 256, PREROLL_FRAMES);
            let mut out = Vec::new();
            while chunks.next_chunk(&mut mixer, &mut out) {}
            assert_eq!(
                out.len() / 2,
                10_000_usize.div_ceil(speed as usize),
                "speed {speed}"
            );
            assert!(chunks.is_done());
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_headless_reverse_play_runs_to_the_start_and_its_thread_ends_on_drop() {
        let dir = std::env::temp_dir().join(format!("reverse-audio-thread-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let (plan, files) = sine_plan(&dir, 1.0);
        let clock = Arc::new(ReverseClock::new(30.0));
        let audio = ReverseAudio::spawn(Arc::clone(&clock), plan, files, true).expect("spawn");
        audio.start(3, 4);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(
            clock.position(),
            frame_to_sample(3, 30.0),
            "held until the first frame is drawn"
        );
        clock.open_gate();
        let deadline = Instant::now() + Duration::from_secs(5);
        while clock.is_running() {
            assert!(
                Instant::now() < deadline,
                "the reverse play never reached frame 0"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(clock.position(), 0);
        assert!(clock.telemetry().headless);
        drop(audio);
        std::fs::remove_dir_all(&dir).ok();
    }
}
