use crate::color_kit::Signal;
use crate::source::{
    Advance, Forward, Frame, Policy, backend_for, import, open_at_with_surface_cap,
};
use editor_gpu::color::{Conversion, YuvToLinear};
use editor_gpu::compositing::Picture;
use editor_gpu::interop::{FrameLease, Importer};
use editor_gpu::working::{self, WorkingFormat};
use editor_media::decode::{Backend, VideoDecoder};
use editor_types::{ColorInfo, PixelFormat, Transfer};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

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
}

struct Held {
    frame: VideoFrame,
    from: f64,
    fresh: bool,
    texture: Rc<wgpu::Texture>,
}

struct CachedFrame {
    media_id: String,
    from: f64,
    until: f64,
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
const MAX_LOOKAHEAD_PENDING: usize = 2;
const MAX_LOOKAHEAD_READY: usize = 2;

struct LookaheadJob {
    key: String,
    path: PathBuf,
    start_seconds: f64,
}

struct PrewarmedStream {
    path: PathBuf,
    start_seconds: f64,
    forward: Forward,
    first_frame: Option<Frame>,
    seq: u64,
}

#[derive(Default)]
struct LookaheadState {
    stop: bool,
    pending: VecDeque<LookaheadJob>,
    in_flight: HashSet<String>,
    ready: HashMap<String, PrewarmedStream>,
    seq: u64,
}

struct LookaheadWorker {
    shared: Arc<(Mutex<LookaheadState>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl LookaheadWorker {
    fn new(backend: Backend, policy: Policy, surface_cap: usize) -> Self {
        let shared = Arc::new((Mutex::new(LookaheadState::default()), Condvar::new()));
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("video lookahead".into())
            .spawn(move || {
                let (lock, cv) = &*thread_shared;
                loop {
                    let job = {
                        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while !st.stop && st.pending.is_empty() {
                            st = cv.wait(st).unwrap_or_else(|e| e.into_inner());
                        }
                        if st.stop {
                            return;
                        }
                        let Some(job) = st.pending.pop_front() else {
                            continue;
                        };
                        st.in_flight.insert(job.key.clone());
                        job
                    };
                    let opened = open_at_with_surface_cap(
                        backend.clone(),
                        &job.path,
                        policy,
                        job.start_seconds,
                        surface_cap,
                    );
                    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                    st.in_flight.remove(&job.key);
                    if st.stop {
                        drop(opened);
                        return;
                    }
                    if let Ok((forward, first_frame)) = opened {
                        st.seq += 1;
                        let seq = st.seq;
                        if st.ready.len() >= MAX_LOOKAHEAD_READY
                            && !st.ready.contains_key(&job.key)
                            && let Some(oldest_key) = st
                                .ready
                                .iter()
                                .min_by_key(|(_, v)| v.seq)
                                .map(|(k, _)| k.clone())
                        {
                            st.ready.remove(&oldest_key);
                        }
                        st.ready.insert(
                            job.key,
                            PrewarmedStream {
                                path: job.path,
                                start_seconds: job.start_seconds,
                                forward,
                                first_frame,
                                seq,
                            },
                        );
                    }
                }
            })
            .ok();
        Self { shared, thread }
    }

    fn enqueue(&self, key: String, path: PathBuf, start_seconds: f64) {
        let (lock, cv) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if st.stop
            || st.in_flight.contains(&key)
            || st
                .ready
                .get(&key)
                .is_some_and(|r| r.path == path && (r.start_seconds - start_seconds).abs() < 1e-4)
            || st.pending.iter().any(|p| {
                p.key == key && p.path == path && (p.start_seconds - start_seconds).abs() < 1e-4
            })
        {
            return;
        }
        st.ready.remove(&key);
        if st.pending.len() >= MAX_LOOKAHEAD_PENDING {
            st.pending.pop_front();
        }
        st.pending.push_back(LookaheadJob {
            key,
            path,
            start_seconds,
        });
        cv.notify_one();
    }

    fn take_ready(&self, key: &str, path: &Path) -> Option<PrewarmedStream> {
        let (lock, _) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if st.ready.get(key).is_some_and(|entry| entry.path == path) {
            st.ready.remove(key)
        } else {
            st.ready.remove(key);
            None
        }
    }

    fn clear_media(&self, media_prefix: &str) {
        let (lock, _) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.pending.retain(|j| !j.key.starts_with(media_prefix));
        st.ready.retain(|k, _| !k.starts_with(media_prefix));
    }

    fn clear_all(&self) {
        let (lock, _) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.pending.clear();
        st.ready.clear();
    }
}

impl Drop for LookaheadWorker {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.shared;
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.stop = true;
            st.pending.clear();
            st.ready.clear();
            cv.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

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
    decoders: RefCell<HashMap<String, Stream>>,
    max_decoders: usize,
    decoder_surface_cap: usize,
    retain_previous: bool,
    frame_cache: RefCell<Vec<CachedFrame>>,
    cache_bytes: Cell<usize>,
    max_cache_bytes: usize,
    cache_hits: Cell<usize>,
    prewarm_hits: Cell<usize>,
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
            decoders: RefCell::new(HashMap::new()),
            max_decoders: DEFAULT_MAX_DECODERS,
            decoder_surface_cap: DEFAULT_DECODER_SURFACE_CAP,
            retain_previous: true,
            frame_cache: RefCell::new(Vec::new()),
            cache_bytes: Cell::new(0),
            max_cache_bytes: DEFAULT_FRAME_CACHE_BYTES,
            cache_hits: Cell::new(0),
            prewarm_hits: Cell::new(0),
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

    fn close_stream(&self, mut stream: Stream) {
        self.retired_seeks
            .set(self.retired_seeks.get() + stream.forward.seeks());
        for held in [stream.held.take(), stream.before.take()]
            .into_iter()
            .flatten()
        {
            self.recycle_held(held);
        }
        drop(stream);
        self.importer.trim_decoder_memory();
    }

    fn recycle_held(&self, held: Held) {
        let Held { frame, texture, .. } = held;
        drop(frame);
        self.recycle_texture(texture);
    }

    fn evict_media_state(&self, media_id: &str) {
        let prefix = format!("{media_id}\u{0}");
        let shadow_prefix = format!("shadow:{media_id}:");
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
            if let Some(mut stream) = decoders.remove(&k) {
                self.retired_seeks
                    .set(self.retired_seeks.get() + stream.forward.seeks());
                for held in [stream.held.take(), stream.before.take()]
                    .into_iter()
                    .flatten()
                {
                    self.recycle_held(held);
                }
            }
        }
        let mut cache = self.frame_cache.borrow_mut();
        let mut i = 0;
        while i < cache.len() {
            if cache[i].media_id == media_id || cache[i].media_id.starts_with(&shadow_prefix) {
                let CachedFrame {
                    frame,
                    texture,
                    bytes,
                    ..
                } = cache.swap_remove(i);
                self.cache_bytes
                    .set(self.cache_bytes.get().saturating_sub(bytes));
                drop(frame);
                self.recycle_texture(texture);
            } else {
                i += 1;
            }
        }
    }

    pub fn with_max_decoders(mut self, max: usize) -> Self {
        self.max_decoders = max.max(1);
        self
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

    /// Decodes frames into pictures of `working` (`Float16` unless set).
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

    /// Whether the lookahead worker has finished opening the stream queued by `prewarm_upcoming` for this layer.
    pub fn prewarm_ready(&self, layer_id: &str, media_id: &str) -> bool {
        let key = format!("{media_id}\u{0}{layer_id}");
        self.lookahead.borrow().as_ref().is_some_and(|worker| {
            let state = worker.shared.0.lock().unwrap_or_else(|e| e.into_inner());
            state.ready.contains_key(&key)
        })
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
        let mut jobs = Vec::with_capacity(clips.len());
        {
            let decoders = self.decoders.borrow();
            let offline = self.offline.borrow();
            for (layer_id, media_id, start_seconds) in clips {
                if offline.contains(media_id) {
                    continue;
                }
                let key = format!("{media_id}\u{0}{layer_id}");
                if decoders.contains_key(&key) {
                    continue;
                }
                let Some(path) = self.resolved_path(media_id) else {
                    continue;
                };
                jobs.push((key, path, *start_seconds));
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
            e.media_id == media_id && seconds + 1e-4 >= e.from && seconds + 1e-4 < e.until
        })?;
        entry.last_used = tick;
        self.cache_hits.set(self.cache_hits.get() + 1);
        Some(entry.frame.clone())
    }

    fn cache_insert(
        &self,
        media_id: &str,
        from: f64,
        until: f64,
        frame: &VideoFrame,
        texture: &Rc<wgpu::Texture>,
    ) {
        if self.max_cache_bytes == 0 {
            return;
        }
        let bytes = (frame.size.0 as usize)
            .saturating_mul(frame.size.1 as usize)
            .saturating_mul(self.working.get().bytes_per_pixel() as usize);
        if bytes > self.max_cache_bytes {
            return;
        }
        let tick = self.next_tick();
        let mut cache = self.frame_cache.borrow_mut();
        let mut until = until.max(from + 2e-4);
        for existing in cache.iter_mut() {
            if existing.media_id != media_id || (existing.from - from).abs() < 1e-5 {
                continue;
            }
            if existing.from < from && existing.until > from {
                existing.until = from;
            } else if existing.from > from {
                until = until.min(existing.from);
            }
        }
        if let Some(existing) = cache
            .iter_mut()
            .find(|e| e.media_id == media_id && (e.from - from).abs() < 1e-5)
        {
            existing.until = until;
            existing.last_used = tick;
            return;
        }
        while self.cache_bytes.get() + bytes > self.max_cache_bytes {
            let victim = cache
                .iter()
                .enumerate()
                .filter(|(_, e)| !e.fresh)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(i, _)| i)
                .or_else(|| {
                    cache
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, e)| e.last_used)
                        .map(|(i, _)| i)
                });
            let Some(idx) = victim else {
                break;
            };
            let CachedFrame {
                frame,
                texture,
                bytes,
                ..
            } = cache.swap_remove(idx);
            self.cache_bytes
                .set(self.cache_bytes.get().saturating_sub(bytes));
            drop(frame);
            self.recycle_texture(texture);
        }
        cache.push(CachedFrame {
            media_id: media_id.to_string(),
            from,
            until,
            frame: frame.clone(),
            texture: texture.clone(),
            bytes,
            fresh: true,
            last_used: tick,
        });
        self.cache_bytes.set(self.cache_bytes.get() + bytes);
    }

    pub fn frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        layer: &str,
        media_id: &str,
        seconds: f64,
    ) -> Result<Option<VideoFrame>, String> {
        if let Some((picture, size)) = &self.offline_slate
            && self.offline.borrow().contains(media_id)
        {
            return Ok(Some(VideoFrame {
                picture: picture.clone(),
                size: *size,
                texture: None,
                offline: true,
                signal: Signal::Sdr,
            }));
        }
        let path = self.resolved_path(media_id);
        match self.frame_for_path(encoder, layer, media_id, path.as_deref(), seconds, true) {
            Ok(Some(frame)) => Ok(Some(frame)),
            Ok(None) => Ok(None),
            Err(err) => {
                if let Some((picture, size)) = &self.offline_slate {
                    self.offline.borrow_mut().insert(media_id.to_owned());
                    return Ok(Some(VideoFrame {
                        picture: picture.clone(),
                        size: *size,
                        texture: None,
                        offline: true,
                        signal: Signal::Sdr,
                    }));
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

    fn take_prewarmed(&self, key: &str, path: Option<&Path>) -> Option<PrewarmedStream> {
        let path = path?;
        let lookahead = self.lookahead.borrow();
        let worker = lookahead.as_ref()?;
        worker.take_ready(key, path)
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
            && let Some((picture, size)) = &self.offline_slate
            && self.offline.borrow().contains(cache_key)
        {
            return Ok(Some(VideoFrame {
                picture: picture.clone(),
                size: *size,
                texture: None,
                offline: true,
                signal: Signal::Sdr,
            }));
        }

        if let Some(cached) = self.cache_lookup(cache_key, seconds) {
            self.close_idle_decoders_on_hit();
            return Ok(Some(cached));
        }

        let tick = self.next_tick();
        let mut streams = self.decoders.borrow_mut();
        let key = format!("{cache_key}\u{0}{layer}");
        let mut initial_decoded: Option<Frame> = None;
        let mut prewarm_fallback: Option<Frame> = None;
        if !streams.contains_key(&key) {
            while streams.len() >= self.max_decoders {
                let Some(lru_key) = streams
                    .iter()
                    .min_by_key(|(_, s)| s.last_used)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                if let Some(evicted) = streams.remove(&lru_key) {
                    self.close_stream(evicted);
                }
            }
            if let Some(prewarmed) = self.take_prewarmed(&key, file) {
                self.prewarm_hits.set(self.prewarm_hits.get() + 1);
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
                streams.insert(
                    key.clone(),
                    Stream {
                        forward,
                        held: None,
                        before: None,
                        last_used: tick,
                    },
                );
            } else {
                let file_path =
                    file.ok_or_else(|| format!("the media `{cache_key}` has no file"))?;
                let backend = backend_for(self.importer)?;
                let (forward, shown) = open_at_with_surface_cap(
                    backend,
                    file_path,
                    self.policy,
                    seconds,
                    self.decoder_surface_cap,
                )
                .map_err(|e| format!("{}: {e}", file_path.display()))?;
                streams.insert(
                    key.clone(),
                    Stream {
                        forward,
                        held: None,
                        before: None,
                        last_used: tick,
                    },
                );
                let Some(frame) = shown else {
                    return Ok(None);
                };
                initial_decoded = Some(frame);
            }
        }

        let Some(stream) = streams.get_mut(&key) else {
            return Err(format!("the media `{cache_key}` stream was not inserted"));
        };
        stream.last_used = tick;

        let decoded =
            if let Some(frame) = initial_decoded {
                frame
            } else {
                if let (Some(b), Some(h)) = (&stream.before, &stream.held)
                    && seconds + 1e-4 >= b.from
                    && seconds + 1e-4 < h.from
                {
                    return Ok(Some(b.frame.clone()));
                }
                match stream
                    .forward
                    .advance(seconds)
                    .map_err(|e| format!("the media `{cache_key}` at {seconds} s: {e}"))?
                {
                    Advance::Nothing => return Ok(None),
                    Advance::Same => {
                        if let Some(h) = stream.held.as_ref() {
                            return Ok(Some(h.frame.clone()));
                        }
                        if let Some(fallback) = prewarm_fallback.take() {
                            fallback
                        } else {
                            stream.forward.forget();
                            match stream.forward.advance(seconds).map_err(|e| {
                                format!("the media `{cache_key}` at {seconds} s: {e}")
                            })? {
                                Advance::New(f) => f,
                                Advance::Nothing => return Ok(None),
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
        let next_pts = stream.forward.ahead_pts_seconds();
        let info = *decoded.info();
        let from = info.pts as f64 * info.time_base.as_f64();
        let signal = self.signal_of(info.color.transfer);
        let conversion = match signal {
            Signal::Sdr => (self.convert)(info.format, info.color),
            Signal::Pq | Signal::Hlg => {
                Conversion::source_codes(info.format, info.color).map_err(|e| e.to_string())
            }
        }
        .map_err(|e| format!("the media `{cache_key}`: {e}"))?;
        let lease = import(self.importer, self.device, self.queue, decoded)
            .map_err(|e| format!("the media `{cache_key}`: {e}"))?;
        let factor = self.preview_size.map_or(1, |p| {
            preview_reduction_factor((info.width, info.height), p)
        });
        let (mut out_w, mut out_h) = (info.width / factor, info.height / factor);
        let reused_for = |pool: &RefCell<Vec<wgpu::Texture>>, w: u32, h: u32| {
            let mut pool = pool.borrow_mut();
            pool.iter()
                .position(|t| t.width() == w && t.height() == h)
                .map(|i| pool.swap_remove(i))
        };
        let make_linear_texture = |w: u32, h: u32| {
            if w == info.width && h == info.height {
                YuvToLinear::output_texture(
                    self.device,
                    &info,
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
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
            }
        };
        let candidate = Rc::new(
            reused_for(&self.pool, out_w, out_h)
                .unwrap_or_else(|| make_linear_texture(out_w, out_h)),
        );
        let texture = if factor > 1 {
            if self
                .to_code
                .borrow()
                .encode_reduced(
                    self.device,
                    encoder,
                    &lease.planes,
                    &conversion,
                    &candidate,
                    factor,
                )
                .is_ok()
            {
                candidate
            } else {
                self.recycle_texture(candidate);
                out_w = info.width;
                out_h = info.height;
                let full = Rc::new(
                    reused_for(&self.pool, out_w, out_h)
                        .unwrap_or_else(|| make_linear_texture(out_w, out_h)),
                );
                self.to_code.borrow().encode(
                    self.device,
                    encoder,
                    &lease.planes,
                    &conversion,
                    &full,
                );
                full
            }
        } else {
            self.to_code.borrow().encode(
                self.device,
                encoder,
                &lease.planes,
                &conversion,
                &candidate,
            );
            candidate
        };
        self.pending.borrow_mut().push(lease);

        let picture = Picture::from_view(texture.create_view(&Default::default()))
            .with_stream_transfer(info.color.transfer);
        let frame = VideoFrame {
            picture: Rc::new(picture),
            size: (out_w, out_h),
            texture: Some(texture.clone()),
            offline: false,
            signal,
        };
        let until = match next_pts {
            Some(pts) if pts > from => pts,
            _ => from + 2e-4,
        };
        let replaced = stream.held.replace(Held {
            frame: frame.clone(),
            from,
            fresh: true,
            texture: texture.clone(),
        });
        let (keep, drop_prev, drop_before) = if self.retain_previous {
            match replaced {
                Some(old) if old.from < from => (Some(old), stream.before.take(), None),
                other => (stream.before.take(), other, None),
            }
        } else {
            (None, replaced, stream.before.take())
        };
        stream.before = keep;
        drop(streams);
        if let Some(old) = drop_prev {
            self.recycle_held(old);
        }
        if let Some(old) = drop_before {
            self.recycle_held(old);
        }
        self.cache_insert(cache_key, from, until, &frame, &texture);
        Ok(Some(frame))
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
            }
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
        self.close_idle_decoders();
    }

    pub fn abandon(&self) {
        if let Some(worker) = self.lookahead.borrow().as_ref() {
            worker.clear_all();
        }
        let mut pending = self.pending.borrow_mut();
        for stream in self.decoders.borrow_mut().values_mut() {
            if stream.held.as_ref().is_some_and(|h| h.fresh) {
                if let Some(held) = stream.held.take() {
                    let Held { frame, texture, .. } = held;
                    drop(frame);
                    if let Ok(unique) = Rc::try_unwrap(texture) {
                        self.returning.borrow_mut().push(unique);
                    }
                }
                stream.forward.forget();
                if let Some(b) = stream.before.take() {
                    let Held { frame, texture, .. } = b;
                    drop(frame);
                    if let Ok(unique) = Rc::try_unwrap(texture) {
                        self.returning.borrow_mut().push(unique);
                    }
                }
            }
        }
        {
            let mut cache = self.frame_cache.borrow_mut();
            let mut i = 0;
            while i < cache.len() {
                if cache[i].fresh {
                    let CachedFrame {
                        frame,
                        texture,
                        bytes,
                        ..
                    } = cache.swap_remove(i);
                    self.cache_bytes
                        .set(self.cache_bytes.get().saturating_sub(bytes));
                    drop(frame);
                    if let Ok(unique) = Rc::try_unwrap(texture) {
                        self.returning.borrow_mut().push(unique);
                    }
                } else {
                    i += 1;
                }
            }
        }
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
        for lease in pending.drain(..) {
            lease.retire(self.queue);
        }
        self.decoders.borrow_mut().clear();
        self.frame_cache.borrow_mut().clear();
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

        videos.cache_insert("m", 0.0167, 0.0500, &frame_b, &tex_b);
        videos.cache_insert("m", 0.0, 0.0333, &frame_a, &tex_a);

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

        videos.cache_insert("m", 0.0167, 0.0800, &frame_b, &tex_b);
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
        videos.cache_insert("other", 0.0, 0.033, &frame_evict, &tex_evict);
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

    #[test]
    fn preview_reduction_factor_scales_4k_for_preview_and_preserves_full() {
        assert_eq!(preview_reduction_factor((3840, 2880), (270, 480)), 4);
        assert_eq!(preview_reduction_factor((3840, 2880), (540, 960)), 2);
        assert_eq!(preview_reduction_factor((3840, 2880), (1080, 1920)), 1);
        assert_eq!(preview_reduction_factor((3840, 2160), (960, 540)), 4);
        assert_eq!(preview_reduction_factor((1920, 1080), (1920, 1080)), 1);
    }

    #[test]
    fn idle_close_drops_a_finished_clips_decoder() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let videos = Videos::new(
            &gpu.device,
            &gpu.queue,
            &importer,
            HashMap::from([("m".into(), clip)]),
        )
        .with_idle_close(2)
        .with_frame_cache_bytes(0);

        let draw = |layers: &[&str], frame: usize| {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            for layer in layers {
                let f = videos
                    .frame(&mut enc, layer, "m", frame as f64 / 30.0)
                    .expect("frame")
                    .expect("some frame");
                drop(f);
            }
            gpu.queue.submit([enc.finish()]);
            videos.retire(&gpu.queue);
            videos.open_decoder_count()
        };
        assert_eq!(draw(&["a", "b"], 0), 2);
        assert_eq!(draw(&["a", "b"], 1), 2);
        assert_eq!(draw(&["b"], 2), 2);
        assert_eq!(draw(&["b"], 3), 1);
        assert_eq!(draw(&["b"], 4), 1);
    }

    #[test]
    fn lookahead_prewarms_upcoming_clips_on_one_device() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let videos = Videos::new(
            &gpu.device,
            &gpu.queue,
            &importer,
            HashMap::from([("m_next".into(), clip)]),
        )
        .with_lookahead(true)
        .with_frame_cache_bytes(0);

        let layers = ["layer-a", "layer-b"];
        let upcoming: Vec<_> = layers
            .iter()
            .map(|l| (l.to_string(), "m_next".to_string(), 0.5))
            .collect();
        videos.prewarm_upcoming(&upcoming);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            let ready = videos.lookahead.borrow().as_ref().is_some_and(|w| {
                let st = w.shared.0.lock().unwrap();
                layers
                    .iter()
                    .all(|l| st.ready.contains_key(&format!("m_next\u{0}{l}")))
            });
            if ready {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        for layer in layers.iter().chain(["layer-c"].iter()) {
            let f = videos
                .frame(&mut enc, layer, "m_next", 0.5)
                .expect("frame")
                .expect("some frame");
            drop(f);
        }
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        assert_eq!(videos.prewarm_hits(), 2);
        assert_eq!(videos.open_decoder_count(), 3);
    }

    #[test]
    fn cache_hits_close_idle_decoders_after_idle_window() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let videos = Videos::new(
            &gpu.device,
            &gpu.queue,
            &importer,
            HashMap::from([("m".into(), clip)]),
        )
        .with_idle_close(1)
        .with_frame_cache_bytes(1024 * 1024);

        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert!(
            videos
                .frame(&mut enc, "layer-1", "m", 0.0)
                .expect("decode")
                .is_some()
        );
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);
        assert_eq!(videos.open_decoder_count(), 1);

        // Serve subsequent frames purely from frame_cache without calling retire().
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert!(
            videos
                .frame(&mut enc, "layer-1", "m", 0.0)
                .expect("cache hit 1")
                .is_some()
        );
        videos.retire(&gpu.queue);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert!(
            videos
                .frame(&mut enc, "layer-1", "m", 0.0)
                .expect("cache hit 2")
                .is_some()
        );
        assert_eq!(videos.cache_hits(), 2);
        assert_eq!(videos.open_decoder_count(), 0);
        drop(enc);
    }
}
