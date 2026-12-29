#[path = "video_lookahead.rs"]
mod lookahead;
#[path = "video_prefetch.rs"]
mod prefetch;

pub use lookahead::{PrewarmRequest, PrewarmStats};
pub use prefetch::{PrefetchLayer, PrefetchOutcome};

use crate::color_kit::Signal;
use crate::source::{Advance, Forward, Frame, Policy, backend_for, open_at_with_surface_cap};
use editor_gpu::color::{Conversion, YuvToLinear};
use editor_gpu::compositing::Picture;
use editor_gpu::interop::{FrameLease, Importer};
use editor_gpu::working::{self, WorkingFormat};
use editor_media::decode::VideoDecoder;
use editor_types::{ColorInfo, PixelFormat, Transfer};
use lookahead::{LookaheadTake, LookaheadWorker, PrewarmedStream};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub type Convert<'a> = dyn Fn(PixelFormat, ColorInfo) -> Result<Conversion, String> + 'a;

pub const DEFAULT_MAX_DECODERS: usize = 6;

pub const DEFAULT_FRAME_CACHE_BYTES: usize = 192 * 1024 * 1024;

pub const DEFAULT_DECODER_SURFACE_CAP: usize = 2;

#[derive(Clone)]
pub struct VideoFrame {
    pub picture: Rc<Picture>,
    pub size: (u32, u32),
    pub texture: Option<Rc<wgpu::Texture>>,
    pub offline: bool,
    /// What the picture holds: display codes, or (only where [`Videos::set_hdr_signals`] asked for them) a PQ or
    /// HLG stream's own BT.2020 codes for a colour-managed project's input transform.
    pub signal: Signal,
}

struct Stream {
    forward: Forward,
    held: Option<Held>,
    before: Option<Held>,
    last_used: u64,
    slot_weight: usize,
}

struct Held {
    frame: VideoFrame,
    from: f64,
    until: f64,
    source_size: (u32, u32),
    reduction: u32,
    fresh: bool,
    texture: Rc<wgpu::Texture>,
}

pub(super) struct CacheEntry<'a> {
    pub from: f64,
    pub until: f64,
    pub source_size: (u32, u32),
    pub reduction: u32,
    pub fresh: bool,
    pub frame: &'a VideoFrame,
    pub texture: &'a Rc<wgpu::Texture>,
}

struct CachedFrame {
    media_id: String,
    from: f64,
    until: f64,
    source_size: (u32, u32),
    reduction: u32,
    frame: VideoFrame,
    texture: Rc<wgpu::Texture>,
    bytes: usize,
    fresh: bool,
    last_used: u64,
}

pub(crate) fn preview_reduction_factor(source: (u32, u32), preview: (u32, u32)) -> u32 {
    let pw = preview.0.max(1);
    let ph = preview.1.max(1);
    for f in [8u32, 4, 2] {
        if source.0.is_multiple_of(f)
            && source.1.is_multiple_of(f)
            && (source.0 / f) >= pw
            && (source.1 / f) >= ph
        {
            return f;
        }
    }
    1
}

const POOLED: usize = 4;
const SLOT_UNITS: usize = 12;
const FULL_HD_PIXELS: u64 = 1920 * 1080;
const SMALL_STREAM_WEIGHT: usize = 3;

pub struct Videos<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    importer: &'a Importer,
    policy: Policy,
    working: Cell<WorkingFormat>,
    to_code: RefCell<YuvToLinear>,
    files: RefCell<HashMap<String, PathBuf>>,
    proxies: RefCell<HashMap<String, PathBuf>>,
    offline: RefCell<HashSet<String>>,
    offline_slate: Option<(Rc<Picture>, (u32, u32))>,
    preview_size: Option<(u32, u32)>,
    play_target_sizes: RefCell<HashMap<String, (u32, u32)>>,
    last_requested_seconds: RefCell<HashMap<String, f64>>,
    decoders: RefCell<HashMap<String, Stream>>,
    max_decoders: usize,
    weighted_decoder_ceiling: Option<usize>,
    path_slot_weights: RefCell<HashMap<PathBuf, usize>>,
    decoder_surface_cap: usize,
    #[cfg(test)]
    allocated_textures: Cell<usize>,
    retain_previous: bool,
    frame_cache: RefCell<Vec<CachedFrame>>,
    reverse_gop: RefCell<prefetch::ReverseGopCache>,
    cache_bytes: Cell<usize>,
    max_cache_bytes: usize,
    cache_hits: Cell<usize>,
    prewarm_hits: Cell<usize>,
    prewarm_waits: Cell<usize>,
    prewarm_misses: Cell<usize>,
    lookahead_enabled: Cell<bool>,
    lookahead: RefCell<Option<LookaheadWorker>>,
    idle_close: Option<usize>,
    retire_marks: RefCell<VecDeque<u64>>,
    clock: Cell<u64>,
    retired_seeks: Cell<usize>,
    pending: RefCell<Vec<FrameLease>>,
    pool: RefCell<Vec<wgpu::Texture>>,
    returning: RefCell<Vec<wgpu::Texture>>,
    convert: Box<Convert<'a>>,
    /// Whether PQ and HLG streams decode to their own codes (a colour-managed project whose config takes them)
    /// rather than tone mapped for SDR.
    hdr_signals: Cell<(bool, bool)>,
    /// The transfer each original declares, probed once when a proxy stands in for it while HDR signals are on.
    original_transfers: RefCell<HashMap<PathBuf, Transfer>>,
}

impl<'a> Videos<'a> {
    pub fn new(
        device: &'a wgpu::Device,
        queue: &'a wgpu::Queue,
        importer: &'a Importer,
        files: HashMap<String, PathBuf>,
    ) -> Self {
        Self {
            device,
            queue,
            importer,
            policy: Policy::Fallback,
            working: Cell::new(WorkingFormat::Float16),
            to_code: RefCell::new(YuvToLinear::new(device, WorkingFormat::Float16)),
            files: RefCell::new(files),
            proxies: RefCell::new(HashMap::new()),
            offline: RefCell::new(HashSet::new()),
            offline_slate: None,
            preview_size: None,
            play_target_sizes: RefCell::new(HashMap::new()),
            last_requested_seconds: RefCell::new(HashMap::new()),
            decoders: RefCell::new(HashMap::new()),
            max_decoders: DEFAULT_MAX_DECODERS,
            weighted_decoder_ceiling: None,
            path_slot_weights: RefCell::new(HashMap::new()),
            decoder_surface_cap: DEFAULT_DECODER_SURFACE_CAP,
            #[cfg(test)]
            allocated_textures: Cell::new(0),
            retain_previous: true,
            frame_cache: RefCell::new(Vec::new()),
            reverse_gop: RefCell::new(prefetch::ReverseGopCache::default()),
            cache_bytes: Cell::new(0),
            max_cache_bytes: DEFAULT_FRAME_CACHE_BYTES,
            cache_hits: Cell::new(0),
            prewarm_hits: Cell::new(0),
            prewarm_waits: Cell::new(0),
            prewarm_misses: Cell::new(0),
            lookahead_enabled: Cell::new(false),
            lookahead: RefCell::new(None),
            idle_close: None,
            retire_marks: RefCell::new(VecDeque::new()),
            clock: Cell::new(0),
            retired_seeks: Cell::new(0),
            pending: RefCell::new(Vec::new()),
            pool: RefCell::new(Vec::new()),
            returning: RefCell::new(Vec::new()),
            convert: Box::new(|format, color| {
                Conversion::display_referred(format, color).map_err(|e| e.to_string())
            }),
            hdr_signals: Cell::new((false, false)),
            original_transfers: RefCell::new(HashMap::new()),
        }
    }

    fn next_tick(&self) -> u64 {
        let next = self.clock.get().wrapping_add(1);
        self.clock.set(next);
        next
    }

    fn recycle_texture(&self, tex: Rc<wgpu::Texture>) {
        if let Ok(unique) = Rc::try_unwrap(tex) {
            self.returning.borrow_mut().push(unique);
        }
    }

    fn retire_stream(&self, mut stream: Stream) {
        self.retired_seeks
            .set(self.retired_seeks.get() + stream.forward.seeks());
        for held in [stream.held.take(), stream.before.take()]
            .into_iter()
            .flatten()
        {
            self.recycle_held(held);
        }
    }

    fn close_stream(&self, stream: Stream) {
        self.retire_stream(stream);
        self.importer.trim_decoder_memory();
    }

    fn recycle_held(&self, held: Held) {
        drop(held.frame);
        self.recycle_texture(held.texture);
    }

    fn evict_media_state(&self, media_id: &str) {
        let prefix = format!("{media_id}\u{0}");
        let shadow_prefix = format!("shadow:{media_id}:");
        self.last_requested_seconds
            .borrow_mut()
            .retain(|k, _| k != media_id && !k.starts_with(&shadow_prefix));
        if let Some(worker) = self.lookahead.borrow().as_ref() {
            worker.clear_media(&prefix);
            worker.clear_media(&shadow_prefix);
        }
        let mut decoders = self.decoders.borrow_mut();
        let keys: Vec<String> = decoders
            .keys()
            .filter(|k| k.starts_with(&prefix) || k.starts_with(&shadow_prefix))
            .cloned()
            .collect();
        for k in keys {
            if let Some(stream) = decoders.remove(&k) {
                self.retire_stream(stream);
            }
        }
        let mut cache = self.frame_cache.borrow_mut();
        let mut i = 0;
        while i < cache.len() {
            if cache[i].media_id == media_id || cache[i].media_id.starts_with(&shadow_prefix) {
                let c = cache.swap_remove(i);
                self.cache_bytes
                    .set(self.cache_bytes.get().saturating_sub(c.bytes));
                drop(c.frame);
                self.recycle_texture(c.texture);
            } else {
                i += 1;
            }
        }
        self.evict_reverse_gop_media(media_id, &shadow_prefix);
    }

    pub fn with_max_decoders(mut self, max: usize) -> Self {
        self.max_decoders = max.max(1);
        self
    }

    pub fn with_weighted_decoder_ceiling(mut self, ceiling: usize) -> Self {
        self.weighted_decoder_ceiling = Some(ceiling.max(1));
        self
    }

    pub fn is_offline(&self, media_id: &str) -> bool {
        self.offline.borrow().contains(media_id)
    }

    pub fn set_play_target_sizes(&self, sizes: HashMap<String, (u32, u32)>) {
        *self.play_target_sizes.borrow_mut() = sizes;
    }

    pub fn clear_play_target_sizes(&self) {
        self.play_target_sizes.borrow_mut().clear();
    }

    pub fn has_play_downscale(&self) -> bool {
        let Some((pw, ph)) = self.preview_size else {
            return false;
        };
        self.play_target_sizes
            .borrow()
            .values()
            .any(|&(w, h)| w < pw || h < ph)
    }

    fn decoder_slot_weight(dims: (u32, u32)) -> usize {
        let px = u64::from(dims.0) * u64::from(dims.1);
        if px == 0 || px > FULL_HD_PIXELS {
            SLOT_UNITS
        } else {
            SMALL_STREAM_WEIGHT
        }
    }

    fn decoder_budget_units(&self) -> usize {
        self.max_decoders.saturating_mul(SLOT_UNITS)
    }

    fn decoder_hard_ceiling(&self) -> usize {
        self.weighted_decoder_ceiling
            .map_or(self.max_decoders, |c| c.max(self.max_decoders))
    }

    fn stream_slot_weight(&self, dims: (u32, u32)) -> usize {
        if self.weighted_decoder_ceiling.is_none() {
            SLOT_UNITS
        } else {
            Self::decoder_slot_weight(dims)
        }
    }

    fn expected_slot_weight(
        &self,
        file: Option<&Path>,
        cache_key: &str,
        streams: &HashMap<String, Stream>,
    ) -> usize {
        if self.weighted_decoder_ceiling.is_none() {
            return SLOT_UNITS;
        }
        if let Some(p) = file
            && let Some(&w) = self.path_slot_weights.borrow().get(p)
        {
            return w;
        }
        let prefix = format!("{cache_key}\u{0}");
        streams
            .iter()
            .find(|(k, _)| k.starts_with(&prefix))
            .map_or(SLOT_UNITS, |(_, s)| s.slot_weight)
    }

    fn record_stream_weight(&self, forward: &Forward, file: Option<&Path>) -> usize {
        let w = self.stream_slot_weight(forward.decoder().dimensions());
        if self.weighted_decoder_ceiling.is_some()
            && let Some(p) = file
        {
            self.path_slot_weights
                .borrow_mut()
                .insert(p.to_path_buf(), w);
        }
        w
    }

    fn evict_decoders_to_budget(
        &self,
        streams: &mut HashMap<String, Stream>,
        incoming_count: usize,
        incoming_units: usize,
    ) {
        let ceiling = self.decoder_hard_ceiling();
        let budget_units = self.decoder_budget_units();
        let mut used_units: usize = streams.values().map(|s| s.slot_weight).sum();
        while !streams.is_empty()
            && (streams.len() + incoming_count > ceiling
                || used_units + incoming_units > budget_units)
        {
            let Some(lru_key) = streams
                .iter()
                .min_by_key(|(_, s)| s.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(evicted) = streams.remove(&lru_key) {
                used_units = used_units.saturating_sub(evicted.slot_weight);
                self.close_stream(evicted);
            }
        }
    }

    fn evict_excess_idle_decoders(&self, pushed_current: bool) {
        let Some(frames) = self.idle_close else {
            return;
        };
        if self.decoders.borrow().len() <= self.max_decoders {
            return;
        }
        let tight = frames.clamp(1, 4);
        let since = {
            let marks = self.retire_marks.borrow();
            if pushed_current {
                (marks.len() > tight).then(|| marks[marks.len() - 1 - tight])
            } else if marks.len() >= tight {
                Some(marks[marks.len() - tight])
            } else if marks.is_empty() {
                Some(self.clock.get().saturating_sub(tight as u64))
            } else {
                None
            }
        };
        let Some(since) = since else { return };
        let mut streams = self.decoders.borrow_mut();
        while streams.len() > self.max_decoders {
            let Some(lru_key) = streams
                .iter()
                .filter(|(_, s)| s.last_used <= since)
                .min_by_key(|(_, s)| s.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(stream) = streams.remove(&lru_key) {
                self.close_stream(stream);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn allocated_textures(&self) -> usize {
        self.allocated_textures.get()
    }

    pub fn with_decoder_surface_cap(mut self, cap: usize) -> Self {
        self.decoder_surface_cap = cap.max(1);
        self
    }

    pub fn with_retain_previous(mut self, retain: bool) -> Self {
        self.retain_previous = retain;
        self
    }

    pub fn with_frame_cache_bytes(mut self, bytes: usize) -> Self {
        self.max_cache_bytes = bytes;
        self
    }

    pub fn with_reverse_gop_cache_bytes(self, bytes: usize) -> Self {
        self.reverse_gop.borrow_mut().max_bytes = bytes;
        self
    }

    pub fn with_working_format(self, working: WorkingFormat) -> Self {
        self.set_working_format(working);
        self
    }

    /// Switches the pictures frames decode into, dropping the cached frames of the other format.
    pub fn set_working_format(&self, working: WorkingFormat) {
        if working == self.working.get() {
            return;
        }
        self.working.set(working);
        *self.to_code.borrow_mut() = YuvToLinear::new(self.device, working);
        for stream in self.decoders.borrow_mut().values_mut() {
            stream.held = None;
            stream.before = None;
        }
        self.frame_cache.borrow_mut().clear();
        self.clear_reverse_gop_held();
        self.cache_bytes.set(0);
        self.pool.borrow_mut().clear();
        self.returning.borrow_mut().clear();
    }

    pub fn working_format(&self) -> WorkingFormat {
        self.working.get()
    }

    /// Decodes PQ (`pq`) and HLG (`hlg`) streams to their own BT.2020 codes, tagged [`Signal::Pq`] and
    /// [`Signal::Hlg`], rather than tone mapped for SDR; a proxy (always SDR) no longer stands in for such a stream.
    /// Drops the cached frames when that changes.
    pub fn set_hdr_signals(&self, pq: bool, hlg: bool) {
        if (pq, hlg) == self.hdr_signals.get() {
            return;
        }
        self.hdr_signals.set((pq, hlg));
        self.decoders.borrow_mut().clear();
        self.frame_cache.borrow_mut().clear();
        self.clear_reverse_gop_held();
        self.cache_bytes.set(0);
    }

    fn signal_of(&self, transfer: Transfer) -> Signal {
        match (transfer, self.hdr_signals.get()) {
            (Transfer::Pq, (true, _)) => Signal::Pq,
            (Transfer::Hlg, (_, true)) => Signal::Hlg,
            _ => Signal::Sdr,
        }
    }

    pub fn open_decoder_count(&self) -> usize {
        self.decoders.borrow().len()
    }

    pub fn cache_hits(&self) -> usize {
        self.cache_hits.get()
    }

    pub fn prewarm_hits(&self) -> usize {
        self.prewarm_hits.get()
    }

    pub fn prewarm_stats(&self) -> PrewarmStats {
        let errors = self
            .lookahead
            .borrow()
            .as_ref()
            .map_or(0, |w| w.error_count());
        PrewarmStats {
            hits: self.prewarm_hits.get(),
            waits: self.prewarm_waits.get(),
            misses: self.prewarm_misses.get(),
            errors,
        }
    }

    pub fn lookahead_errors(&self) -> Vec<String> {
        self.lookahead
            .borrow()
            .as_ref()
            .map_or_else(Vec::new, |w| w.errors())
    }

    /// Whether the lookahead worker has finished opening the stream queued by `prewarm_upcoming` for this layer.
    pub fn prewarm_ready(&self, layer_id: &str, media_id: &str) -> bool {
        let key = format!("{media_id}\u{0}{layer_id}");
        self.lookahead
            .borrow()
            .as_ref()
            .is_some_and(|worker| worker.has_ready(&key))
    }

    pub fn with_idle_close(mut self, frames: usize) -> Self {
        self.idle_close = Some(frames.max(1));
        self
    }

    pub fn with_lookahead(self, enabled: bool) -> Self {
        self.lookahead_enabled.set(enabled);
        if !enabled {
            drop(self.lookahead.borrow_mut().take());
        }
        self
    }

    pub fn prewarm_upcoming(&self, clips: &[(String, String, f64)]) {
        if !self.lookahead_enabled.get() || clips.is_empty() {
            return;
        }
        let mut requests = Vec::with_capacity(clips.len());
        for (layer_id, media_id, start_seconds) in clips {
            let Some(path) = self.resolved_path(media_id) else {
                continue;
            };
            requests.push(PrewarmRequest {
                layer_id: layer_id.clone(),
                cache_key: media_id.clone(),
                path,
                start_seconds: *start_seconds,
            });
        }
        self.prewarm_requests(&requests);
    }

    pub fn prewarm_requests(&self, requests: &[PrewarmRequest]) {
        if !self.lookahead_enabled.get() || requests.is_empty() {
            return;
        }
        let mut jobs = Vec::with_capacity(requests.len());
        {
            let decoders = self.decoders.borrow();
            let offline = self.offline.borrow();
            for req in requests {
                if offline.contains(&req.cache_key) {
                    continue;
                }
                let key = format!("{}\u{0}{}", req.cache_key, req.layer_id);
                if decoders.contains_key(&key) {
                    continue;
                }
                jobs.push((key, req.path.clone(), req.start_seconds));
            }
        }
        if jobs.is_empty() {
            return;
        }
        let Ok(backend) = backend_for(self.importer) else {
            return;
        };
        let mut worker_slot = self.lookahead.borrow_mut();
        let worker = worker_slot.get_or_insert_with(|| {
            LookaheadWorker::new(backend, self.policy, self.decoder_surface_cap)
        });
        for (key, path, start_seconds) in jobs {
            worker.enqueue(key, path, start_seconds);
        }
    }

    pub fn with_offline_slate(mut self, slate: Option<(Rc<Picture>, (u32, u32))>) -> Self {
        self.offline_slate = slate;
        self
    }

    pub fn with_preview_size(mut self, size: (u32, u32)) -> Self {
        self.preview_size = Some((size.0.max(1), size.1.max(1)));
        self
    }

    pub fn add_files(&self, files: HashMap<String, PathBuf>) {
        let mut current = self.files.borrow_mut();
        let mut offline = self.offline.borrow_mut();
        let proxies = self.proxies.borrow();
        for (id, path) in files {
            offline.remove(&id);
            let changed = current.get(&id).is_some_and(|prev| prev != &path);
            if changed && !proxies.contains_key(&id) {
                self.evict_media_state(&id);
            }
            current.insert(id, path);
        }
    }

    pub fn set_proxies(&self, new_proxies: HashMap<String, PathBuf>) {
        let files = self.files.borrow();
        let mut proxies = self.proxies.borrow_mut();
        let mut offline = self.offline.borrow_mut();
        let affected: HashSet<String> = proxies.keys().chain(new_proxies.keys()).cloned().collect();
        let old = std::mem::replace(&mut *proxies, new_proxies);
        for id in affected {
            let prev_path = old.get(&id).or_else(|| files.get(&id));
            let next_path = proxies.get(&id).or_else(|| files.get(&id));
            if prev_path != next_path {
                offline.remove(&id);
                self.evict_media_state(&id);
            }
        }
    }

    pub fn with_policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }

    pub fn refusals(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .decoders
            .borrow()
            .iter()
            .filter_map(|(key, s)| {
                let media = key.split('\u{0}').next().unwrap_or(key);
                s.forward
                    .decoder()
                    .refusal()
                    .map(|r| (media.to_string(), r.to_string()))
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }

    pub fn with_conversion(mut self, convert: Box<Convert<'a>>) -> Self {
        self.convert = convert;
        self
    }

    pub fn original_path(&self, media_id: &str) -> Option<PathBuf> {
        self.files.borrow().get(media_id).cloned()
    }

    pub fn original_files_snapshot(&self) -> HashMap<String, PathBuf> {
        self.files.borrow().clone()
    }

    pub fn proxies_snapshot(&self) -> HashMap<String, PathBuf> {
        self.proxies.borrow().clone()
    }

    pub fn resolved_path(&self, media_id: &str) -> Option<PathBuf> {
        let original = self.files.borrow().get(media_id).cloned();
        let Some(proxy) = self.proxies.borrow().get(media_id).cloned() else {
            return original;
        };
        if self.hdr_signals.get() != (false, false)
            && let Some(original) = original
        {
            let transfer = *self
                .original_transfers
                .borrow_mut()
                .entry(original.clone())
                .or_insert_with(|| {
                    VideoDecoder::probe(&original).map_or(Transfer::Unspecified, |i| i.transfer)
                });
            if self.signal_of(transfer) != Signal::Sdr {
                return Some(original);
            }
        }
        Some(proxy)
    }

    fn cache_lookup(&self, media_id: &str, seconds: f64) -> Option<VideoFrame> {
        if self.max_cache_bytes == 0 {
            return None;
        }
        let tick = self.next_tick();
        let mut cache = self.frame_cache.borrow_mut();
        let entry = cache.iter_mut().find(|e| {
            e.media_id == media_id
                && seconds + 1e-4 >= e.from
                && seconds + 1e-4 < e.until
                && e.reduction <= self.effective_reduction(e.source_size, media_id)
        })?;
        entry.last_used = tick;
        self.cache_hits.set(self.cache_hits.get() + 1);
        Some(entry.frame.clone())
    }

    pub(super) fn cache_insert_entry(&self, media_id: &str, e: CacheEntry<'_>) {
        if self.max_cache_bytes == 0 {
            return;
        }
        let bytes = (e.frame.size.0 as usize)
            .saturating_mul(e.frame.size.1 as usize)
            .saturating_mul(self.working.get().bytes_per_pixel() as usize);
        if bytes > self.max_cache_bytes {
            return;
        }
        let tick = self.next_tick();
        let mut cache = self.frame_cache.borrow_mut();
        let mut until = e.until.max(e.from + 2e-4);
        for existing in cache.iter_mut() {
            if existing.media_id != media_id || (existing.from - e.from).abs() < 1e-5 {
                continue;
            }
            if existing.from < e.from && existing.until > e.from {
                existing.until = e.from;
            } else if existing.from > e.from {
                until = until.min(existing.from);
            }
        }
        if let Some(existing) = cache
            .iter_mut()
            .find(|x| x.media_id == media_id && (x.from - e.from).abs() < 1e-5)
        {
            existing.until = until;
            existing.last_used = tick;
            if e.reduction < existing.reduction {
                let old_bytes = existing.bytes;
                let old_tex = std::mem::replace(&mut existing.texture, e.texture.clone());
                existing.frame = e.frame.clone();
                existing.source_size = e.source_size;
                existing.reduction = e.reduction;
                existing.bytes = bytes;
                existing.fresh = existing.fresh || e.fresh;
                self.cache_bytes
                    .set(self.cache_bytes.get().saturating_sub(old_bytes) + bytes);
                self.recycle_texture(old_tex);
            }
            return;
        }
        while self.cache_bytes.get() + bytes > self.max_cache_bytes {
            let victim = cache
                .iter()
                .enumerate()
                .filter(|(_, x)| !x.fresh)
                .min_by_key(|(_, x)| x.last_used)
                .or_else(|| cache.iter().enumerate().min_by_key(|(_, x)| x.last_used))
                .map(|(i, _)| i);
            let Some(idx) = victim else { break };
            let c = cache.swap_remove(idx);
            self.cache_bytes
                .set(self.cache_bytes.get().saturating_sub(c.bytes));
            drop(c.frame);
            self.recycle_texture(c.texture);
        }
        cache.push(CachedFrame {
            media_id: media_id.to_string(),
            from: e.from,
            until,
            source_size: e.source_size,
            reduction: e.reduction,
            frame: e.frame.clone(),
            texture: e.texture.clone(),
            bytes,
            fresh: e.fresh,
            last_used: tick,
        });
        self.cache_bytes.set(self.cache_bytes.get() + bytes);
    }

    fn offline_slate_frame(&self) -> Option<VideoFrame> {
        let (picture, size) = self.offline_slate.as_ref()?;
        Some(VideoFrame {
            picture: picture.clone(),
            size: *size,
            texture: None,
            offline: true,
            signal: Signal::Sdr,
        })
    }

    pub fn frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        layer: &str,
        media_id: &str,
        seconds: f64,
    ) -> Result<Option<VideoFrame>, String> {
        if self.offline.borrow().contains(media_id)
            && let Some(slate) = self.offline_slate_frame()
        {
            return Ok(Some(slate));
        }
        let path = self.resolved_path(media_id);
        match self.frame_for_path(encoder, layer, media_id, path.as_deref(), seconds, true) {
            Ok(res) => Ok(res),
            Err(err) => {
                if let Some(slate) = self.offline_slate_frame() {
                    self.offline.borrow_mut().insert(media_id.to_owned());
                    return Ok(Some(slate));
                }
                Err(err)
            }
        }
    }

    pub fn frame_from_path(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        layer: &str,
        cache_key: &str,
        path: &std::path::Path,
        seconds: f64,
    ) -> Result<Option<VideoFrame>, String> {
        self.frame_for_path(encoder, layer, cache_key, Some(path), seconds, false)
    }

    fn take_prewarmed_now(&self, key: &str, path: Option<&Path>) -> Option<PrewarmedStream> {
        self.lookahead.borrow().as_ref()?.take_ready_now(key, path?)
    }

    fn take_prewarmed_or_wait(
        &self,
        key: &str,
        path: Option<&Path>,
        seconds: f64,
    ) -> LookaheadTake {
        let lookahead = self.lookahead.borrow();
        let (Some(path), Some(worker)) = (path, lookahead.as_ref()) else {
            return LookaheadTake::Miss;
        };
        worker.take_ready_or_wait(key, path, seconds)
    }

    fn frame_for_path(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        layer: &str,
        cache_key: &str,
        file: Option<&Path>,
        seconds: f64,
        allow_offline_slate: bool,
    ) -> Result<Option<VideoFrame>, String> {
        if allow_offline_slate
            && self.offline.borrow().contains(cache_key)
            && let Some(slate) = self.offline_slate_frame()
        {
            return Ok(Some(slate));
        }

        let key = format!("{cache_key}\u{0}{layer}");
        if let Some(cached) = self.cache_lookup_or_reverse(encoder, cache_key, &key, seconds)? {
            self.record_requested_seconds(&key, seconds);
            self.close_idle_decoders_on_hit();
            return Ok(Some(cached));
        }

        let prev_req = self.record_requested_seconds(&key, seconds);
        let tick = self.next_tick();
        let mut streams = self.decoders.borrow_mut();
        if let Some(reused) =
            self.try_reuse_held_or_adopt(&mut streams, cache_key, &key, seconds, tick)
        {
            return Ok(Some(reused));
        }
        let mut initial_decoded: Option<Frame> = None;
        let mut prewarm_fallback: Option<Frame> = None;
        if !streams.contains_key(&key) {
            let est_weight = self.expected_slot_weight(file, cache_key, &streams);
            self.evict_decoders_to_budget(&mut streams, 1, est_weight);
            let prewarm_stream = match self.take_prewarmed_or_wait(&key, file, seconds) {
                LookaheadTake::Ready(s) => {
                    self.prewarm_hits.set(self.prewarm_hits.get() + 1);
                    Some(s)
                }
                LookaheadTake::Waited(s) => {
                    self.prewarm_hits.set(self.prewarm_hits.get() + 1);
                    self.prewarm_waits.set(self.prewarm_waits.get() + 1);
                    Some(s)
                }
                LookaheadTake::Failed(err) => {
                    if self.lookahead_enabled.get() {
                        self.prewarm_misses.set(self.prewarm_misses.get() + 1);
                    }
                    return Err(err);
                }
                LookaheadTake::Miss => {
                    if self.lookahead_enabled.get() {
                        self.prewarm_misses.set(self.prewarm_misses.get() + 1);
                    }
                    None
                }
            };
            let was_prewarmed = prewarm_stream.is_some();
            let forward = if let Some(prewarmed) = prewarm_stream {
                let ahead_pts = prewarmed.forward.ahead_pts_seconds();
                let mut forward = prewarmed.forward;
                if let Some(frame) = prewarmed.first_frame {
                    let from = frame.info().pts as f64 * frame.info().time_base.as_f64();
                    let matches_start = (prewarmed.start_seconds - seconds).abs() <= 1e-4
                        || (from <= seconds + 1e-4
                            && ahead_pts.is_some_and(|next_pts| seconds + 1e-4 < next_pts));
                    if matches_start {
                        initial_decoded = Some(frame);
                    } else if seconds + 1e-4 < from {
                        forward.forget();
                    } else {
                        prewarm_fallback = Some(frame);
                    }
                }
                forward
            } else {
                let file_path =
                    file.ok_or_else(|| format!("the media `{cache_key}` has no file"))?;
                let (forward, shown) = open_at_with_surface_cap(
                    backend_for(self.importer)?,
                    file_path,
                    self.policy,
                    seconds,
                    self.decoder_surface_cap,
                )
                .map_err(|e| format!("{}: {e}", file_path.display()))?;
                initial_decoded = shown;
                forward
            };
            let slot_weight = self.record_stream_weight(&forward, file);
            self.evict_decoders_to_budget(&mut streams, 1, slot_weight);
            streams.insert(
                key.clone(),
                Stream {
                    forward,
                    held: None,
                    before: None,
                    last_used: tick,
                    slot_weight,
                },
            );
            if !was_prewarmed && initial_decoded.is_none() {
                return Ok(None);
            }
        }

        let Some(stream) = streams.get_mut(&key) else {
            return Err(format!("the media `{cache_key}` stream was not inserted"));
        };
        stream.last_used = tick;
        let is_backward = self.reverse_gop_budget() > 0
            && (stream.forward.is_backward_step(seconds)
                || prev_req.is_some_and(|p| seconds + 1e-4 < p && p - seconds <= 5.0));
        if initial_decoded.is_none()
            && is_backward
            && let prefetch::BackwardGopOutcome::Frame(frame) =
                self.decode_backward_gop_cancelable(encoder, stream, cache_key, seconds, &|| false)?
        {
            return Ok(Some(frame));
        }
        let decoded = if let Some(frame) = initial_decoded {
            frame
        } else {
            if let (Some(b), Some(h)) = (&stream.before, &stream.held)
                && seconds + 1e-4 >= b.from
                && seconds + 1e-4 < h.from
                && b.reduction <= self.effective_reduction(b.source_size, cache_key)
            {
                return Ok(Some(b.frame.clone()));
            }
            let advance_err = |e: String| format!("the media `{cache_key}` at {seconds} s: {e}");
            match stream.forward.advance(seconds).map_err(advance_err)? {
                Advance::Nothing | Advance::Cancelled => return Ok(None),
                Advance::Same => {
                    if let Some(h) = stream.held.as_ref()
                        && h.reduction <= self.effective_reduction(h.source_size, cache_key)
                    {
                        return Ok(Some(h.frame.clone()));
                    }
                    if let Some(fallback) = prewarm_fallback.take() {
                        fallback
                    } else {
                        stream.forward.forget();
                        match stream.forward.advance(seconds).map_err(advance_err)? {
                            Advance::New(f) => f,
                            Advance::Nothing | Advance::Cancelled => return Ok(None),
                            Advance::Same => {
                                return Err(format!(
                                    "the media `{cache_key}` holds no frame to show again"
                                ));
                            }
                        }
                    }
                }
                Advance::New(f) => f,
            }
        };
        let imported = self.import_and_store_frame(encoder, stream, cache_key, decoded)?;
        drop(streams);
        for old in [imported.drop_prev, imported.drop_before]
            .into_iter()
            .flatten()
        {
            self.recycle_held(old);
        }
        self.cache_insert_entry(
            cache_key,
            CacheEntry {
                from: imported.from,
                until: imported.until,
                source_size: imported.source_size,
                reduction: imported.reduction,
                fresh: true,
                frame: &imported.frame,
                texture: &imported.texture,
            },
        );
        Ok(Some(imported.frame))
    }

    pub(super) fn make_linear_texture(
        &self,
        info: &editor_types::FrameInfo,
        w: u32,
        h: u32,
    ) -> wgpu::Texture {
        #[cfg(test)]
        self.allocated_textures
            .set(self.allocated_textures.get() + 1);
        if w == info.width && h == info.height {
            YuvToLinear::output_texture(
                self.device,
                info,
                self.working.get(),
                wgpu::TextureUsages::TEXTURE_BINDING,
            )
        } else {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("preview linear picture"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: working::texture_format(self.working.get()),
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        }
    }

    fn evict_decoders_idle_since(&self, since: u64) {
        let mut streams = self.decoders.borrow_mut();
        let idle: Vec<String> = streams
            .iter()
            .filter(|(_, s)| s.last_used <= since)
            .map(|(k, _)| k.clone())
            .collect();
        for key in idle {
            if let Some(stream) = streams.remove(&key) {
                self.close_stream(stream);
            }
        }
    }

    fn close_idle_decoders_on_hit(&self) {
        let Some(frames) = self.idle_close else {
            return;
        };
        let marks = self.retire_marks.borrow();
        let since = if marks.len() >= frames {
            marks.front().copied()
        } else if marks.is_empty() {
            Some(self.clock.get().saturating_sub(frames as u64))
        } else {
            None
        };
        drop(marks);
        if let Some(since) = since {
            self.evict_decoders_idle_since(since);
        }
        self.evict_excess_idle_decoders(false);
    }

    /// Advances the idle decoder window by one frame and closes decoders that
    /// have not been used within `idle_close` frames.
    pub fn close_idle_decoders(&self) {
        if let Some(frames) = self.idle_close {
            let mut marks = self.retire_marks.borrow_mut();
            marks.push_back(self.clock.get());
            if marks.len() > frames
                && let Some(since) = marks.pop_front()
            {
                drop(marks);
                self.evict_decoders_idle_since(since);
            } else {
                drop(marks);
            }
            self.evict_excess_idle_decoders(true);
        }
    }

    pub fn retire(&self, queue: &wgpu::Queue) {
        for lease in self.pending.borrow_mut().drain(..) {
            lease.retire(queue);
        }
        self.give_back();
        for stream in self.decoders.borrow_mut().values_mut() {
            for held in [&mut stream.held, &mut stream.before].into_iter().flatten() {
                held.fresh = false;
            }
        }
        for cached in self.frame_cache.borrow_mut().iter_mut() {
            cached.fresh = false;
        }
        self.retire_reverse_gop();
        self.close_idle_decoders();
    }

    pub fn abandon(&self) {
        if let Some(worker) = self.lookahead.borrow().as_ref() {
            worker.clear_all();
        }
        let mut pending = self.pending.borrow_mut();
        for stream in self.decoders.borrow_mut().values_mut() {
            if stream.held.as_ref().is_some_and(|h| h.fresh) {
                for held in [stream.held.take(), stream.before.take()]
                    .into_iter()
                    .flatten()
                {
                    self.recycle_held(held);
                }
                stream.forward.forget();
            }
        }
        {
            let mut cache = self.frame_cache.borrow_mut();
            let mut i = 0;
            while i < cache.len() {
                if cache[i].fresh {
                    let c = cache.swap_remove(i);
                    self.cache_bytes
                        .set(self.cache_bytes.get().saturating_sub(c.bytes));
                    drop(c.frame);
                    self.recycle_texture(c.texture);
                } else {
                    i += 1;
                }
            }
        }
        self.abandon_reverse_gop();
        for lease in pending.drain(..) {
            lease.retire(self.queue);
        }
        self.give_back();
    }

    fn give_back(&self) {
        let cap = if self.max_cache_bytes == 0 {
            if self.retain_previous { 2 } else { 1 }
        } else {
            POOLED
        };
        let mut pool = self.pool.borrow_mut();
        let format = working::texture_format(self.working.get());
        for t in self.returning.borrow_mut().drain(..) {
            if t.format() != format {
                continue;
            }
            let same = pool
                .iter()
                .filter(|p| p.width() == t.width() && p.height() == t.height())
                .count();
            if same < cap {
                pool.push(t);
            }
        }
    }

    pub fn pending(&self) -> usize {
        self.pending.borrow().len()
    }

    pub fn seeks(&self) -> usize {
        self.retired_seeks.get()
            + self
                .decoders
                .borrow()
                .values()
                .map(|s| s.forward.seeks())
                .sum::<usize>()
    }
}

impl Drop for Videos<'_> {
    fn drop(&mut self) {
        drop(self.lookahead.borrow_mut().take());
        let mut pending = std::mem::take(&mut *self.pending.borrow_mut());
        self.abandon_reverse_gop();
        for lease in pending.drain(..) {
            lease.retire(self.queue);
        }
        self.decoders.borrow_mut().clear();
        self.frame_cache.borrow_mut().clear();
        self.reverse_gop.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_gpu::device::Gpu;

    fn dummy_frame(device: &wgpu::Device, size: (u32, u32)) -> (VideoFrame, Rc<wgpu::Texture>) {
        let texture = Rc::new(device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test video frame"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        }));
        let picture = Rc::new(Picture::from_view(texture.create_view(&Default::default())));
        let frame = VideoFrame {
            picture,
            size,
            texture: Some(texture.clone()),
            offline: false,
            signal: Signal::Sdr,
        };
        (frame, texture)
    }

    #[test]
    fn cache_insert_backward_scrub_clamps_until_and_updates_duplicate_from() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, HashMap::new())
            .with_frame_cache_bytes(65_536);

        let (frame_b, tex_b) = dummy_frame(&gpu.device, (64, 64));
        let (frame_a, tex_a) = dummy_frame(&gpu.device, (64, 64));
        let (frame_evict, tex_evict) = dummy_frame(&gpu.device, (64, 64));

        let put =
            |id: &str, from: f64, until: f64, frame: &VideoFrame, texture: &Rc<wgpu::Texture>| {
                let e = CacheEntry {
                    from,
                    until,
                    source_size: frame.size,
                    reduction: 1,
                    fresh: true,
                    frame,
                    texture,
                };
                videos.cache_insert_entry(id, e);
            };
        put("m", 0.0167, 0.0500, &frame_b, &tex_b);
        put("m", 0.0, 0.0333, &frame_a, &tex_a);

        let hit_b = videos.cache_lookup("m", 0.020).expect("hit B");
        assert!(Rc::ptr_eq(&hit_b.picture, &frame_b.picture));

        {
            let cache = videos.frame_cache.borrow();
            let entry_a = cache
                .iter()
                .find(|e| e.media_id == "m" && e.from == 0.0)
                .expect("entry A");
            assert!(
                (entry_a.until - 0.0167).abs() < 1e-9,
                "A.until ({}) must clamp to B.from",
                entry_a.until
            );
        }

        put("m", 0.0167, 0.0800, &frame_b, &tex_b);
        {
            let cache = videos.frame_cache.borrow();
            let entry_b = cache
                .iter()
                .find(|e| e.media_id == "m" && (e.from - 0.0167).abs() < 1e-6)
                .expect("entry B");
            assert!((entry_b.until - 0.0800).abs() < 1e-9);
        }

        videos.retire(&gpu.queue);
        let _ = videos.cache_lookup("m", 0.0);
        let _ = videos.cache_lookup("m", 0.020);
        put("other", 0.0, 0.033, &frame_evict, &tex_evict);
        let _ = tex_evict;
        if let Some(hit) = videos.cache_lookup("m", 0.020) {
            assert!(Rc::ptr_eq(&hit.picture, &frame_b.picture));
        }
    }

    #[test]
    fn evict_media_state_evicts_shadow_prefix_entries_without_touching_siblings() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, HashMap::new());

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert!(
            videos
                .frame_from_path(&mut enc, "layer-1", "m1", &clip, 0.0)
                .expect("decode m1")
                .is_some()
        );
        assert!(
            videos
                .frame_from_path(&mut enc, "layer-1", "shadow:m1:job-1:10:5", &clip, 0.0)
                .expect("decode shadow m1")
                .is_some()
        );
        assert!(
            videos
                .frame_from_path(&mut enc, "layer-1", "shadow:m10:job-1:10:5", &clip, 0.0)
                .expect("decode shadow m10")
                .is_some()
        );
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);

        assert_eq!(videos.open_decoder_count(), 3);
        videos.evict_media_state("m1");
        assert_eq!(videos.open_decoder_count(), 1);
        assert!(
            videos
                .decoders
                .borrow()
                .contains_key("shadow:m10:job-1:10:5\u{0}layer-1")
        );
        assert!(videos.cache_lookup("m1", 0.0).is_none());
        assert!(videos.cache_lookup("shadow:m1:job-1:10:5", 0.0).is_none());
        assert!(videos.cache_lookup("shadow:m10:job-1:10:5", 0.0).is_some());
    }

    #[test]
    fn lru_decoder_eviction_recycles_held_textures_into_pool() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, HashMap::new())
            .with_max_decoders(1)
            .with_frame_cache_bytes(0);

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let f1 = videos
            .frame_from_path(&mut enc, "layer-1", "k1", &clip, 0.0)
            .expect("k1")
            .expect("frame");
        drop(f1);
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        assert_eq!(videos.pool.borrow().len(), 0);

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let f2 = videos
            .frame_from_path(&mut enc, "layer-2", "k2", &clip, 0.0)
            .expect("k2")
            .expect("frame");
        drop(f2);
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        assert!(
            !videos.pool.borrow().is_empty(),
            "evicted decoder's held texture must be recycled into self.pool"
        );
    }
}
