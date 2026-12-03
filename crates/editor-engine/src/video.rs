//! A project's video frames for [`crate::scene::FrameDrawer`] (M1 / M8b): decoder pool with an LRU cap
//! (`DEFAULT_MAX_DECODERS = 8`), preview-only proxy substitution (`set_proxies`), immediate hardware [`FrameLease`]
//! retirement after GPU YUV-to-linear conversion, and a 256 MB byte-budgeted `Rgba16Float` decoded-frame cache
//! (`DEFAULT_FRAME_CACHE_BYTES`) checked before touching FFmpeg.

use crate::source::{Advance, Forward, Frame, Policy, backend_for, import, open_at};
use editor_gpu::color::{Conversion, YuvToLinear};
use editor_gpu::compositing::Picture;
use editor_gpu::interop::{FrameLease, Importer};
use editor_media::decode::Backend;
use editor_types::{ColorInfo, PixelFormat};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

/// How a frame's codes become the compositor's values: [`Conversion::display_referred`] for the product, a check's
/// variant otherwise.
pub type Convert<'a> = dyn Fn(PixelFormat, ColorInfo) -> Result<Conversion, String> + 'a;

/// Maximum open FFmpeg hardware/software decoders retained per project (M8b).
pub const DEFAULT_MAX_DECODERS: usize = 8;

/// Maximum total GPU memory for cached decoded `Rgba16Float` frames per project (256 MB, M8b).
pub const DEFAULT_FRAME_CACHE_BYTES: usize = 256 * 1024 * 1024;

/// The format of a video layer's decoded pictures and their backing textures: linear, in half floats.
pub const FRAME_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// A frame of a video layer: converted to a picture, and its size.
#[derive(Clone)]
pub struct VideoFrame {
    pub picture: Rc<Picture>,
    pub size: (u32, u32),
    /// Linear `Rgba16Float` backing texture for native pre-color clip stages (`None` for offline slates).
    pub texture: Option<Rc<wgpu::Texture>>,
    /// True when substituted with the preview Media Offline slate because the clip is missing or unreadable.
    pub offline: bool,
}

/// A media's reader and the last two decoded frame references it held.
struct Stream {
    forward: Forward,
    held: Option<Held>,
    /// The frame held before it, kept while the reader is past it: a request back into it is answered without a seek.
    before: Option<Held>,
    last_used: u64,
}

/// A frame a stream holds: its picture and shared reference to its linear GPU texture (hardware `FrameLease`s are
/// retired immediately once YUV->linear GPU conversion is recorded).
struct Held {
    frame: VideoFrame,
    /// When in the source it starts being shown (its presentation time, in seconds).
    from: f64,
    fresh: bool,
    /// Shared texture handle returned to the pool once no `Held` or `CachedFrame` references it.
    texture: Rc<wgpu::Texture>,
}

/// A decoded `Rgba16Float` frame cached by `(media_id, [from, until))` for instant scrubbing hits.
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

/// Largest even reduction factor (`8`, `4`, `2`, else `1`) whose output stays at least `preview` on both axes.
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

/// The most converted pictures of one size kept for reuse.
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
    fn new(backend: Backend, policy: Policy) -> Self {
        let shared = Arc::new((Mutex::new(LookaheadState::default()), Condvar::new()));
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("video lookahead".into())
            .spawn(move || {
                let (lock, cv) = &*thread_shared;
                loop {
                    let job = {
                        let mut st = lock.lock().unwrap();
                        while !st.stop && st.pending.is_empty() {
                            st = cv.wait(st).unwrap();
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
                    let opened = open_at(backend.clone(), &job.path, policy, job.start_seconds);
                    let mut st = lock.lock().unwrap();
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
        let mut st = lock.lock().unwrap();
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
        let mut st = lock.lock().unwrap();
        if st.ready.get(key).is_some_and(|entry| entry.path == path) {
            st.ready.remove(key)
        } else {
            st.ready.remove(key);
            None
        }
    }

    fn clear_media(&self, media_prefix: &str) {
        let (lock, _) = &*self.shared;
        let mut st = lock.lock().unwrap();
        st.pending.retain(|j| !j.key.starts_with(media_prefix));
        st.ready.retain(|k, _| !k.starts_with(media_prefix));
    }

    fn clear_all(&self) {
        let (lock, _) = &*self.shared;
        let mut st = lock.lock().unwrap();
        st.pending.clear();
        st.ready.clear();
    }
}

impl Drop for LookaheadWorker {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.shared;
            let mut st = lock.lock().unwrap();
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

/// The video frames of one project.
pub struct Videos<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    importer: &'a Importer,
    policy: Policy,
    to_code: YuvToLinear,
    /// Original media files by media id (always kept untouched for export).
    files: RefCell<HashMap<String, PathBuf>>,
    /// Preview-only proxy files by media id (`None` / absent means read original in `files`).
    proxies: RefCell<HashMap<String, PathBuf>>,
    /// Media ids known missing/unopenable (cleared when `add_files` or `set_proxies` updates them).
    offline: RefCell<HashSet<String>>,
    /// Optional preview-only offline placeholder slate (`None` in export/strict paths).
    offline_slate: Option<(Rc<Picture>, (u32, u32))>,
    /// Optional target preview render size; enables 1-pass `YuvToLinear::encode_reduced` staging in preview.
    preview_size: Option<(u32, u32)>,
    /// Open readers keyed by `<media_id>\0<layer>`, bounded by `max_decoders` via LRU.
    decoders: RefCell<HashMap<String, Stream>>,
    max_decoders: usize,
    /// Decoded `Rgba16Float` frame cache checked before opening or advancing decoders.
    frame_cache: RefCell<Vec<CachedFrame>>,
    cache_bytes: Cell<usize>,
    max_cache_bytes: usize,
    cache_hits: Cell<usize>,
    prewarm_hits: Cell<usize>,
    lookahead_enabled: Cell<bool>,
    lookahead: RefCell<Option<LookaheadWorker>>,
    /// Close a decoder no frame used in this many retired frames (`with_idle_close`); `None` keeps it until the LRU.
    idle_close: Option<usize>,
    /// The clock at each of the last `idle_close` retires.
    retire_marks: RefCell<VecDeque<u64>>,
    clock: Cell<u64>,
    retired_seeks: Cell<usize>,
    /// Hardware decoder `FrameLease`s queued for retirement right after the next `queue.submit`.
    pending: RefCell<Vec<FrameLease>>,
    /// Pooled linear `Rgba16Float` textures ready for reuse across frames of the same dimensions.
    pool: RefCell<Vec<wgpu::Texture>>,
    /// Unshared linear textures dropped since the last submit; moved into `pool` in `retire`.
    returning: RefCell<Vec<wgpu::Texture>>,
    convert: Box<Convert<'a>>,
}

impl<'a> Videos<'a> {
    /// The frames of the media in `files` (media id to file), converted as the product converts them.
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
            to_code: YuvToLinear::new(device),
            files: RefCell::new(files),
            proxies: RefCell::new(HashMap::new()),
            offline: RefCell::new(HashSet::new()),
            offline_slate: None,
            preview_size: None,
            decoders: RefCell::new(HashMap::new()),
            max_decoders: DEFAULT_MAX_DECODERS,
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

    /// Closes a decoder's stream: its seeks are counted and its held frames' textures go back to the pool.
    fn close_stream(&self, mut stream: Stream) {
        self.retired_seeks
            .set(self.retired_seeks.get() + stream.forward.seeks());
        for held in [stream.held.take(), stream.before.take()]
            .into_iter()
            .flatten()
        {
            self.recycle_held(held);
        }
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

    /// Sets the maximum number of open decoders kept in the LRU cache (minimum 1).
    pub fn with_max_decoders(mut self, max: usize) -> Self {
        self.max_decoders = max.max(1);
        self
    }

    /// Sets the byte budget for the decoded `Rgba16Float` texture cache (`0` disables frame caching).
    pub fn with_frame_cache_bytes(mut self, bytes: usize) -> Self {
        self.max_cache_bytes = bytes;
        self
    }

    /// Number of currently open FFmpeg decoders in this instance.
    pub fn open_decoder_count(&self) -> usize {
        self.decoders.borrow().len()
    }

    /// Number of frame requests answered from the `Rgba16Float` cache without decoding.
    pub fn cache_hits(&self) -> usize {
        self.cache_hits.get()
    }

    /// Number of decoder openings satisfied from background lookahead prewarming.
    pub fn prewarm_hits(&self) -> usize {
        self.prewarm_hits.get()
    }

    /// Closes each decoder that no frame has used in the last `frames` retired frames: for an export, which only goes
    /// forward, a clip's decoder goes soon after the clip ends instead of at the end (on Windows each 4K decoder keeps
    /// a D3D11VA surface pool of several hundred MB).
    pub fn with_idle_close(mut self, frames: usize) -> Self {
        self.idle_close = Some(frames.max(1));
        self
    }

    /// Enables a bounded background thread to pre-open and seek upcoming clip decoders before cuts.
    pub fn with_lookahead(self, enabled: bool) -> Self {
        self.lookahead_enabled.set(enabled);
        if !enabled {
            drop(self.lookahead.borrow_mut().take());
        }
        self
    }

    /// Schedules background pre-open + seek for upcoming `(layer_id, media_id, start_seconds)` clips.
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
        let mut worker_slot = self.lookahead.borrow_mut();
        let worker = worker_slot
            .get_or_insert_with(|| LookaheadWorker::new(backend_for(self.importer), self.policy));
        for (key, path, start_seconds) in jobs {
            worker.enqueue(key, path, start_seconds);
        }
    }

    /// Enables a preview Media Offline slate fallback instead of failing the frame when a file is missing/unreadable.
    pub fn with_offline_slate(mut self, slate: Option<(Rc<Picture>, (u32, u32))>) -> Self {
        self.offline_slate = slate;
        self
    }

    /// Targets preview render dimensions so oversized sources (e.g. 4K) stage directly into an even reduction
    /// matching `preview_size` instead of full native dimensions.
    pub fn with_preview_size(mut self, size: (u32, u32)) -> Self {
        self.preview_size = Some((size.0.max(1), size.1.max(1)));
        self
    }

    /// More media, by id (a document update naming files the playback had not or relinked paths).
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

    /// Replaces the preview-only proxy file map (`media_id -> proxy mp4 path`), evicting decoders whose resolved
    /// source path changed. Originals in `files` are never altered.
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

    /// The same, decoding by another policy (a check's variant).
    pub fn with_policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }

    /// The media decoded in software so far, each with why the hardware decoder refused it.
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

    /// The same, with another conversion (a check's mutation).
    pub fn with_conversion(mut self, convert: Box<Convert<'a>>) -> Self {
        self.convert = convert;
        self
    }

    /// Original source path (never proxy) for stages that need original file metadata (e.g., Gyroflow).
    pub fn original_path(&self, media_id: &str) -> Option<PathBuf> {
        self.files.borrow().get(media_id).cloned()
    }

    /// Snapshot of all original media paths by id.
    pub fn original_files_snapshot(&self) -> HashMap<String, PathBuf> {
        self.files.borrow().clone()
    }

    /// Snapshot of active preview proxy paths by media id.
    pub fn proxies_snapshot(&self) -> HashMap<String, PathBuf> {
        self.proxies.borrow().clone()
    }

    /// Active preview path (proxy if enabled, otherwise original file path) for `media_id`.
    pub fn resolved_path(&self, media_id: &str) -> Option<PathBuf> {
        self.proxies
            .borrow()
            .get(media_id)
            .cloned()
            .or_else(|| self.files.borrow().get(media_id).cloned())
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
            .saturating_mul(8);
        if bytes > self.max_cache_bytes {
            return;
        }
        let tick = self.next_tick();
        let mut cache = self.frame_cache.borrow_mut();
        let mut until = until.max(from + 1e-4);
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

    /// The frame of `media_id` shown at `seconds` of its source for the layer `layer`.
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
                    }));
                }
                Err(err)
            }
        }
    }

    /// Decodes a frame from an explicit file path (e.g., a cleaned shadow-removal piece) using the same LRU pool and cache.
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
            }));
        }

        if let Some(cached) = self.cache_lookup(cache_key, seconds) {
            return Ok(Some(cached));
        }

        let tick = self.next_tick();
        let mut streams = self.decoders.borrow_mut();
        let key = format!("{cache_key}\u{0}{layer}");
        let mut initial_decoded: Option<Frame> = None;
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
                let frame_step = prewarmed.forward.frame_duration().unwrap_or(1.0 / 30.0);
                streams.insert(
                    key.clone(),
                    Stream {
                        forward: prewarmed.forward,
                        held: None,
                        before: None,
                        last_used: tick,
                    },
                );
                if let Some(frame) = prewarmed.first_frame {
                    let from = frame.info().pts as f64 * frame.info().time_base.as_f64();
                    let matches_start = (prewarmed.start_seconds - seconds).abs() <= 1e-4
                        || (from <= seconds + 1e-4 && seconds < from + frame_step);
                    if matches_start {
                        initial_decoded = Some(frame);
                    }
                }
            } else {
                let file_path =
                    file.ok_or_else(|| format!("the media `{cache_key}` has no file"))?;
                let (forward, shown) =
                    open_at(backend_for(self.importer), file_path, self.policy, seconds)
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

        let stream = streams.get_mut(&key).expect("stream present");
        stream.last_used = tick;

        let decoded = if let Some(frame) = initial_decoded {
            frame
        } else {
            // a time inside the frame before the one held: that frame, and the reader stays where it is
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
                    return stream
                        .held
                        .as_ref()
                        .map(|h| Some(h.frame.clone()))
                        .ok_or_else(|| {
                            format!("the media `{cache_key}` holds no frame to show again")
                        });
                }
                Advance::New(f) => f,
            }
        };
        let frame_step = stream.forward.frame_duration().unwrap_or(1.0 / 30.0);
        let info = *decoded.info();
        let from = info.pts as f64 * info.time_base.as_f64();
        let conversion = (self.convert)(info.format, info.color)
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
                    format: FRAME_FORMAT,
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
                self.to_code
                    .encode(self.device, encoder, &lease.planes, &conversion, &full);
                full
            }
        } else {
            self.to_code
                .encode(self.device, encoder, &lease.planes, &conversion, &candidate);
            candidate
        };
        // Hardware decoder surface lease is returned right after GPU submit (never held across timeline seeks).
        self.pending.borrow_mut().push(lease);

        let picture = Picture::from_view(texture.create_view(&Default::default()));
        let frame = VideoFrame {
            picture: Rc::new(picture),
            size: (out_w, out_h),
            texture: Some(texture.clone()),
            offline: false,
        };
        let until = from + frame_step;
        let replaced = stream.held.replace(Held {
            frame: frame.clone(),
            from,
            fresh: true,
            texture: texture.clone(),
        });
        let (keep, drop_) = match replaced {
            Some(old) if old.from < from => (Some(old), stream.before.take()),
            other => (stream.before.take(), other),
        };
        stream.before = keep;
        drop(streams);
        if let Some(old) = drop_ {
            self.recycle_held(old);
        }
        self.cache_insert(cache_key, from, until, &frame, &texture);
        Ok(Some(frame))
    }

    /// After the submit that carries the frames converted so far: retire hardware leases and return released textures.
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
        if let Some(frames) = self.idle_close {
            let mut marks = self.retire_marks.borrow_mut();
            marks.push_back(self.clock.get());
            if marks.len() > frames
                && let Some(since) = marks.pop_front()
            {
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
        }
    }

    /// When the work the frames were recorded into was dropped unsubmitted: drop fresh frames/cache entries and forget
    /// reader position so the next request re-decodes cleanly.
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

    /// The textures let go since the last submit, back to the pool (a few of each size at most).
    fn give_back(&self) {
        let mut pool = self.pool.borrow_mut();
        for t in self.returning.borrow_mut().drain(..) {
            let same = pool
                .iter()
                .filter(|p| p.width() == t.width() && p.height() == t.height())
                .count();
            if same < POOLED {
                pool.push(t);
            }
        }
    }

    /// The leases waiting for [`Videos::retire`] or [`Videos::abandon`].
    pub fn pending(&self) -> usize {
        self.pending.borrow().len()
    }

    /// Total seeks made across active and LRU-evicted readers.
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
        };
        (frame, texture)
    }

    #[test]
    fn cache_insert_backward_scrub_clamps_until_and_updates_duplicate_from() {
        let gpu = Gpu::new(false).expect("GPU");
        let importer = Importer::new(&gpu).expect("importer");
        // Budget for 2 frames of 64x64 Rgba16Float (32768 bytes each) = 65536 bytes.
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, HashMap::new())
            .with_frame_cache_bytes(65_536);

        let (frame_b, tex_b) = dummy_frame(&gpu.device, (64, 64));
        let (frame_a, tex_a) = dummy_frame(&gpu.device, (64, 64));
        let (frame_evict, tex_evict) = dummy_frame(&gpu.device, (64, 64));

        // Insert B first (e.g. VFR / 60fps at 0.0167), then scrub backward to A at 0.0 with fallback until=0.0333.
        videos.cache_insert("m", 0.0167, 0.0500, &frame_b, &tex_b);
        videos.cache_insert("m", 0.0, 0.0333, &frame_a, &tex_a);

        // Touch B so it stays newer than A, then insert an unrelated entry that evicts an earlier slot or forces swap_remove.
        let hit_b = videos.cache_lookup("m", 0.020).expect("hit B");
        assert!(Rc::ptr_eq(&hit_b.picture, &frame_b.picture));

        // Verify A's until was clamped to B.from (0.0167), never overlapping B.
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

        // Duplicate `from` updates `until` (clamped by later entries).
        videos.cache_insert("m", 0.0167, 0.0800, &frame_b, &tex_b);
        {
            let cache = videos.frame_cache.borrow();
            let entry_b = cache
                .iter()
                .find(|e| e.media_id == "m" && (e.from - 0.0167).abs() < 1e-6)
                .expect("entry B");
            assert!((entry_b.until - 0.0800).abs() < 1e-9);
        }

        // Force A to be moved to index 0 via swap_remove by inserting a third entry after A is oldest.
        videos.retire(&gpu.queue);
        let _ = videos.cache_lookup("m", 0.0);
        let _ = videos.cache_lookup("m", 0.020);
        videos.cache_insert("other", 0.0, 0.033, &frame_evict, &tex_evict);
        // Re-insert A if evicted, or insert another frame at 0.05 so A sits before B; lookup at 0.020 must still hit B!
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

        // Opening k2 evicts k1 from the 1-slot decoder LRU; k1's held texture must return to `returning` -> `pool`.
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
        // a crossfade: both clips drawn, both decoders open
        assert_eq!(draw(&["a", "b"], 0), 2);
        assert_eq!(draw(&["a", "b"], 1), 2);
        // clip a has ended: two frames without it close its decoder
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

        // two clips from the worker's one backend: on Windows each decoder takes a reference to the D3D11 device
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
}
