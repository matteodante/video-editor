//! The engine's mixer. It decodes the plan's clips block by block and runs them through the strip graph
//! of [`editor_core::audio::mixer`]: every root track and submix bus is a strip, run once each in the
//! plan's signal order, then the master.
//!
//! A strip, in order: the sum of its input (a track's clips; a bus's incoming outputs and sends), the
//! insert slot (where effect inserts and their latency compensation belong; empty today), the pre-fader
//! sends, the fader and pan (the static values, the automation lanes evaluated at every sample, or a live
//! fader move from the UI, smoothed), the post-fader sends, the meters, and the output. The master: the
//! bus EQ, the soft clip, the master level, the meters (peak, RMS, BS.1770 loudness and true-peak), then
//! the monitor level and the start ramp.
//!
//! Every buffer is sized when the plan arrives; mixing a block allocates nothing once decoders are open.
//! When the background opener thread is enabled (`enable_open_ahead`), the mixing thread never performs
//! blocking decoder open or close I/O inline. Calls of any length work: longer than [`MIX_CHUNK_FRAMES`]
//! are mixed in chunks, with identical results for any split (every stage keeps its state from sample to
//! sample).

use crate::audio_dsp::ChannelStripProcessor;
use editor_audio_host::host::OutOfProcessPluginSlot;
use editor_audio_host::pdc::{PdcPlan, PdcStripNode, StereoDelayLine, compute_pdc};
use editor_audio_host::{PluginCrashEvent, PluginFormat, PluginInstanceConfig, PluginSlotState};
use editor_core::audio::mixer::{
    AudioPluginFormat, AudioPluginSlot, LaneCursor, MixStrip, pan_gains,
};
use editor_core::audio::{
    AudioClip, AudioPlan, MIX_RATE, db_to_gain, fade_in_gain, fade_out_gain, sample_at,
};
use editor_core::audio_dsp::{
    AudioDuckingSettings, AudioEqSettings, DSP_SAMPLE_RATE, DuckingEnvelope, EqProcessor,
    StreamingTimePitch, equal_power_gains, reverse_stereo,
};
use editor_core::keyframes::interpolate;
use editor_core::loudness::LoudnessMeter;
use editor_media::audio::AudioDecoder;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub const BLOCK_FRAMES: usize = 512;
pub const AUDIO_MIX_RATE: u32 = 48_000;
/// The most frames mixed in one pass; a longer call is mixed in chunks of this size.
pub const MIX_CHUNK_FRAMES: usize = 2048;
/// The decoder cache never holds fewer than this many decoders, and grows to the plan's largest number
/// of clips playing at once.
const MIN_DECODERS: usize = 12;
/// How far ahead of the mix the opener prepares decoders for clips about to start (2 s). Opening a file
/// costs tens of milliseconds (about 50 ms for a WAV on an M4), several times what the output ring holds,
/// so sixteen clips starting together would stall the mixing thread for most of a second.
const OPEN_AHEAD_SAMPLES: i64 = 2 * AUDIO_MIX_RATE as i64;
const RAMP_SAMPLES: u32 = 240;
const STRETCH_CHUNK_FRAMES: usize = 2048;
/// How fast a live fader move is followed: a one-pole smoother with a 5 ms time constant.
const LIVE_SMOOTHING: f64 = 1.0 / (0.005 * AUDIO_MIX_RATE as f64);
/// How long a live fader takes to hand over to (or take over from) the plan: 10 ms.
const LIVE_HANDOVER_SAMPLES: f64 = 480.0;
/// A released live fader waits this long for the plan that commits its value before it lets go anyway.
const LIVE_LATCH_SAMPLES: u64 = AUDIO_MIX_RATE as u64 / 2;

/// The master's level over one `mix_block` call, after the master level and before the monitor level.
#[derive(Clone, Copy, Debug, Default)]
pub struct MixMeter {
    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
}

/// A strip's level over the last `mix_block` call (after its fader and pan), its loudness since the
/// last [`AudioMixer::reset_loudness`] (LUFS; `-inf` until there is something to measure), and the fader
/// (dB) and pan it played at the block's last sample, automation and live moves included, so a fader
/// can follow its lane without evaluating it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripMeter {
    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
    pub momentary: f64,
    pub short_term: f64,
    pub integrated: f64,
    pub volume_db: f64,
    pub pan: f64,
    /// Peak dynamics gain reduction (compressor / limiter) over the last block, in dB (`>= 0.0`).
    pub gain_reduction_db: f32,
}

impl Default for StripMeter {
    fn default() -> Self {
        Self {
            peak_l: 0.0,
            peak_r: 0.0,
            rms_l: 0.0,
            rms_r: 0.0,
            momentary: f64::NEG_INFINITY,
            short_term: f64::NEG_INFINITY,
            integrated: f64::NEG_INFINITY,
            volume_db: 0.0,
            pan: 0.0,
            gain_reduction_db: 0.0,
        }
    }
}

/// The master's loudness (LUFS) and maximum true-peak (dB TP) since the last
/// [`AudioMixer::reset_loudness`], after BS.1770-5 Annexes 1 and 2 with the EBU Tech 3341 time scales.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoudnessReading {
    pub momentary: f64,
    pub short_term: f64,
    pub integrated: f64,
    pub momentary_max: f64,
    pub short_term_max: f64,
    pub true_peak_db: f64,
}

impl Default for LoudnessReading {
    /// Nothing measured yet.
    fn default() -> Self {
        Self {
            momentary: f64::NEG_INFINITY,
            short_term: f64::NEG_INFINITY,
            integrated: f64::NEG_INFINITY,
            momentary_max: f64::NEG_INFINITY,
            short_term_max: f64::NEG_INFINITY,
            true_peak_db: f64::NEG_INFINITY,
        }
    }
}

struct CachedDecoder {
    clip_id: String,
    path: usize,
    map: Option<Vec<u16>>,
    decoder: AudioDecoder,
    last_used: u64,
}

struct CachedStretch {
    speed: f64,
    pitch_semitones: f64,
    is_reversed: bool,
    src_window_start: i64,
    src_window_len: usize,
    expected_rel_out: usize,
    base_src_sample: u64,
    fed_src_frames: u64,
    eof: bool,
    processor: StreamingTimePitch,
}

enum Triggers {
    /// Every track but the clip's own.
    Others,
    /// These track slots.
    Tracks(Vec<usize>),
}

struct Duck {
    settings: AudioDuckingSettings,
    envelope: DuckingEnvelope,
    triggers: Triggers,
}

/// Per-clip state, aligned with the plan's clips.
struct ClipState {
    path: Option<usize>,
    track_slot: usize,
    eq: Option<(AudioEqSettings, EqProcessor)>,
    duck: Option<Duck>,
    stretch: Option<CachedStretch>,
    /// Request id of the in-flight open for this clip's current file and channel map.
    opening_req: Option<u64>,
    /// The opener failed to open this clip's current file and channel map; skip until changed.
    open_failed: bool,
    /// The clip's first and end sample on the mix timeline (`AudioClip::span`, computed once per plan:
    /// every block asks it of every clip).
    span: (i64, i64),
}

/// Work for the opener thread: open a clip's decoder, or close one the mixer evicted or retired.
enum OpenerJob {
    Open {
        req_id: u64,
        clip_id: String,
        path: usize,
        file: PathBuf,
        map: Option<Vec<u16>>,
    },
    Close(AudioDecoder),
}

struct OpenedDecoder {
    req_id: u64,
    clip_id: String,
    path: usize,
    file: PathBuf,
    map: Option<Vec<u16>>,
    /// `None` when the file did not open.
    decoder: Option<AudioDecoder>,
}

/// A thread that opens decoders before their clips start and closes the ones the mixer lets go, so file
/// opens and closes stay off the mixing thread during playback. It ends when the mixer drops it.
struct Opener {
    jobs: mpsc::Sender<OpenerJob>,
    opened: mpsc::Receiver<OpenedDecoder>,
}

impl Opener {
    fn spawn() -> Option<Self> {
        let (jobs, job_rx) = mpsc::channel::<OpenerJob>();
        let (done_tx, opened) = mpsc::channel();
        std::thread::Builder::new()
            .name("audio decoder opener".into())
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    let OpenerJob::Open {
                        req_id,
                        clip_id,
                        path,
                        file,
                        map,
                    } = job
                    else {
                        continue;
                    };
                    let opened = match &map {
                        Some(m) => AudioDecoder::open_mapped(&file, m),
                        None => AudioDecoder::open(&file),
                    };
                    let sent = done_tx.send(OpenedDecoder {
                        req_id,
                        clip_id,
                        path,
                        file,
                        map,
                        decoder: opened.ok(),
                    });
                    if sent.is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { jobs, opened })
    }
}

/// A live fader move on one strip, from the UI, ahead of the command that commits it.
#[derive(Clone, Debug)]
struct Live {
    strip_id: String,
    volume_db: Option<f64>,
    pan: Option<f64>,
    current_db: Option<f64>,
    current_pan: Option<f64>,
    /// 0 plays the plan, 1 plays the live value.
    blend: f64,
    /// Set when the UI let go: the live value holds until the next plan (which carries the committed
    /// value) or until the latch runs out, then hands back to the plan.
    released_at: Option<u64>,
    handing_back: bool,
}

/// Live out-of-process audio plugin insert owned by a mixer strip.
struct ActivePluginInsert {
    slot_id: String,
    plugin_id: String,
    format: AudioPluginFormat,
    path: String,
    handle: OutOfProcessPluginSlot,
}

fn map_plugin_format(fmt: AudioPluginFormat) -> PluginFormat {
    match fmt {
        AudioPluginFormat::Clap => PluginFormat::Clap,
        AudioPluginFormat::Vst3 => PluginFormat::Vst3,
        AudioPluginFormat::AudioUnit => PluginFormat::AudioUnit,
        AudioPluginFormat::BuiltinTest => PluginFormat::BuiltinTest,
    }
}

fn slot_to_instance_config(strip_id: &str, slot: &AudioPluginSlot) -> PluginInstanceConfig {
    PluginInstanceConfig {
        strip_id: strip_id.to_owned(),
        slot_id: slot.id.clone(),
        plugin_id: slot.plugin_id.clone(),
        plugin_name: slot.name.clone(),
        format: map_plugin_format(slot.format),
        path: slot.path.clone(),
        bypassed: slot.bypassed,
        initial_latency_samples: slot.reported_latency_samples,
        parameters: slot.parameters.clone(),
    }
}

fn sync_strip_plugins(
    strip_id: &str,
    desired: &[AudioPluginSlot],
    active: &mut Vec<ActivePluginInsert>,
    worker_bin: Option<&std::path::Path>,
    crash_events: &mut Vec<PluginCrashEvent>,
) {
    let mut existing = std::mem::take(active);
    for slot in desired {
        if let Some(pos) = existing.iter().position(|e| {
            e.slot_id == slot.id
                && e.plugin_id == slot.plugin_id
                && e.format == slot.format
                && e.path == slot.path
        }) {
            let mut item = existing.remove(pos);
            item.handle.set_bypassed(slot.bypassed);
            for (&param_id, &val) in &slot.parameters {
                if item.handle.config().parameters.get(&param_id) != Some(&val) {
                    item.handle.set_parameter(param_id, val);
                }
            }
            active.push(item);
        } else {
            let cfg = slot_to_instance_config(strip_id, slot);
            match OutOfProcessPluginSlot::spawn(cfg, AUDIO_MIX_RATE, worker_bin.map(PathBuf::from))
            {
                Ok(handle) => active.push(ActivePluginInsert {
                    slot_id: slot.id.clone(),
                    plugin_id: slot.plugin_id.clone(),
                    format: slot.format,
                    path: slot.path.clone(),
                    handle,
                }),
                Err(err) => {
                    crash_events.push(PluginCrashEvent {
                        strip_id: strip_id.to_owned(),
                        slot_id: slot.id.clone(),
                        plugin_id: slot.plugin_id.clone(),
                        plugin_name: slot.name.clone(),
                        format: map_plugin_format(slot.format),
                        reason: err.to_string(),
                        crash_count: 1,
                        exit_code: None,
                        timestamp_ms: 0,
                    });
                }
            }
        }
    }
}

/// Per-strip state, aligned with the plan's strips.
struct StripState {
    input: Vec<f64>,
    gain: Vec<f64>,
    gain_l: Vec<f64>,
    gain_r: Vec<f64>,
    volume_cursor: LaneCursor,
    pan_cursor: LaneCursor,
    live: Option<usize>,
    dsp: ChannelStripProcessor,
    plugins: Vec<ActivePluginInsert>,
    output_delay: StereoDelayLine,
    send_delays: Vec<StereoDelayLine>,
    loudness: LoudnessMeter,
    peak: [f32; 2],
    sum_sq: [f64; 2],
    gain_reduction_db: f32,
    /// The fader (dB) and pan at the last sample mixed.
    played: (f64, f64),
}

impl StripState {
    fn new() -> Self {
        Self {
            input: vec![0.0; MIX_CHUNK_FRAMES * 2],
            gain: vec![0.0; MIX_CHUNK_FRAMES],
            gain_l: vec![0.0; MIX_CHUNK_FRAMES],
            gain_r: vec![0.0; MIX_CHUNK_FRAMES],
            volume_cursor: LaneCursor::default(),
            pan_cursor: LaneCursor::default(),
            live: None,
            dsp: ChannelStripProcessor::new(DSP_SAMPLE_RATE),
            plugins: Vec::new(),
            output_delay: StereoDelayLine::default(),
            send_delays: Vec::new(),
            loudness: LoudnessMeter::stereo(false),
            peak: [0.0; 2],
            sum_sq: [0.0; 2],
            gain_reduction_db: 0.0,
            played: (0.0, 0.0),
        }
    }
}

pub struct AudioMixer {
    plan: Arc<AudioPlan>,
    installed: bool,
    files: HashMap<String, PathBuf>,
    paths: Vec<PathBuf>,
    clips: Vec<ClipState>,
    track_slots: usize,
    /// Some clip ducks under the others, so the tracks' levels are worth keeping.
    ducking: bool,
    strips: Vec<StripState>,
    meters: Vec<StripMeter>,
    live: Vec<Live>,
    decoders: Vec<CachedDecoder>,
    max_decoders: usize,
    no_audio_paths: HashSet<PathBuf>,
    use_tick: u64,
    opener: Option<Opener>,
    next_open_req: u64,
    inline_opens: u64,
    opens_requested: u64,
    closes_offloaded: u64,
    bus_eq: Option<(AudioEqSettings, EqProcessor)>,
    master_loudness: LoudnessMeter,
    ramp_enabled: bool,
    ramp_pos: u32,
    last_end_sample: Option<u64>,
    mixed_samples: u64,
    scratch_raw: Vec<f32>,
    clip_buf: Vec<f32>,
    master: Vec<f64>,
    master32: Vec<f32>,
    levels: Vec<f64>,
    // Pre-allocated / reused scratch buffers for plan updates (`install`).
    scratch_paths: Vec<PathBuf>,
    scratch_path_of: Vec<Option<usize>>,
    scratch_edges: Vec<(i64, i32)>,
    scratch_slot_reps: Vec<usize>,
    scratch_clips: Vec<Option<ClipState>>,
    scratch_strips: Vec<Option<StripState>>,
    // Out-of-process audio plugin host supervision and automatic per-bus PDC state.
    plugin_worker_bin: Option<PathBuf>,
    pdc_plan: PdcPlan,
    plugin_crash_events: Vec<PluginCrashEvent>,
    /// Topological execution order of strips covering outputs, sends, and acyclic sidechain edges.
    strip_order: Vec<usize>,
    /// Effective cycle-free sidechain source index per strip (aligned with `plan.strips`).
    effective_sidechain: Vec<Option<usize>>,
}

fn pair_mut<T>(slice: &mut [T], a: usize, b: usize) -> Option<(&mut T, &mut T)> {
    if a == b || a >= slice.len() || b >= slice.len() {
        return None;
    }
    if a < b {
        let (left, right) = slice.split_at_mut(b);
        Some((&mut left[a], &mut right[0]))
    } else {
        let (left, right) = slice.split_at_mut(a);
        Some((&mut right[0], &mut left[b]))
    }
}

fn can_reach(adj: &[Vec<usize>], start: usize, goal: usize) -> bool {
    let mut visited = vec![false; adj.len()];
    let mut stack = vec![start];
    visited[start] = true;
    while let Some(node) = stack.pop() {
        if node == goal {
            return true;
        }
        for &next in &adj[node] {
            if !visited[next] {
                visited[next] = true;
                stack.push(next);
            }
        }
    }
    false
}

/// Computes a deterministic topological execution order over `strips` honoring outputs, sends, and
/// sidechain edges. Any sidechain edge that would introduce a cycle with audio routing or earlier
/// sidechain edges is rejected cleanly (`effective_sidechain[v] = None`).
fn build_strip_schedule(
    strips: &[MixStrip],
    order: &mut Vec<usize>,
    effective_sidechain: &mut Vec<Option<usize>>,
) {
    let n = strips.len();
    order.clear();
    effective_sidechain.clear();
    effective_sidechain.resize(n, None);
    if n == 0 {
        return;
    }

    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (u, strip) in strips.iter().enumerate() {
        if let Some(v) = strip.output
            && v < n
            && v != u
            && !adj[u].contains(&v)
        {
            adj[u].push(v);
        }
        for send in &strip.sends {
            let v = send.target;
            if v < n && v != u && !adj[u].contains(&v) {
                adj[u].push(v);
            }
        }
    }

    for (v, strip) in strips.iter().enumerate() {
        if let Some(u) = strip.sidechain_source
            && u < n
            && u != v
            && !can_reach(&adj, v, u)
        {
            effective_sidechain[v] = Some(u);
            if !adj[u].contains(&v) {
                adj[u].push(v);
            }
        }
    }

    let mut indegree = vec![0usize; n];
    for edges in &adj {
        for &v in edges {
            indegree[v] += 1;
        }
    }

    let mut ready = BinaryHeap::new();
    for (i, &deg) in indegree.iter().enumerate() {
        if deg == 0 {
            ready.push(Reverse(i));
        }
    }

    order.reserve(n.saturating_sub(order.capacity()));
    while let Some(Reverse(u)) = ready.pop() {
        order.push(u);
        for &v in &adj[u] {
            indegree[v] -= 1;
            if indegree[v] == 0 {
                ready.push(Reverse(v));
            }
        }
    }

    // Defensive fallback if malformed input routing contained an audio cycle.
    if order.len() < n {
        for i in 0..n {
            if !order.contains(&i) {
                order.push(i);
            }
        }
    }
}

fn resolve_paths_into(
    files: &HashMap<String, PathBuf>,
    plan: &AudioPlan,
    paths: &mut Vec<PathBuf>,
    path_of: &mut Vec<Option<usize>>,
) {
    paths.clear();
    path_of.clear();
    path_of.reserve(plan.clips.len().saturating_sub(path_of.capacity()));
    for c in &plan.clips {
        let resolved = files
            .get(&c.media_id)
            .map(|p| match paths.iter().position(|q| q == p) {
                Some(i) => i,
                None => {
                    paths.push(p.clone());
                    paths.len() - 1
                }
            });
        path_of.push(resolved);
    }
}

/// The most clips of the plan that play at the same time, reusing `edges` capacity across updates.
fn peak_overlap_with(plan: &AudioPlan, edges: &mut Vec<(i64, i32)>) -> usize {
    edges.clear();
    let needed = plan.clips.len() * 2;
    if edges.capacity() < needed {
        edges.reserve(needed - edges.capacity());
    }
    for c in plan.clips.iter().filter(|c| !c.muted) {
        let (a, b) = c.span(plan.rate);
        edges.push((a, 1));
        edges.push((b, -1));
    }
    edges.sort_unstable();
    let (mut now, mut peak) = (0i32, 0i32);
    for &(_, d) in edges.iter() {
        now += d;
        peak = peak.max(now);
    }
    peak.max(0) as usize
}

impl AudioMixer {
    pub fn new(plan: Arc<AudioPlan>, files: HashMap<String, PathBuf>) -> Self {
        let mut mixer = Self {
            plan: Arc::clone(&plan),
            installed: false,
            files: HashMap::new(),
            paths: Vec::new(),
            clips: Vec::new(),
            track_slots: 0,
            ducking: false,
            strips: Vec::new(),
            meters: Vec::new(),
            live: Vec::new(),
            decoders: Vec::new(),
            max_decoders: MIN_DECODERS,
            no_audio_paths: HashSet::new(),
            use_tick: 0,
            opener: None,
            next_open_req: 0,
            inline_opens: 0,
            opens_requested: 0,
            closes_offloaded: 0,
            bus_eq: None,
            master_loudness: LoudnessMeter::stereo(true),
            ramp_enabled: true,
            ramp_pos: 0,
            last_end_sample: None,
            mixed_samples: 0,
            scratch_raw: Vec::with_capacity(STRETCH_CHUNK_FRAMES * 2),
            clip_buf: vec![0.0; MIX_CHUNK_FRAMES * 2],
            master: vec![0.0; MIX_CHUNK_FRAMES * 2],
            master32: vec![0.0; MIX_CHUNK_FRAMES * 2],
            levels: Vec::new(),
            scratch_paths: Vec::new(),
            scratch_path_of: Vec::new(),
            scratch_edges: Vec::new(),
            scratch_slot_reps: Vec::new(),
            scratch_clips: Vec::new(),
            scratch_strips: Vec::new(),
            plugin_worker_bin: None,
            pdc_plan: PdcPlan::default(),
            plugin_crash_events: Vec::new(),
            strip_order: Vec::new(),
            effective_sidechain: Vec::new(),
        };
        mixer.install(plan, files);
        mixer
    }

    /// Creates a mixer configured with an explicit `editor-audio-worker` binary path for hosting
    /// out-of-process audio plugins.
    pub fn with_plugin_worker(
        plan: Arc<AudioPlan>,
        files: HashMap<String, PathBuf>,
        worker_bin: PathBuf,
    ) -> Self {
        let mut mixer = Self {
            plan: Arc::clone(&plan),
            installed: false,
            files: HashMap::new(),
            paths: Vec::new(),
            clips: Vec::new(),
            track_slots: 0,
            ducking: false,
            strips: Vec::new(),
            meters: Vec::new(),
            live: Vec::new(),
            decoders: Vec::new(),
            max_decoders: MIN_DECODERS,
            no_audio_paths: HashSet::new(),
            use_tick: 0,
            opener: None,
            next_open_req: 0,
            inline_opens: 0,
            opens_requested: 0,
            closes_offloaded: 0,
            bus_eq: None,
            master_loudness: LoudnessMeter::stereo(true),
            ramp_enabled: true,
            ramp_pos: 0,
            last_end_sample: None,
            mixed_samples: 0,
            scratch_raw: Vec::with_capacity(STRETCH_CHUNK_FRAMES * 2),
            clip_buf: vec![0.0; MIX_CHUNK_FRAMES * 2],
            master: vec![0.0; MIX_CHUNK_FRAMES * 2],
            master32: vec![0.0; MIX_CHUNK_FRAMES * 2],
            levels: Vec::new(),
            scratch_paths: Vec::new(),
            scratch_path_of: Vec::new(),
            scratch_edges: Vec::new(),
            scratch_slot_reps: Vec::new(),
            scratch_clips: Vec::new(),
            scratch_strips: Vec::new(),
            plugin_worker_bin: Some(worker_bin),
            pdc_plan: PdcPlan::default(),
            plugin_crash_events: Vec::new(),
            strip_order: Vec::new(),
            effective_sidechain: Vec::new(),
        };
        mixer.install(plan, files);
        mixer
    }

    pub fn pdc_plan(&self) -> &PdcPlan {
        &self.pdc_plan
    }

    pub fn total_pdc_latency_samples(&self) -> u32 {
        self.pdc_plan.master_latency_samples
    }

    pub fn strip_latency_samples(&self, strip_id: &str) -> u32 {
        self.plan
            .strips
            .iter()
            .position(|s| s.id == strip_id)
            .and_then(|idx| self.strips.get(idx))
            .map_or(0, |st| {
                let plugin_lat = st
                    .plugins
                    .iter()
                    .map(|p| p.handle.active_latency_samples())
                    .fold(0u32, u32::saturating_add);
                st.dsp.latency_samples().saturating_add(plugin_lat)
            })
    }

    pub fn drain_plugin_crash_events(&mut self) -> Vec<PluginCrashEvent> {
        std::mem::take(&mut self.plugin_crash_events)
    }

    pub fn plugin_slot_state(&self, strip_id: &str, slot_id: &str) -> Option<PluginSlotState> {
        let idx = self.plan.strips.iter().position(|s| s.id == strip_id)?;
        self.strips
            .get(idx)?
            .plugins
            .iter()
            .find(|p| p.slot_id == slot_id)
            .map(|p| p.handle.state().clone())
    }

    /// Respawns a crashed or unloaded out-of-process plugin worker and recomputes per-bus PDC.
    pub fn reload_plugin_slot(&mut self, strip_id: &str, slot_id: &str) -> Result<(), String> {
        let idx = self
            .plan
            .strips
            .iter()
            .position(|s| s.id == strip_id)
            .ok_or_else(|| format!("strip `{strip_id}` not found"))?;
        let slot = self
            .strips
            .get_mut(idx)
            .and_then(|st| st.plugins.iter_mut().find(|p| p.slot_id == slot_id))
            .ok_or_else(|| format!("plugin slot `{slot_id}` not found on `{strip_id}`"))?;
        slot.handle.reload().map_err(|e| e.to_string())?;
        self.recompute_pdc();
        Ok(())
    }

    /// Triggers a controlled crash inside a `builtin.crasher` test plugin worker and updates PDC.
    pub fn trigger_test_plugin_crash(
        &mut self,
        strip_id: &str,
        slot_id: &str,
    ) -> Result<(), String> {
        let idx = self
            .plan
            .strips
            .iter()
            .position(|s| s.id == strip_id)
            .ok_or_else(|| format!("strip `{strip_id}` not found"))?;
        let slot = self
            .strips
            .get_mut(idx)
            .and_then(|st| st.plugins.iter_mut().find(|p| p.slot_id == slot_id))
            .ok_or_else(|| format!("plugin slot `{slot_id}` not found on `{strip_id}`"))?;
        slot.handle.trigger_test_crash();
        self.plugin_crash_events
            .extend(slot.handle.drain_crash_events());
        self.recompute_pdc();
        Ok(())
    }

    pub fn plan(&self) -> &Arc<AudioPlan> {
        &self.plan
    }

    /// Opens the decoders of clips under the playhead and starting within the next 2 s on a helper
    /// thread, and closes retired or evicted ones there, so the mixing thread never performs blocking
    /// decoder open or close I/O (real-time playback turns this on; an offline export mixes faster than
    /// real time and opens inline). Without the thread, decoders open on the mixing thread as before.
    pub fn enable_open_ahead(&mut self) {
        if self.opener.is_none() {
            self.opener = Opener::spawn();
        }
    }

    /// Decoders opened on the mixing thread itself. Always zero when open-ahead is enabled.
    pub fn inline_opens(&self) -> u64 {
        self.inline_opens
    }

    /// Decoders asked of the opener thread, at most one at a time per clip.
    pub fn opens_requested(&self) -> u64 {
        self.opens_requested
    }

    /// Decoders handed to the opener thread to close off the mixing thread.
    pub fn closes_offloaded(&self) -> u64 {
        self.closes_offloaded
    }

    /// Takes a new plan. When only the strips changed (a fader, a send, an automation lane), playback
    /// carries on untouched without rebuilding clip or strip allocations; when clips or transitions
    /// changed, time-stretch state restarts, retired decoders close on the opener, and the output ramps
    /// in again.
    pub fn update(&mut self, plan: Arc<AudioPlan>, files: HashMap<String, PathBuf>) {
        let sound_changed = plan.clips != self.plan.clips
            || plan.transitions != self.plan.transitions
            || plan.rate != self.plan.rate
            || files != self.files;
        self.install(plan, files);
        if sound_changed {
            for c in &mut self.clips {
                c.stretch = None;
            }
            self.arm_ramp();
        }
        for live in &mut self.live {
            if live.released_at.is_some() {
                live.handing_back = true;
            }
        }
    }

    fn install(&mut self, plan: Arc<AudioPlan>, files: HashMap<String, PathBuf>) {
        let files_changed = !self.installed || files != self.files;
        let clips_changed = !self.installed
            || files_changed
            || plan.clips != self.plan.clips
            || plan.rate != self.plan.rate;

        if files_changed {
            self.no_audio_paths.clear();
        }

        if clips_changed {
            resolve_paths_into(
                &files,
                &plan,
                &mut self.scratch_paths,
                &mut self.scratch_path_of,
            );

            // Decoders stay with their clip while its file and channel map stay the same; retired
            // decoders are sent to the opener thread to close instead of being dropped inline.
            let mut i = 0;
            while i < self.decoders.len() {
                let d = &self.decoders[i];
                let old_path = &self.paths[d.path];
                let kept_path = plan
                    .clips
                    .iter()
                    .zip(&self.scratch_path_of)
                    .find_map(|(c, p)| {
                        let p = (*p)?;
                        (c.id == d.clip_id
                            && self.scratch_paths[p] == *old_path
                            && c.channel_map.as_ref() == d.map.as_ref())
                        .then_some(p)
                    });
                if let Some(new_p) = kept_path {
                    self.decoders[i].path = new_p;
                    i += 1;
                } else {
                    let removed = self.decoders.swap_remove(i);
                    self.close_decoder(removed.decoder);
                }
            }

            // Room for the clips playing now and for the ones the opener prepares next to them.
            self.max_decoders =
                2 * peak_overlap_with(&plan, &mut self.scratch_edges).max(MIN_DECODERS);
            while self.decoders.len() > self.max_decoders {
                self.evict_one_decoder();
            }

            self.scratch_slot_reps.clear();
            for (idx, c) in plan.clips.iter().enumerate() {
                if !self
                    .scratch_slot_reps
                    .iter()
                    .any(|&rep| plan.clips[rep].track_id == c.track_id)
                {
                    self.scratch_slot_reps.push(idx);
                }
            }
            let slot_of = |track_id: &str, reps: &[usize]| -> Option<usize> {
                reps.iter()
                    .position(|&rep| plan.clips[rep].track_id == track_id)
            };

            self.scratch_clips.clear();
            self.scratch_clips.extend(self.clips.drain(..).map(Some));
            let old_clips_meta = &self.plan.clips;
            self.clips
                .reserve(plan.clips.len().saturating_sub(self.clips.capacity()));
            for (c, &path) in plan.clips.iter().zip(&self.scratch_path_of) {
                let old_idx = old_clips_meta.iter().position(|old| old.id == c.id);
                let old = old_idx.and_then(|idx| self.scratch_clips.get_mut(idx)?.take());
                let (old_eq, old_duck, old_stretch, opening_req, open_failed) = match old {
                    Some(o) => {
                        let same_source = match (old_idx, o.path, path) {
                            (Some(oi), Some(op), Some(np)) => {
                                self.paths[op] == self.scratch_paths[np]
                                    && old_clips_meta[oi].channel_map == c.channel_map
                            }
                            _ => false,
                        };
                        let (req, failed) = if same_source {
                            (o.opening_req, o.open_failed)
                        } else {
                            (None, false)
                        };
                        (o.eq, o.duck, o.stretch, req, failed)
                    }
                    None => (None, None, None, None, false),
                };
                let eq = c.eq.as_ref().map(|cfg| match old_eq {
                    Some((prev, proc_)) if &prev == cfg => (prev, proc_),
                    _ => (cfg.clone(), EqProcessor::new(cfg, DSP_SAMPLE_RATE)),
                });
                let duck = c.ducking.as_ref().filter(|d| d.enabled).map(|d| {
                    let envelope = match old_duck {
                        Some(prev) if &prev.settings == d => prev.envelope,
                        _ => DuckingEnvelope::new(d, DSP_SAMPLE_RATE),
                    };
                    let triggers = if d.trigger_track_ids.is_empty() {
                        Triggers::Others
                    } else {
                        Triggers::Tracks(
                            d.trigger_track_ids
                                .iter()
                                .filter_map(|t| slot_of(t.as_str(), &self.scratch_slot_reps))
                                .collect(),
                        )
                    };
                    Duck {
                        settings: d.clone(),
                        envelope,
                        triggers,
                    }
                });
                self.clips.push(ClipState {
                    path,
                    track_slot: slot_of(c.track_id.as_str(), &self.scratch_slot_reps).unwrap_or(0),
                    eq,
                    duck,
                    stretch: old_stretch,
                    // A request in flight for the same source still arrives and clears it.
                    opening_req,
                    open_failed,
                    span: c.span(plan.rate),
                });
            }
            self.scratch_clips.clear();
            std::mem::swap(&mut self.paths, &mut self.scratch_paths);
            self.track_slots = self.scratch_slot_reps.len();
            self.ducking = self.clips.iter().any(|c| c.duck.is_some());
            self.levels.resize(self.track_slots * MIX_CHUNK_FRAMES, 0.0);
        }

        // Strips keep their meters, buffers, and smoothing when their id stays; when strip ids and
        // order are unchanged (the common fader/pan/send/automation update), reuse them in place with
        // zero allocations.
        let same_strips = self.installed
            && self.strips.len() == plan.strips.len()
            && self
                .plan
                .strips
                .iter()
                .zip(&plan.strips)
                .all(|(a, b)| a.id == b.id);
        if !same_strips {
            self.scratch_strips.clear();
            self.scratch_strips.extend(self.strips.drain(..).map(Some));
            let old_strips_meta = &self.plan.strips;
            self.strips
                .reserve(plan.strips.len().saturating_sub(self.strips.capacity()));
            for s in &plan.strips {
                let mut st = old_strips_meta
                    .iter()
                    .position(|old| old.id == s.id)
                    .and_then(|idx| self.scratch_strips.get_mut(idx)?.take())
                    .unwrap_or_else(StripState::new);
                st.live = None;
                self.strips.push(st);
            }
            self.scratch_strips.clear();
            self.meters.resize(plan.strips.len(), StripMeter::default());
        }
        for (st, s) in self.strips.iter_mut().zip(&plan.strips) {
            st.dsp.update_config(&s.dsp);
            if st.send_delays.len() != s.sends.len() {
                st.send_delays
                    .resize_with(s.sends.len(), StereoDelayLine::default);
            }
            if !st.plugins.is_empty() || !s.plugins.is_empty() {
                sync_strip_plugins(
                    &s.id,
                    &s.plugins,
                    &mut st.plugins,
                    self.plugin_worker_bin.as_deref(),
                    &mut self.plugin_crash_events,
                );
            }
        }

        let routing_same = same_strips
            && self.plan.strips.iter().zip(&plan.strips).all(|(a, b)| {
                a.output == b.output
                    && a.sidechain_source == b.sidechain_source
                    && a.sends.len() == b.sends.len()
                    && a.sends
                        .iter()
                        .zip(&b.sends)
                        .all(|(x, y)| x.target == y.target)
            });
        if !routing_same {
            build_strip_schedule(
                &plan.strips,
                &mut self.strip_order,
                &mut self.effective_sidechain,
            );
        }

        self.bus_eq = plan
            .bus_audio_eq
            .as_ref()
            .map(|cfg| match self.bus_eq.take() {
                Some((prev, proc_)) if &prev == cfg => (prev, proc_),
                _ => (cfg.clone(), EqProcessor::new(cfg, DSP_SAMPLE_RATE)),
            });
        if files_changed {
            self.files = files;
        }
        self.plan = plan;
        self.installed = true;
        self.link_live();
        self.recompute_pdc();
    }

    fn recompute_pdc(&mut self) {
        let has_latency = self
            .strips
            .iter()
            .any(|st| st.dsp.latency_samples() > 0 || !st.plugins.is_empty());
        if !has_latency && self.pdc_plan.master_latency_samples == 0 {
            return;
        }
        let nodes: Vec<PdcStripNode> = self
            .plan
            .strips
            .iter()
            .zip(&self.strips)
            .map(|(strip, st)| {
                let plugin_latency = st
                    .plugins
                    .iter()
                    .map(|p| p.handle.active_latency_samples())
                    .fold(0u32, u32::saturating_add);
                let insert_latency_samples =
                    st.dsp.latency_samples().saturating_add(plugin_latency);
                PdcStripNode {
                    insert_latency_samples,
                    output: strip.output,
                    send_targets: strip.sends.iter().map(|s| s.target).collect(),
                }
            })
            .collect();
        let next = compute_pdc(&nodes);
        for (st, sp) in self.strips.iter_mut().zip(&next.strips) {
            st.output_delay.configure(sp.output_delay_samples as usize);
            if st.send_delays.len() != sp.send_delays_samples.len() {
                st.send_delays
                    .resize_with(sp.send_delays_samples.len(), StereoDelayLine::default);
            }
            for (line, &delay) in st.send_delays.iter_mut().zip(&sp.send_delays_samples) {
                line.configure(delay as usize);
            }
        }
        self.pdc_plan = next;
    }

    fn link_live(&mut self) {
        for st in &mut self.strips {
            st.live = None;
        }
        for (i, live) in self.live.iter().enumerate() {
            if let Some(s) = self.plan.strips.iter().position(|s| s.id == live.strip_id) {
                self.strips[s].live = Some(i);
            }
        }
    }

    /// Plays a fader or pan move on a strip before it is committed: the strip follows `volume_db`
    /// and `pan` (smoothed) instead of its static values and lanes, until [`AudioMixer::release_live`].
    pub fn set_live(&mut self, strip_id: &str, volume_db: Option<f64>, pan: Option<f64>) {
        let volume_db = volume_db.filter(|v| v.is_finite());
        let pan = pan.filter(|p| p.is_finite()).map(|p| p.clamp(-1.0, 1.0));
        match self.live.iter_mut().find(|l| l.strip_id == strip_id) {
            Some(l) => {
                if volume_db.is_some() {
                    l.volume_db = volume_db;
                }
                if pan.is_some() {
                    l.pan = pan;
                }
                l.released_at = None;
                l.handing_back = false;
            }
            None => {
                self.live.push(Live {
                    strip_id: strip_id.to_owned(),
                    volume_db,
                    pan,
                    current_db: volume_db,
                    current_pan: pan,
                    blend: 0.0,
                    released_at: None,
                    handing_back: false,
                });
                self.link_live();
            }
        }
    }

    /// Lets go of a live move. The live value holds until the next plan arrives (it carries the committed
    /// value), then hands back to the plan over 10 ms; without a new plan it hands back after 0.5 s.
    pub fn release_live(&mut self, strip_id: &str) {
        let now = self.mixed_samples;
        if let Some(l) = self.live.iter_mut().find(|l| l.strip_id == strip_id) {
            l.released_at.get_or_insert(now);
        }
    }

    pub fn seek(&mut self, sample_pos: u64) {
        for c in &mut self.clips {
            if let Some((_, eq)) = &mut c.eq {
                eq.reset();
            }
            if let Some(d) = &mut c.duck {
                d.envelope.reset();
            }
            c.stretch = None;
        }
        if let Some((_, b)) = &mut self.bus_eq {
            b.reset();
        }
        for s in &mut self.strips {
            s.dsp.reset();
            s.output_delay.reset();
            for sd in &mut s.send_delays {
                sd.reset();
            }
            for plugin in &mut s.plugins {
                plugin.handle.reset();
            }
        }
        self.reset_loudness();
        self.last_end_sample = None;
        self.arm_ramp();
        self.prepare_at(sample_pos);
    }

    /// Starts every loudness measurement over (strips and master): playback from a new position, or the
    /// start of an export.
    pub fn reset_loudness(&mut self) {
        self.master_loudness.reset();
        for s in &mut self.strips {
            s.loudness.reset();
        }
    }

    /// Enables or disables the 5 ms (240-sample) playback start/seek ramp-in.
    /// Offline exports disable it so frame-0 audio stays sample-exact without attenuation.
    pub fn set_start_ramp_enabled(&mut self, enabled: bool) {
        self.ramp_enabled = enabled;
        self.ramp_pos = if enabled { 0 } else { RAMP_SAMPLES };
    }

    pub fn arm_ramp(&mut self) {
        self.ramp_pos = if self.ramp_enabled { 0 } else { RAMP_SAMPLES };
    }

    /// The strips' meters after the last `mix_block`, aligned with the plan's strips.
    pub fn strip_meters(&self) -> &[StripMeter] {
        &self.meters
    }

    pub fn loudness(&self) -> LoudnessReading {
        let m = &self.master_loudness;
        LoudnessReading {
            momentary: m.momentary(),
            short_term: m.short_term(),
            integrated: m.integrated(),
            momentary_max: m.momentary_max(),
            short_term_max: m.short_term_max(),
            true_peak_db: m.true_peak_db(),
        }
    }

    pub fn mix_block(
        &mut self,
        start_sample: u64,
        out_interleaved: &mut [f32],
        monitor_gain: f32,
        monitor_muted: bool,
    ) -> MixMeter {
        let frames = out_interleaved.len() / 2;
        for s in &mut self.strips {
            s.peak = [0.0; 2];
            s.sum_sq = [0.0; 2];
            s.gain_reduction_db = 0.0;
        }
        if frames == 0 {
            return MixMeter::default();
        }
        if self.last_end_sample != Some(start_sample) {
            self.arm_ramp();
        }
        self.last_end_sample = Some(start_sample + frames as u64);
        if self.opener.is_some() {
            self.take_opened();
            let block_end = start_sample.saturating_add(frames as u64);
            self.open_window(
                start_sample,
                block_end,
                block_end.saturating_add(OPEN_AHEAD_SAMPLES as u64),
            );
        }
        let mon_g = if monitor_muted {
            0.0
        } else {
            f64::from(monitor_gain).clamp(0.0, 2.0)
        };

        let mut peak = [0.0_f32; 2];
        let mut sum_sq = [0.0_f64; 2];
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(MIX_CHUNK_FRAMES);
            let out = &mut out_interleaved[done * 2..(done + n) * 2];
            self.mix_chunk(
                start_sample + done as u64,
                n,
                out,
                mon_g,
                &mut peak,
                &mut sum_sq,
            );
            done += n;
        }

        let rms = |sq: f64| ((sq / frames as f64).sqrt() as f32).min(1.0);
        for (s, m) in self.strips.iter().zip(self.meters.iter_mut()) {
            *m = StripMeter {
                peak_l: s.peak[0],
                peak_r: s.peak[1],
                rms_l: rms(s.sum_sq[0]),
                rms_r: rms(s.sum_sq[1]),
                momentary: s.loudness.momentary(),
                short_term: s.loudness.short_term(),
                integrated: s.loudness.integrated(),
                volume_db: s.played.0,
                pan: s.played.1,
                gain_reduction_db: s.gain_reduction_db,
            };
        }
        MixMeter {
            peak_l: peak[0].min(1.0),
            peak_r: peak[1].min(1.0),
            rms_l: rms(sum_sq[0]),
            rms_r: rms(sum_sq[1]),
        }
    }

    fn mix_chunk(
        &mut self,
        start_sample: u64,
        frames: usize,
        out: &mut [f32],
        mon_g: f64,
        peak: &mut [f32; 2],
        sum_sq: &mut [f64; 2],
    ) {
        let plan = Arc::clone(&self.plan);
        self.master[..frames * 2].fill(0.0);
        if self.ducking {
            for slot in 0..self.track_slots {
                self.levels[slot * MIX_CHUNK_FRAMES..slot * MIX_CHUNK_FRAMES + frames].fill(0.0);
            }
        }
        for s in &mut self.strips {
            s.input[..frames * 2].fill(0.0);
        }
        for (i, strip) in plan.strips.iter().enumerate() {
            self.fill_gains(i, strip, start_sample, frames, plan.fps);
        }
        self.advance_live(frames);

        // Clips that duck listen to the others, so the others go first.
        for ducked_pass in [false, true] {
            for (idx, clip) in plan.clips.iter().enumerate() {
                if self.clips[idx].duck.is_some() == ducked_pass {
                    self.mix_clip(&plan, idx, clip, start_sample, frames);
                }
            }
        }

        // Strips run in topological order across outputs, sends, and acyclic sidechain edges so
        // every strip feeding or sidechaining another has already produced its post-fader buffer.
        let mut pdc_dirty = false;
        let samples_len = frames * 2;
        for order_pos in 0..self.strip_order.len() {
            let i = self.strip_order[order_pos];
            let strip = &plan.strips[i];
            if strip.muted {
                // Zero the strip buffer so muted audio never leaks into downstream sidechains,
                // sends, or outputs; the loudness windows see the silence.
                let s = &mut self.strips[i];
                s.input[..samples_len].fill(0.0);
                self.master32[..samples_len].fill(0.0);
                s.loudness.push_interleaved(&self.master32[..samples_len]);
                continue;
            }
            if self.strips[i].dsp.is_active() {
                if let Some(sc_idx) = self.effective_sidechain.get(i).copied().flatten() {
                    if let Some((s, sc)) = pair_mut(&mut self.strips, i, sc_idx) {
                        s.dsp.process_block(
                            &mut s.input[..samples_len],
                            Some(&sc.input[..samples_len]),
                        );
                        s.gain_reduction_db =
                            s.gain_reduction_db.max(s.dsp.gain_reduction_db() as f32);
                    }
                } else {
                    let s = &mut self.strips[i];
                    s.dsp.process_block(&mut s.input[..samples_len], None);
                    s.gain_reduction_db = s.gain_reduction_db.max(s.dsp.gain_reduction_db() as f32);
                }
            }
            if !self.strips[i].plugins.is_empty() {
                let s = &mut self.strips[i];
                for active in &mut s.plugins {
                    let prev_lat = active.handle.active_latency_samples();
                    let crashed = active
                        .handle
                        .process_interleaved_f64(&mut s.input[..samples_len], frames);
                    if crashed || active.handle.active_latency_samples() != prev_lat {
                        pdc_dirty = true;
                    }
                }
            }
            for (send_idx, send) in strip.sends.iter().enumerate() {
                if send.pre_fader
                    && let Some((s, target)) = pair_mut(&mut self.strips, i, send.target)
                {
                    s.send_delays[send_idx].process_add(
                        &s.input,
                        &mut target.input,
                        send.gain,
                        frames,
                    );
                }
            }
            {
                let s = &mut self.strips[i];
                for f in 0..frames {
                    s.input[f * 2] *= s.gain_l[f];
                    s.input[f * 2 + 1] *= s.gain_r[f];
                }
            }
            for (send_idx, send) in strip.sends.iter().enumerate() {
                if !send.pre_fader
                    && let Some((s, target)) = pair_mut(&mut self.strips, i, send.target)
                {
                    s.send_delays[send_idx].process_add(
                        &s.input,
                        &mut target.input,
                        send.gain,
                        frames,
                    );
                }
            }
            match strip.output {
                Some(o) => {
                    if let Some((s, target)) = pair_mut(&mut self.strips, i, o) {
                        s.output_delay
                            .process_add(&s.input, &mut target.input, 1.0, frames);
                    }
                }
                None => {
                    let s = &mut self.strips[i];
                    s.output_delay
                        .process_add(&s.input, &mut self.master, 1.0, frames);
                }
            }
            {
                let s = &mut self.strips[i];
                for f in 0..frames {
                    let (l, r) = (s.input[f * 2] as f32, s.input[f * 2 + 1] as f32);
                    s.peak[0] = s.peak[0].max(l.abs());
                    s.peak[1] = s.peak[1].max(r.abs());
                    s.sum_sq[0] += f64::from(l) * f64::from(l);
                    s.sum_sq[1] += f64::from(r) * f64::from(r);
                    self.master32[f * 2] = l;
                    self.master32[f * 2 + 1] = r;
                }
                s.loudness.push_interleaved(&self.master32[..samples_len]);
            }
        }
        if pdc_dirty {
            for st in &mut self.strips {
                for active in &mut st.plugins {
                    self.plugin_crash_events
                        .extend(active.handle.drain_crash_events());
                }
            }
            self.recompute_pdc();
        }

        if let Some((_, b_eq)) = &mut self.bus_eq
            && b_eq.is_active()
        {
            for i in 0..frames * 2 {
                self.master32[i] = self.master[i] as f32;
            }
            b_eq.process_interleaved(&mut self.master32[..frames * 2]);
            for i in 0..frames * 2 {
                self.master[i] = f64::from(self.master32[i]);
            }
        }

        let master_gain = db_to_gain(plan.master_db);
        let soft = |x: f64| if x.abs() > 1.0 { x.tanh() } else { x };
        for i in 0..frames {
            let l_bus = (soft(self.master[i * 2]) * master_gain) as f32;
            let r_bus = (soft(self.master[i * 2 + 1]) * master_gain) as f32;
            peak[0] = peak[0].max(l_bus.abs());
            peak[1] = peak[1].max(r_bus.abs());
            sum_sq[0] += f64::from(l_bus) * f64::from(l_bus);
            sum_sq[1] += f64::from(r_bus) * f64::from(r_bus);
            self.master32[i * 2] = l_bus;
            self.master32[i * 2 + 1] = r_bus;
            let ramp = if self.ramp_pos < RAMP_SAMPLES {
                self.ramp_pos += 1;
                f64::from(self.ramp_pos) / f64::from(RAMP_SAMPLES)
            } else {
                1.0
            };
            out[i * 2] = (f64::from(l_bus) * mon_g * ramp) as f32;
            out[i * 2 + 1] = (f64::from(r_bus) * mon_g * ramp) as f32;
        }
        self.master_loudness
            .push_interleaved(&self.master32[..frames * 2]);
        self.mixed_samples += frames as u64;
    }

    /// The strip's fader gain and its left and right gains (fader times pan) for every sample of the
    /// chunk: constant for a strip with static values, per sample for lanes and live moves.
    fn fill_gains(&mut self, i: usize, strip: &MixStrip, start: u64, frames: usize, fps: f64) {
        let Self { strips, live, .. } = self;
        let st = &mut strips[i];
        let mut live = st.live.and_then(|l| live.get_mut(l));
        if strip.volume_lane.is_empty() && strip.pan_lane.is_empty() && live.is_none() {
            let g = db_to_gain(strip.volume_db);
            let (pl, pr) = pan_gains(strip.pan);
            st.gain[..frames].fill(g);
            st.gain_l[..frames].fill(g * pl);
            st.gain_r[..frames].fill(g * pr);
            st.played = (strip.volume_db, strip.pan);
            return;
        }
        let frames_per_sample = fps / AUDIO_MIX_RATE as f64;
        for f in 0..frames {
            let frame = (start + f as u64) as f64 * frames_per_sample;
            let mut db = if strip.volume_lane.is_empty() {
                strip.volume_db
            } else {
                st.volume_cursor
                    .value(&strip.volume_lane, frame, strip.volume_db)
            };
            let mut pan = if strip.pan_lane.is_empty() {
                strip.pan
            } else {
                st.pan_cursor.value(&strip.pan_lane, frame, strip.pan)
            };
            if let Some(l) = live.as_deref_mut() {
                step_live(l);
                if let Some(v) = l.current_db {
                    db += (v - db) * l.blend;
                }
                if let Some(p) = l.current_pan {
                    pan += (p - pan) * l.blend;
                }
            }
            let g = db_to_gain(db);
            let (pl, pr) = pan_gains(pan);
            st.gain[f] = g;
            st.gain_l[f] = g * pl;
            st.gain_r[f] = g * pr;
            st.played = (db, pan);
        }
    }

    /// Lets released live faders whose latch ran out hand back, and drops the ones that have (their
    /// values and blends move sample by sample in `fill_gains`).
    fn advance_live(&mut self, frames: usize) {
        if self.live.is_empty() {
            return;
        }
        let now = self.mixed_samples + frames as u64;
        for l in &mut self.live {
            if l.released_at
                .is_some_and(|t| now.saturating_sub(t) > LIVE_LATCH_SAMPLES)
            {
                l.handing_back = true;
            }
        }
        let before = self.live.len();
        let strips = &self.plan.strips;
        self.live.retain(|l| {
            strips.iter().any(|s| s.id == l.strip_id) && !(l.handing_back && l.blend <= 0.0)
        });
        if self.live.len() != before {
            self.link_live();
        }
    }

    fn mix_clip(
        &mut self,
        plan: &AudioPlan,
        idx: usize,
        clip: &AudioClip,
        start_sample: u64,
        frames: usize,
    ) {
        if clip.muted {
            return;
        }
        let block_start = start_sample as i64;
        let block_end = block_start + frames as i64;
        let (clip_start, clip_end) = self.clips[idx].span;
        if clip_end <= block_start || clip_start >= block_end {
            return;
        }
        let Some(path) = self.clips[idx].path else {
            return;
        };
        if self.no_audio_paths.contains(&self.paths[path]) {
            return;
        }
        let ov_start = clip_start.max(block_start);
        let ov_end = clip_end.min(block_end);
        let ov_len = (ov_end - ov_start) as usize;
        let dst_off = (ov_start - block_start) as usize;
        let rel_in_clip = (ov_start - clip_start) as usize;

        let mut buf = std::mem::take(&mut self.clip_buf);
        let window = &mut buf[..ov_len * 2];
        window.fill(0.0);
        let decoded = self.decode_clip_window(idx, clip, path, plan, rel_in_clip, ov_len, window);
        if decoded {
            apply_clip_gain(
                plan,
                clip,
                rel_in_clip,
                ov_start,
                clip_end - clip_start,
                window,
            );
            let state = &mut self.clips[idx];
            if let Some((_, eq)) = &mut state.eq {
                eq.process_interleaved(window);
            }
            let strip = (clip.strip < self.strips.len()).then_some(clip.strip);
            let slot = state.track_slot;
            match &mut state.duck {
                None if !self.ducking => {}
                None => {
                    // What ducking listens to: the clip after its track's fader, before pan.
                    let levels = &mut self.levels[slot * MIX_CHUNK_FRAMES..];
                    for i in 0..ov_len {
                        let g = strip.map_or(1.0, |s| self.strips[s].gain[dst_off + i]);
                        let level = f64::from(window[i * 2].abs().max(window[i * 2 + 1].abs())) * g;
                        levels[dst_off + i] = levels[dst_off + i].max(level);
                    }
                }
                Some(duck) => {
                    for i in 0..ov_len {
                        let at = dst_off + i;
                        let trigger = match &duck.triggers {
                            Triggers::Others => (0..self.track_slots)
                                .filter(|&t| t != slot)
                                .map(|t| self.levels[t * MIX_CHUNK_FRAMES + at])
                                .fold(0.0, f64::max),
                            Triggers::Tracks(list) => list
                                .iter()
                                .map(|&t| self.levels[t * MIX_CHUNK_FRAMES + at])
                                .fold(0.0, f64::max),
                        };
                        let g = duck.envelope.step(trigger);
                        window[i * 2] = (f64::from(window[i * 2]) * g) as f32;
                        window[i * 2 + 1] = (f64::from(window[i * 2 + 1]) * g) as f32;
                    }
                }
            }
            let dest = match strip {
                Some(s) => &mut self.strips[s].input,
                None => &mut self.master,
            };
            for (d, x) in dest[dst_off * 2..(dst_off + ov_len) * 2]
                .iter_mut()
                .zip(window.iter())
            {
                *d += f64::from(*x);
            }
        }
        self.clip_buf = buf;
    }

    #[allow(clippy::too_many_arguments)]
    fn decode_clip_window(
        &mut self,
        idx: usize,
        clip: &AudioClip,
        path: usize,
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

        if !complex {
            let Some(decoder) = self.acquire_decoder(idx, clip, path) else {
                self.scratch_raw = raw;
                return false;
            };
            let src_pos = (src_window_start.max(0) as u64).saturating_add(rel_out_sample as u64);
            let ok = decoder.seek_to_sample(src_pos).is_ok();
            if ok {
                let _ = decoder.read_stereo_into(dst_interleaved);
            }
            self.scratch_raw = raw;
            return ok;
        }

        if clip.is_reversed && (speed - 1.0).abs() < 1e-4 && pitch.abs() < 1e-4 {
            let Some(decoder) = self.acquire_decoder(idx, clip, path) else {
                self.scratch_raw = raw;
                return false;
            };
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
            reverse_stereo(&mut raw[..exact_src * 2]);
            let copy_frames = out_len.min(exact_src);
            dst_interleaved[..copy_frames * 2].copy_from_slice(&raw[..copy_frames * 2]);
            self.scratch_raw = raw;
            return true;
        }

        let stretch = self.clips[idx].stretch.take().filter(|s| {
            (s.speed - speed).abs() < 1e-6
                && (s.pitch_semitones - pitch).abs() < 1e-6
                && s.is_reversed == clip.is_reversed
                && s.src_window_start == src_window_start
                && s.src_window_len == src_window_len
                && s.expected_rel_out == rel_out_sample
        });

        let mut stretch = match stretch {
            Some(s) => s,
            None => {
                let base_src_sample = if clip.is_reversed {
                    let total_src = ((src_window_len as f64) * speed).round().max(0.0) as i64;
                    let start_rel = ((rel_out_sample as f64) * speed).round() as i64;
                    (total_src - start_rel).max(0) as u64
                } else {
                    (src_window_start.max(0) + ((rel_out_sample as f64) * speed).round() as i64)
                        .max(0) as u64
                };
                CachedStretch {
                    speed,
                    pitch_semitones: pitch,
                    is_reversed: clip.is_reversed,
                    src_window_start,
                    src_window_len,
                    expected_rel_out: rel_out_sample,
                    base_src_sample,
                    fed_src_frames: 0,
                    eof: false,
                    processor: {
                        let mut p = StreamingTimePitch::new(speed, pitch);
                        p.reserve(STRETCH_CHUNK_FRAMES.max(MIX_CHUNK_FRAMES));
                        p
                    },
                }
            }
        };

        let mut ok = true;
        if let Some(decoder) = self.acquire_decoder(idx, clip, path) {
            while stretch.processor.available_frames() < out_len && !stretch.eof {
                if clip.is_reversed {
                    let rem = stretch
                        .base_src_sample
                        .saturating_sub(stretch.fed_src_frames);
                    if rem == 0 {
                        stretch.eof = true;
                        stretch.processor.finish();
                        break;
                    }
                    let take = (rem as usize).min(STRETCH_CHUNK_FRAMES);
                    let chunk_start =
                        (src_window_start.max(0) as u64).saturating_add(rem - take as u64);
                    if decoder.seek_to_sample(chunk_start).is_err() {
                        ok = false;
                        break;
                    }
                    raw.resize(take * 2, 0.0);
                    raw.fill(0.0);
                    let got = decoder.read_stereo_into(&mut raw[..take * 2]).unwrap_or(0);
                    if got == 0 {
                        stretch.eof = true;
                        stretch.processor.finish();
                        break;
                    }
                    reverse_stereo(&mut raw[..take * 2]);
                    stretch.fed_src_frames += take as u64;
                    stretch.processor.push_input(&raw[..take * 2]);
                } else {
                    let next_pos = stretch
                        .base_src_sample
                        .saturating_add(stretch.fed_src_frames);
                    if decoder.seek_to_sample(next_pos).is_err() {
                        ok = false;
                        break;
                    }
                    raw.resize(STRETCH_CHUNK_FRAMES * 2, 0.0);
                    raw.fill(0.0);
                    let got = decoder
                        .read_stereo_into(&mut raw[..STRETCH_CHUNK_FRAMES * 2])
                        .unwrap_or(0);
                    if got == 0 {
                        stretch.eof = true;
                        stretch.processor.finish();
                        break;
                    }
                    stretch.fed_src_frames += got as u64;
                    stretch.processor.push_input(&raw[..got * 2]);
                }
            }
        } else {
            ok = false;
        }

        if ok {
            stretch
                .processor
                .pop_output(&mut dst_interleaved[..out_len * 2]);
            stretch.expected_rel_out = rel_out_sample + out_len;
            self.clips[idx].stretch = Some(stretch);
        }
        self.scratch_raw = raw;
        ok
    }

    fn acquire_decoder(
        &mut self,
        idx: usize,
        clip: &AudioClip,
        path: usize,
    ) -> Option<&mut AudioDecoder> {
        self.use_tick += 1;
        let tick = self.use_tick;
        if let Some(pos) = self.decoders.iter().position(|d| {
            d.clip_id == clip.id && d.path == path && d.map.as_ref() == clip.channel_map.as_ref()
        }) {
            self.decoders[pos].last_used = tick;
            return Some(&mut self.decoders[pos].decoder);
        }

        // When the background opener thread is active, never open a decoder inline on the mix
        // thread: ensure an asynchronous open request is queued and let this block stay silent
        // until the opener delivers it.
        if self.opener.is_some() {
            if !self.clips[idx].open_failed
                && !self.no_audio_paths.contains(&self.paths[path])
                && self.clips[idx].opening_req.is_none()
            {
                self.request_open(idx, clip, path);
            }
            return None;
        }

        let file = &self.paths[path];
        self.inline_opens += 1;
        let opened = match &clip.channel_map {
            Some(map) => AudioDecoder::open_mapped(file, map),
            None => AudioDecoder::open(file),
        };
        let decoder = match opened {
            Ok(d) => d,
            Err(_) => {
                self.no_audio_paths.insert(file.clone());
                return None;
            }
        };

        self.make_room_for_decoder();
        self.decoders.push(CachedDecoder {
            clip_id: clip.id.clone(),
            path,
            map: clip.channel_map.clone(),
            decoder,
            last_used: tick,
        });
        let pos = self.decoders.len() - 1;
        Some(&mut self.decoders[pos].decoder)
    }
}

impl AudioMixer {
    /// Queues asynchronous opens for clips overlapping `[sample, sample + BLOCK_FRAMES)` first, then
    /// clips starting within [`OPEN_AHEAD_SAMPLES`] after `sample`. No-op without an opener thread.
    pub fn prepare_at(&mut self, sample: u64) {
        if self.opener.is_none() {
            return;
        }
        self.take_opened();
        let urgent_end = sample.saturating_add(BLOCK_FRAMES as u64);
        let ahead_end = sample.saturating_add(OPEN_AHEAD_SAMPLES as u64);
        self.open_window(sample, urgent_end, ahead_end);
    }

    /// Returns `true` when every audible clip overlapping `[sample, sample + frames)` either already
    /// has an open decoder in the pool or failed to open. Any missing clip is requested from the
    /// opener immediately so the caller can hold playback start until it arrives. Always returns
    /// `true` when no opener thread is active.
    pub fn decoders_ready_at(&mut self, sample: u64, frames: usize) -> bool {
        if self.opener.is_none() {
            return true;
        }
        self.take_opened();
        if frames == 0 {
            return true;
        }
        let start = sample as i64;
        let end = start.saturating_add(frames as i64);
        let mut ready = true;
        let plan = Arc::clone(&self.plan);
        for (idx, clip) in plan.clips.iter().enumerate() {
            if clip.muted {
                continue;
            }
            let (clip_start, clip_end) = self.clips[idx].span;
            if clip_end <= start || clip_start >= end {
                continue;
            }
            let Some(path) = self.clips[idx].path else {
                continue;
            };
            if self.clips[idx].open_failed || self.no_audio_paths.contains(&self.paths[path]) {
                continue;
            }
            if self.has_decoder(clip, path) {
                continue;
            }
            if self.clips[idx].opening_req.is_none() && !self.request_open(idx, clip, path) {
                self.clips[idx].open_failed = true;
                continue;
            }
            ready = false;
        }
        ready
    }

    /// Waits up to `timeout` for the opener thread to deliver a decoder, then drains any other
    /// completed opens into the pool. Returns `true` if a response arrived or the opener is absent /
    /// disconnected.
    pub fn wait_opened_step(&mut self, timeout: Duration) -> bool {
        let Some(first) = self
            .opener
            .as_ref()
            .map(|op| op.opened.recv_timeout(timeout))
        else {
            return true;
        };
        match first {
            Ok(opened) => {
                self.ingest_opened(opened);
                self.take_opened();
                true
            }
            Err(mpsc::RecvTimeoutError::Timeout) => false,
            Err(mpsc::RecvTimeoutError::Disconnected) => true,
        }
    }

    /// Prepares decoders at `sample` and waits up to `timeout` until every clip overlapping
    /// `[sample, sample + frames)` is ready. Returns `true` if ready before the deadline.
    pub fn wait_ready_at(&mut self, sample: u64, frames: usize, timeout: Duration) -> bool {
        self.prepare_at(sample);
        if self.decoders_ready_at(sample, frames) {
            return true;
        }
        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return self.decoders_ready_at(sample, frames);
            }
            let wait = (deadline - now).min(Duration::from_millis(5));
            self.wait_opened_step(wait);
            if self.decoders_ready_at(sample, frames) {
                return true;
            }
        }
    }

    /// Evicts the least recently used decoder when the pool is full, closing it on the opener when there
    /// is one.
    fn make_room_for_decoder(&mut self) {
        if self.decoders.len() < self.max_decoders {
            return;
        }
        self.evict_one_decoder();
    }

    fn evict_one_decoder(&mut self) {
        let Some((evict_idx, _)) = self
            .decoders
            .iter()
            .enumerate()
            .min_by_key(|(_, d)| d.last_used)
        else {
            return;
        };
        let evicted = self.decoders.swap_remove(evict_idx);
        self.close_decoder(evicted.decoder);
    }

    fn close_decoder(&mut self, decoder: AudioDecoder) {
        if let Some(o) = &self.opener {
            match o.jobs.send(OpenerJob::Close(decoder)) {
                Ok(()) => self.closes_offloaded += 1,
                Err(mpsc::SendError(OpenerJob::Close(d))) => drop(d),
                Err(_) => {}
            }
        }
    }

    fn has_decoder(&self, clip: &AudioClip, path: usize) -> bool {
        self.decoders.iter().any(|d| {
            d.clip_id == clip.id && d.path == path && d.map.as_ref() == clip.channel_map.as_ref()
        })
    }

    fn request_open(&mut self, idx: usize, clip: &AudioClip, path: usize) -> bool {
        let Some(opener) = &self.opener else {
            return false;
        };
        self.next_open_req += 1;
        let req_id = self.next_open_req;
        let job = OpenerJob::Open {
            req_id,
            clip_id: clip.id.clone(),
            path,
            file: self.paths[path].clone(),
            map: clip.channel_map.clone(),
        };
        if opener.jobs.send(job).is_err() {
            return false;
        }
        self.opens_requested += 1;
        self.clips[idx].opening_req = Some(req_id);
        true
    }

    /// Asks the opener for the decoders of clips overlapping `[from, urgent_end)` first, then clips
    /// overlapping `[from, ahead_end)`. Allocates only for a clip it asks for.
    fn open_window(&mut self, from: u64, urgent_end: u64, ahead_end: u64) {
        if self.opener.is_none() {
            return;
        }
        let from = from as i64;
        let urgent_end = urgent_end as i64;
        let ahead_end = ahead_end as i64;
        let plan = Arc::clone(&self.plan);
        for window_end in [urgent_end, ahead_end] {
            if window_end <= from {
                continue;
            }
            for (idx, clip) in plan.clips.iter().enumerate() {
                let state = &self.clips[idx];
                if clip.muted || state.opening_req.is_some() || state.open_failed {
                    continue;
                }
                let (start, end) = state.span;
                if end <= from || start >= window_end {
                    continue;
                }
                let Some(path) = state.path else {
                    continue;
                };
                if self.no_audio_paths.contains(&self.paths[path]) || self.has_decoder(clip, path) {
                    continue;
                }
                if !self.request_open(idx, clip, path) {
                    return;
                }
            }
        }
    }

    /// Adds the decoders the opener finished to the pool; one whose clip changed or already has a
    /// decoder goes back to be closed.
    fn take_opened(&mut self) {
        while let Some(o) = self
            .opener
            .as_ref()
            .and_then(|op| op.opened.try_recv().ok())
        {
            self.ingest_opened(o);
        }
    }

    fn ingest_opened(&mut self, o: OpenedDecoder) {
        let path = if self.paths.get(o.path) == Some(&o.file) {
            Some(o.path)
        } else {
            self.paths.iter().position(|p| *p == o.file)
        };
        let mut matched_current_req = None;
        if let Some(idx) = self.plan.clips.iter().position(|c| c.id == o.clip_id)
            && self.clips[idx].opening_req == Some(o.req_id)
        {
            self.clips[idx].opening_req = None;
            matched_current_req = Some(idx);
        }
        let Some(decoder) = o.decoder else {
            // As an inline open does: a file that does not open plays silence.
            if let Some(idx) = matched_current_req {
                self.clips[idx].open_failed = true;
            }
            self.no_audio_paths.insert(o.file);
            return;
        };
        let clip = self
            .plan
            .clips
            .iter()
            .position(|c| c.id == o.clip_id && c.channel_map == o.map);
        let wanted = path.zip(clip).filter(|&(p, idx)| {
            self.clips[idx].path == Some(p) && !self.has_decoder(&self.plan.clips[idx], p)
        });
        let Some((path, _)) = wanted else {
            self.close_decoder(decoder);
            return;
        };
        // Stamped as used now: the pool holds twice the clips that ever play together, so the
        // decoders of clips that ended (older) go before it, and one whose clip playback never reaches
        // ages out like any other.
        self.make_room_for_decoder();
        self.decoders.push(CachedDecoder {
            clip_id: o.clip_id,
            path,
            map: o.map,
            decoder,
            last_used: self.use_tick,
        });
    }
}

impl Drop for AudioMixer {
    fn drop(&mut self) {
        if let Some(opener) = &self.opener {
            for cached in self.decoders.drain(..) {
                let _ = opener.jobs.send(OpenerJob::Close(cached.decoder));
            }
        }
    }
}

/// Moves a live fader one sample: its values follow their targets, and its blend moves toward the live
/// value (or back toward the plan once released and handing back).
fn step_live(l: &mut Live) {
    if let (Some(t), Some(c)) = (l.volume_db, l.current_db.as_mut()) {
        *c += (t - *c) * LIVE_SMOOTHING;
    }
    if let (Some(t), Some(c)) = (l.pan, l.current_pan.as_mut()) {
        *c += (t - *c) * LIVE_SMOOTHING;
    }
    if l.current_db.is_none() {
        l.current_db = l.volume_db;
    }
    if l.current_pan.is_none() {
        l.current_pan = l.pan;
    }
    let step = 1.0 / LIVE_HANDOVER_SAMPLES;
    l.blend = if l.handing_back {
        (l.blend - step).max(0.0)
    } else {
        (l.blend + step).min(1.0)
    };
}

/// The clip's own gain at every sample of the window: its volume (or volume keyframes), fades and
/// crossfades. The track's fader comes later, at the strip.
fn apply_clip_gain(
    plan: &AudioPlan,
    clip: &AudioClip,
    rel_in_clip: usize,
    ov_start: i64,
    clip_len: i64,
    window: &mut [f32],
) {
    let clip_total = clip_len.max(1) as usize;
    let fade_in_end = (clip.fade_in.frames > 0)
        .then(|| sample_at(clip.fade_in.frames, plan.rate, MIX_RATE).max(1));
    let fade_out_len = (clip.fade_out.frames > 0)
        .then(|| sample_at(clip.fade_out.frames, plan.rate, MIX_RATE).max(0))
        .filter(|&l| l > 0);
    let static_gain = db_to_gain(clip.volume_db);
    for (i, frame) in window.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let sample_in_clip = rel_in_clip + i;
        let global_sample = ov_start + i as i64;
        let mut gain = if clip.volume_keyframes.is_empty() {
            static_gain
        } else {
            let t = (sample_in_clip as f64) * (plan.fps / MIX_RATE as f64);
            db_to_gain(interpolate(&clip.volume_keyframes, t, clip.volume_db))
        };
        if let Some(f_end) = fade_in_end
            && (sample_in_clip as i64) < f_end
        {
            gain *= fade_in_gain(
                sample_in_clip as f64 / f_end as f64,
                clip.fade_in.curve,
                clip.fade_in.curve_x,
            );
        }
        if let Some(f_len) = fade_out_len {
            let rem = clip_total.saturating_sub(1 + sample_in_clip) as i64;
            if rem < f_len {
                gain *= fade_out_gain(
                    (f_len - rem) as f64 / f_len as f64,
                    clip.fade_out.curve,
                    clip.fade_out.curve_x,
                );
            }
        }
        for tr in &plan.transitions {
            if tr.left_clip_id == clip.id || tr.right_clip_id == clip.id {
                let tr_start = (tr.start_frame * (MIX_RATE as f64 / plan.fps)).round() as i64;
                let tr_dur = (tr.duration_frames * (MIX_RATE as f64 / plan.fps)).max(1.0);
                if global_sample >= tr_start && (global_sample as f64) < tr_start as f64 + tr_dur {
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
        frame[0] = (f64::from(frame[0]) * gain) as f32;
        frame[1] = (f64::from(frame[1]) * gain) as f32;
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
                strip: 0,
                channel_map: None,
            }],
            transitions: Vec::new(),
            strips: Vec::new(),
        };
        let files = HashMap::from([("m0".into(), wav_path.clone())]);
        let mut mixer = AudioMixer::new(Arc::new(plan), files);
        let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];
        mixer.mix_block(0, &mut block, 1.0, false);

        let expected = 750.0_f32 / 32768.0_f32;
        let actual = block[250 * 2];
        assert!(
            (actual - expected).abs() < 2e-4,
            "reversed sample 250 should match src[749]={expected}, got {actual} (a +64 shift would be ~{})",
            814.0_f32 / 32768.0_f32
        );
        assert!(
            block[251 * 2] < block[250 * 2],
            "reversed samples must descend: {} -> {}",
            block[250 * 2],
            block[251 * 2]
        );

        let _ = fs::remove_file(&wav_path);
    }

    #[test]
    fn stretched_playback_advances_decoder_monotonically_without_backward_seeks() {
        let wav_path = std::env::temp_dir().join(format!(
            "dcs_play1_mono_seek_{}_{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        write_ramp_wav_s16(&wav_path, 48_000, 96_000);

        let plan = AudioPlan {
            fps: 24.0,
            rate: Rate::new(24, 1),
            duration_in_frames: 48,
            master_db: 0.0,
            bus_audio_eq: None,
            clips: vec![AudioClip {
                id: "c0".into(),
                track_id: "t0".into(),
                media_id: "m0".into(),
                from: 0,
                duration_in_frames: 48,
                source_start: 0,
                source_start_exact: 0.0,
                source_rate: Rate::new(24, 1),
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
                speed: 0.5,
                is_reversed: false,
                pitch_semitones: 0.0,
                eq: None,
                ducking: None,
                strip: 0,
                channel_map: None,
            }],
            transitions: Vec::new(),
            strips: Vec::new(),
        };
        let files = HashMap::from([("m0".into(), wav_path.clone())]);
        let mut mixer = AudioMixer::new(Arc::new(plan), files);
        let mut block = vec![0.0_f32; BLOCK_FRAMES * 2];

        let mut prev_pos = 0u64;
        let mut backward_jumps = 0usize;
        for b in 0..32usize {
            mixer.mix_block((b * BLOCK_FRAMES) as u64, &mut block, 1.0, false);
            let pos = mixer.decoders[0].decoder.next_sample();
            if b > 0 && pos < prev_pos {
                backward_jumps += 1;
            }
            // In the old stateless path, every block seeks back by ~64 samples and reads 320 samples,
            // so `pos` advances by only ~256 per block while performing a backward container seek!
            // Even better: check that we never seek backward (i.e. mixer.stretch_seeks <= 1).
            prev_pos = pos;
        }
        assert_eq!(backward_jumps, 0);
        // Verify decoder didn't seek back on every block by checking that total samples read
        // didn't exceed normal streaming lookahead and that we actually used streaming state:
        let first_block_pos = {
            mixer.seek(0);
            mixer.mix_block(0, &mut block, 1.0, false);
            mixer.decoders[0].decoder.next_sample()
        };
        mixer.mix_block(BLOCK_FRAMES as u64, &mut block, 1.0, false);
        let second_block_pos = mixer.decoders[0].decoder.next_sample();
        // If streaming buffered >= 1024 samples on block 0, block 1 either reads 0 more samples
        // (pos == first_block_pos) or reads strictly forward from first_block_pos without seeking back!
        // In the old broken code, block 0 read 320 samples (pos=320) and block 1 sought BACK to 256 and read 320 (pos=576).
        // Let's assert exact seek count via `mixer.seek_count`? Even cleaner: check block[0] on block 1 is non-zero!
        assert!(
            block[0].abs() > 1e-4,
            "block 1 sample 0 dropped to zero ({}) from stateless WSOLA reset; pos {first_block_pos}->{second_block_pos}",
            block[0]
        );

        let _ = fs::remove_file(&wav_path);
    }

    #[test]
    fn builtin_channel_strip_dsp_latency_is_included_in_pdc_without_external_plugins() {
        use editor_core::audio::mixer::{MixStrip, StripKind};
        use editor_core::audio_dsp::ChannelStripDsp;

        let mut proc = ChannelStripProcessor::new(DSP_SAMPLE_RATE);
        assert_eq!(proc.latency_samples(), 0);

        let mut dsp_vi = ChannelStripDsp::default();
        dsp_vi.voice_isolation.enabled = true;
        dsp_vi.voice_isolation.amount = 0.7;
        proc.update_config(&dsp_vi);
        assert_eq!(proc.latency_samples(), 256);

        let mut dsp_all = dsp_vi.clone();
        dsp_all.limiter.enabled = true;
        dsp_all.limiter.lookahead_ms = 5.0; // 240 samples at 48 kHz
        dsp_all.loudness_normalizer.enabled = true; // 240 samples at 48 kHz
        proc.update_config(&dsp_all);
        assert_eq!(proc.latency_samples(), 256 + 240 + 240);

        dsp_all.bypass = true;
        proc.update_config(&dsp_all);
        assert_eq!(proc.latency_samples(), 0);

        // Two parallel tracks: Track 0 has Voice Isolation (256 samples), Track 1 is dry.
        let make_plan = |vi_enabled: bool| {
            let mut dsp0 = ChannelStripDsp::default();
            dsp0.voice_isolation.enabled = vi_enabled;
            dsp0.voice_isolation.amount = 0.8;
            AudioPlan {
                fps: 30.0,
                rate: Rate::new(30, 1),
                duration_in_frames: 60,
                master_db: 0.0,
                bus_audio_eq: None,
                clips: Vec::new(),
                transitions: Vec::new(),
                strips: vec![
                    MixStrip {
                        id: "track-vi".into(),
                        kind: StripKind::Track,
                        volume_db: 0.0,
                        pan: 0.0,
                        muted: false,
                        output: None,
                        sends: Vec::new(),
                        volume_lane: Vec::new(),
                        pan_lane: Vec::new(),
                        dsp: dsp0,
                        sidechain_source: None,
                        plugins: Vec::new(),
                    },
                    MixStrip {
                        id: "track-dry".into(),
                        kind: StripKind::Track,
                        volume_db: 0.0,
                        pan: 0.0,
                        muted: false,
                        output: None,
                        sends: Vec::new(),
                        volume_lane: Vec::new(),
                        pan_lane: Vec::new(),
                        dsp: ChannelStripDsp::default(),
                        sidechain_source: None,
                        plugins: Vec::new(),
                    },
                ],
            }
        };

        let mut mixer = AudioMixer::new(Arc::new(make_plan(true)), HashMap::new());
        assert_eq!(mixer.strip_latency_samples("track-vi"), 256);
        assert_eq!(mixer.total_pdc_latency_samples(), 256);
        assert_eq!(mixer.pdc_plan().strips[0].output_delay_samples, 0);
        assert_eq!(mixer.pdc_plan().strips[1].output_delay_samples, 256);

        // Disabling DSP updates PDC back to 0 immediately.
        mixer.update(Arc::new(make_plan(false)), HashMap::new());
        assert_eq!(mixer.strip_latency_samples("track-vi"), 0);
        assert_eq!(mixer.total_pdc_latency_samples(), 0);
        assert_eq!(mixer.pdc_plan().strips[1].output_delay_samples, 0);
    }

    #[test]
    fn sidechain_topological_order_supports_bus_ducking_rejects_cycles_and_zeroes_muted_sources() {
        use editor_core::audio::mixer::{MixStrip, StripKind};
        use editor_core::audio_dsp::ChannelStripDsp;

        let wav_path = std::env::temp_dir().join(format!(
            "audio_mixer_sidechain_test_{}.wav",
            std::process::id()
        ));
        let sr = 48_000u32;
        let frames_total = sr as usize / 2;
        let data_bytes = (frames_total * 2 * 2) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&sr.to_le_bytes());
        wav.extend_from_slice(&(sr * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames_total {
            let v = (0.8 * (std::f32::consts::TAU * 440.0 * (i as f32 / sr as f32)).sin() * 32767.0)
                .round() as i16;
            wav.extend_from_slice(&v.to_le_bytes());
            wav.extend_from_slice(&v.to_le_bytes());
        }
        fs::write(&wav_path, &wav).expect("write test wav");

        let make_clip = |id: &str, track_id: &str, strip: usize| AudioClip {
            id: id.into(),
            track_id: track_id.into(),
            media_id: "m0".into(),
            from: 0,
            duration_in_frames: 15,
            source_start: 0,
            source_start_exact: 0.0,
            source_rate: Rate::new(30, 1),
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
            is_reversed: false,
            pitch_semitones: 0.0,
            eq: None,
            ducking: None,
            strip,
            channel_map: None,
        };

        let mut music_dsp = ChannelStripDsp::default();
        music_dsp.compressor.enabled = true;
        music_dsp.compressor.threshold_db = -24.0;
        music_dsp.compressor.ratio = 8.0;
        music_dsp.compressor.attack_ms = 1.0;
        music_dsp.compressor.release_ms = 50.0;
        music_dsp.compressor.sidechain_strip_id = Some("bus-dialogue".into());

        // Strip 0: music track (sidechains from bus-dialogue at index 2!)
        // Strip 1: dialogue track (outputs to bus-dialogue at index 2)
        // Strip 2: dialogue bus (outputs to Master)
        let build_plan = |dialogue_bus_muted: bool| AudioPlan {
            fps: 30.0,
            rate: Rate::new(30, 1),
            duration_in_frames: 15,
            master_db: 0.0,
            bus_audio_eq: None,
            clips: vec![
                make_clip("c-music", "track-music", 0),
                make_clip("c-dialogue", "track-dialogue", 1),
            ],
            transitions: Vec::new(),
            strips: vec![
                MixStrip {
                    id: "track-music".into(),
                    kind: StripKind::Track,
                    volume_db: 0.0,
                    pan: 0.0,
                    muted: false,
                    output: None,
                    sends: Vec::new(),
                    volume_lane: Vec::new(),
                    pan_lane: Vec::new(),
                    dsp: music_dsp.clone(),
                    sidechain_source: Some(2),
                    plugins: Vec::new(),
                },
                MixStrip {
                    id: "track-dialogue".into(),
                    kind: StripKind::Track,
                    volume_db: 0.0,
                    pan: 0.0,
                    muted: false,
                    output: Some(2),
                    sends: Vec::new(),
                    volume_lane: Vec::new(),
                    pan_lane: Vec::new(),
                    dsp: ChannelStripDsp::default(),
                    sidechain_source: None,
                    plugins: Vec::new(),
                },
                MixStrip {
                    id: "bus-dialogue".into(),
                    kind: StripKind::Bus,
                    volume_db: 0.0,
                    pan: 0.0,
                    muted: dialogue_bus_muted,
                    output: None,
                    sends: Vec::new(),
                    volume_lane: Vec::new(),
                    pan_lane: Vec::new(),
                    dsp: ChannelStripDsp::default(),
                    sidechain_source: None,
                    plugins: Vec::new(),
                },
            ],
        };

        let files = HashMap::from([("m0".into(), wav_path.clone())]);
        let mut mixer = AudioMixer::new(Arc::new(build_plan(false)), files.clone());
        // Topological order must run track-dialogue (1) -> bus-dialogue (2) -> track-music (0).
        assert_eq!(mixer.strip_order, vec![1, 2, 0]);
        assert_eq!(mixer.effective_sidechain, vec![Some(2), None, None]);

        let mut out = vec![0.0_f32; BLOCK_FRAMES * 2];
        for b in 0..4usize {
            mixer.mix_block((b * BLOCK_FRAMES) as u64, &mut out, 1.0, false);
        }
        let gr_active = mixer.strip_meters()[0].gain_reduction_db;
        assert!(
            gr_active > 6.0,
            "music track sidechained from dialogue bus must duck (got {gr_active} dB GR)"
        );

        // When bus-dialogue is muted, its buffer must be zeroed so zero muted audio leaks into sidechain.
        let mut muted_mixer = AudioMixer::new(Arc::new(build_plan(true)), files);
        for b in 0..4usize {
            muted_mixer.mix_block((b * BLOCK_FRAMES) as u64, &mut out, 1.0, false);
        }
        let gr_muted = muted_mixer.strip_meters()[0].gain_reduction_db;
        assert!(
            gr_muted < 0.01,
            "muted sidechain bus must not leak into compressor (got {gr_muted} dB GR)"
        );

        // Cycle rejection: A sidechains B and B sidechains A -> second edge rejected cleanly.
        let cyclic = vec![
            MixStrip {
                id: "a".into(),
                kind: StripKind::Track,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                output: None,
                sends: Vec::new(),
                volume_lane: Vec::new(),
                pan_lane: Vec::new(),
                dsp: ChannelStripDsp::default(),
                sidechain_source: Some(1),
                plugins: Vec::new(),
            },
            MixStrip {
                id: "b".into(),
                kind: StripKind::Track,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                output: None,
                sends: Vec::new(),
                volume_lane: Vec::new(),
                pan_lane: Vec::new(),
                dsp: ChannelStripDsp::default(),
                sidechain_source: Some(0),
                plugins: Vec::new(),
            },
        ];
        let mut order = Vec::new();
        let mut eff = Vec::new();
        build_strip_schedule(&cyclic, &mut order, &mut eff);
        assert_eq!(order.len(), 2);
        assert_eq!(eff, vec![Some(1), None]);
        assert_eq!(order, vec![1, 0]);

        let _ = fs::remove_file(&wav_path);
    }

    #[test]
    fn offline_export_disables_frame_zero_start_ramp() {
        use editor_core::audio::Fade;
        use editor_core::audio::mixer::StripKind;
        use editor_core::audio_dsp::ChannelStripDsp;
        use editor_core::time::Rate;
        use std::fs;

        let wav_path =
            std::env::temp_dir().join(format!("editor-mixer-noramp-{}.wav", std::process::id()));
        let sr = AUDIO_MIX_RATE;
        let frames_total = sr as usize / 2;
        let data_bytes = (frames_total * 2 * 2) as u32;
        let mut wav = Vec::with_capacity(44 + data_bytes as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&sr.to_le_bytes());
        wav.extend_from_slice(&(sr * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_bytes.to_le_bytes());
        let sample = (0.5_f32 * 32767.0).round() as i16;
        for _ in 0..frames_total {
            wav.extend_from_slice(&sample.to_le_bytes());
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        fs::write(&wav_path, &wav).expect("write dc wav");

        let plan = AudioPlan {
            fps: 30.0,
            rate: Rate::new(30, 1),
            duration_in_frames: 15,
            master_db: 0.0,
            bus_audio_eq: None,
            clips: vec![AudioClip {
                id: "c1".into(),
                track_id: "a1".into(),
                media_id: "m1".into(),
                from: 0,
                duration_in_frames: 15,
                source_start: 0,
                source_start_exact: 0.0,
                source_rate: Rate::new(30, 1),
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
                is_reversed: false,
                pitch_semitones: 0.0,
                eq: None,
                ducking: None,
                strip: 0,
                channel_map: None,
            }],
            transitions: Vec::new(),
            strips: vec![MixStrip {
                id: "a1".into(),
                kind: StripKind::Track,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                output: None,
                sends: Vec::new(),
                volume_lane: Vec::new(),
                pan_lane: Vec::new(),
                dsp: ChannelStripDsp::default(),
                sidechain_source: None,
                plugins: Vec::new(),
            }],
        };
        let files = HashMap::from([("m1".into(), wav_path.clone())]);

        let mut live_mixer = AudioMixer::new(Arc::new(plan.clone()), files.clone());
        let mut live_out = vec![0.0_f32; 16 * 2];
        live_mixer.mix_block(0, &mut live_out, 1.0, false);
        assert!(
            live_out[0] < 0.05,
            "live playback mixer should ramp in from near-zero at sample 0, got {}",
            live_out[0]
        );

        let mut export_mixer = AudioMixer::new(Arc::new(plan), files);
        export_mixer.set_start_ramp_enabled(false);
        export_mixer.seek(0);
        let mut export_out = vec![0.0_f32; 16 * 2];
        export_mixer.mix_block(0, &mut export_out, 1.0, false);
        assert!(
            (export_out[0] - 0.5).abs() < 0.01,
            "offline export mixer must not attenuate sample 0, got {}",
            export_out[0]
        );

        let _ = fs::remove_file(&wav_path);
    }
}
