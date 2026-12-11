//! Bounded decoded-GOP cache at viewer render resolution, with background prefetch of the previous GOP.
//!
//! A media viewer shows a single video file at `render_size` (for example 1280x720 in the Source Monitor or
//! 640x360 in each 2-up trim monitor). Stepping backward across long-GOP 4K footage without a GOP cache
//! re-decodes from the GOP's keyframe on every backward frame (`O(GOP^2)`). This module keeps decoded frames
//! at viewer render size inside `MemoryBudget` so backward stepping hits cached GOP frames in O(1), and
//! prefetches the previous GOP on a background thread once backward stepping crosses the first half of the
//! current cached GOP.

use crate::playback::Running;
use crate::player::PICTURE;
use crate::source::{Decoder, Frame, Policy, backend_for, import};
use crate::video::preview_reduction_factor;
use editor_gpu::color::{Conversion, YuvToLinear};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::viewport::{Blit, Presentation};
use editor_gpu::working::{self, WorkingFormat};
use editor_media::decode::{SoftwareDecoder, VideoDecoder};
use editor_types::compose::LayerPlacement;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

const PTS_TOLERANCE: f64 = 1e-4;
/// Maximum distance (in frames) below an in-flight prefetch target for which the foreground producer waits
/// on the background prefetch instead of starting a redundant decode.
const IN_FLIGHT_WAIT_SPAN: usize = 240;
/// Maximum GPU frame-conversion submissions kept in flight simultaneously during a GOP decode,
/// bounding transient GPU memory and decoder surface pressure.
const MAX_IN_FLIGHT_SUBMISSIONS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewerGopStats {
    pub hits: usize,
    pub misses: usize,
    pub decoded_frames: usize,
    pub prefetched_gops: usize,
    pub cached_frames: usize,
    pub cached_bytes: usize,
}

#[derive(Clone)]
struct CachedFrame {
    texture: Arc<wgpu::Texture>,
    gop_start: usize,
    gop_end: usize,
    bytes: usize,
    last_used: u64,
}

#[derive(Clone)]
pub(crate) struct GopCacheConfig {
    pub path: PathBuf,
    pub fps: f64,
    pub total_frames: usize,
    pub render_size: (u32, u32),
    pub cache_format: wgpu::TextureFormat,
    pub max_bytes: usize,
    pub surface_cap: usize,
}

impl GopCacheConfig {
    fn bytes_per_frame(&self) -> usize {
        let bpp: usize = match self.cache_format {
            wgpu::TextureFormat::Rgba16Float => 8,
            _ => 4,
        };
        (self.render_size.0 as usize)
            .saturating_mul(self.render_size.1 as usize)
            .saturating_mul(bpp)
    }

    pub(crate) fn cache_format_for(presenter_format: wgpu::TextureFormat) -> wgpu::TextureFormat {
        if presenter_format == wgpu::TextureFormat::Rgba16Float {
            wgpu::TextureFormat::Rgba16Float
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        }
    }
}

pub(crate) struct CacheState {
    frames: HashMap<usize, CachedFrame>,
    bytes: usize,
    max_bytes: usize,
    clock: u64,
    hits: usize,
    misses: usize,
    decoded_frames: usize,
    prefetched_gops: usize,
    stop: bool,
    prefetch_target: Option<usize>,
    in_flight_target: Option<usize>,
    current_frame: Option<usize>,
    scanning_backward: bool,
}

impl CacheState {
    fn new(max_bytes: usize) -> Self {
        Self {
            frames: HashMap::new(),
            bytes: 0,
            max_bytes,
            clock: 0,
            hits: 0,
            misses: 0,
            decoded_frames: 0,
            prefetched_gops: 0,
            stop: false,
            prefetch_target: None,
            in_flight_target: None,
            current_frame: None,
            scanning_backward: false,
        }
    }

    fn set_cursor(&mut self, frame: usize, backward: bool) {
        self.current_frame = Some(frame);
        self.scanning_backward = backward;
    }

    fn pick_victim(&self, gop_start: usize, gop_end: usize, is_prefetch: bool) -> Option<usize> {
        if self.scanning_backward
            && let Some(cur) = self.current_frame
        {
            // 1. Evict already-passed frames strictly above the current cursor first (furthest first).
            if let Some((&k, _)) = self
                .frames
                .iter()
                .filter(|(k, _)| **k > cur && (**k < gop_start || **k >= gop_end))
                .max_by_key(|(k, _)| **k)
            {
                return Some(k);
            }
            // 2. Evict frames strictly older than the GOP being inserted (furthest below gop_start).
            if let Some((&k, _)) = self
                .frames
                .iter()
                .filter(|(k, _)| **k < gop_start)
                .min_by_key(|(k, _)| **k)
            {
                return Some(k);
            }
            if is_prefetch {
                // 3a. Background prefetch of an earlier GOP must never evict upcoming frames of
                //     the active GOP (`gop_end..=cur`). Evict the earliest frame inside the
                //     prefetch GOP first so the tail right below the active GOP stays resident.
                return self
                    .frames
                    .iter()
                    .filter(|(k, _)| **k >= gop_start && **k < gop_end)
                    .min_by_key(|(k, _)| **k)
                    .map(|(&k, _)| k);
            }
            // 3b. Foreground backward GOP decode: evict any remaining frame outside this GOP,
            //     then the earliest frame inside this GOP (furthest from `cur`).
            if let Some((&k, _)) = self
                .frames
                .iter()
                .filter(|(k, _)| **k < gop_start || **k >= gop_end)
                .min_by_key(|(_, e)| e.last_used)
            {
                return Some(k);
            }
            return self.frames.iter().min_by_key(|(k, _)| **k).map(|(&k, _)| k);
        }

        if let Some(cur) = self.current_frame
            && let Some((&k, _)) = self
                .frames
                .iter()
                .filter(|(k, _)| **k < cur && (**k < gop_start || **k >= gop_end))
                .min_by_key(|(k, _)| **k)
        {
            return Some(k);
        }
        self.frames
            .iter()
            .filter(|(k, _)| **k < gop_start || **k >= gop_end)
            .min_by_key(|(_, e)| e.last_used)
            .map(|(&k, _)| k)
            .or_else(|| {
                self.frames
                    .iter()
                    .min_by_key(|(_, e)| e.last_used)
                    .map(|(&k, _)| k)
            })
    }

    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    pub(crate) fn stats(&self) -> ViewerGopStats {
        ViewerGopStats {
            hits: self.hits,
            misses: self.misses,
            decoded_frames: self.decoded_frames,
            prefetched_gops: self.prefetched_gops,
            cached_frames: self.frames.len(),
            cached_bytes: self.bytes,
        }
    }

    fn insert_frame(
        &mut self,
        n: usize,
        texture: Arc<wgpu::Texture>,
        gop_start: usize,
        gop_end: usize,
        bytes: usize,
        is_prefetch: bool,
    ) {
        if self.max_bytes == 0 || bytes > self.max_bytes {
            return;
        }
        let tick = self.next_tick();
        if let Some(existing) = self.frames.remove(&n) {
            self.bytes = self.bytes.saturating_sub(existing.bytes);
        }
        while self.bytes + bytes > self.max_bytes {
            let Some(key) = self.pick_victim(gop_start, gop_end, is_prefetch) else {
                // No safe victim (e.g. budget is held entirely by upcoming active-GOP frames
                // during background prefetch): preserve upcoming frames instead of thrashing.
                return;
            };
            if let Some(removed) = self.frames.remove(&key) {
                self.bytes = self.bytes.saturating_sub(removed.bytes);
            }
        }
        self.frames.insert(
            n,
            CachedFrame {
                texture,
                gop_start,
                gop_end,
                bytes,
                last_used: tick,
            },
        );
        self.bytes += bytes;
    }

    fn clear_frames(&mut self) {
        self.frames.clear();
        self.bytes = 0;
    }
}

pub(crate) type SharedGopState = Arc<(Mutex<CacheState>, Condvar)>;

pub(crate) fn new_shared_state(max_bytes: usize) -> SharedGopState {
    Arc::new((Mutex::new(CacheState::new(max_bytes)), Condvar::new()))
}

pub(crate) fn stats_of(shared: &SharedGopState) -> ViewerGopStats {
    shared.0.lock().unwrap_or_else(|e| e.into_inner()).stats()
}

struct RenderScratch {
    linear: Option<(wgpu::Texture, (u32, u32))>,
    still: wgpu::Texture,
}

impl RenderScratch {
    fn new(device: &wgpu::Device, render_size: (u32, u32)) -> Self {
        let still = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("viewer gop still"),
            size: wgpu::Extent3d {
                width: render_size.0.max(1),
                height: render_size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PICTURE,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        Self {
            linear: None,
            still,
        }
    }

    fn linear_texture(&mut self, device: &wgpu::Device, size: (u32, u32)) -> &wgpu::Texture {
        let needs_new = self
            .linear
            .as_ref()
            .is_none_or(|(_, existing)| *existing != size);
        if needs_new {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("viewer gop linear"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: working::texture_format(WorkingFormat::Float16),
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            self.linear = Some((tex, size));
        }
        // SAFETY of fallback: we just populated `self.linear` whenever it was `None`.
        match self.linear.as_ref() {
            Some((tex, _)) => tex,
            None => &self.still,
        }
    }
}

/// Converts one decoded video frame into a render-size cached texture using the exact same
/// `YuvToLinear -> Compositor -> Blit` shader sequence as `ProjectMaker`, retiring its hardware
/// `FrameLease` immediately so the decoder surface pool is never exhausted.
#[allow(clippy::too_many_arguments)]
fn render_decoded_frame(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    importer: &Importer,
    to_code: &YuvToLinear,
    compositor: &Compositor,
    blit: &mut Blit,
    scratch: &mut RenderScratch,
    decoded: Frame,
    render_size: (u32, u32),
    cache_format: wgpu::TextureFormat,
) -> Result<(Arc<wgpu::Texture>, wgpu::SubmissionIndex), String> {
    let info = *decoded.info();
    let conversion =
        Conversion::display_referred(info.format, info.color).map_err(|e| e.to_string())?;
    let lease = import(importer, device, queue, decoded)?;
    let factor = preview_reduction_factor((info.width, info.height), render_size);
    let (mut out_w, mut out_h) = (info.width / factor, info.height / factor);
    let mut encoder = device.create_command_encoder(&Default::default());
    if factor > 1 {
        let linear = scratch.linear_texture(device, (out_w, out_h));
        if to_code
            .encode_reduced(
                device,
                &mut encoder,
                &lease.planes,
                &conversion,
                linear,
                factor,
            )
            .is_err()
        {
            out_w = info.width;
            out_h = info.height;
            let full = scratch.linear_texture(device, (out_w, out_h));
            to_code.encode(device, &mut encoder, &lease.planes, &conversion, full);
        }
    } else {
        let linear = scratch.linear_texture(device, (out_w, out_h));
        to_code.encode(device, &mut encoder, &lease.planes, &conversion, linear);
    }
    let linear_view = scratch
        .linear_texture(device, (out_w, out_h))
        .create_view(&Default::default());
    let picture = Picture::from_view(linear_view).with_stream_transfer(info.color.transfer);
    let (rw, rh) = (render_size.0 as f32, render_size.1 as f32);
    let placement = LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, rw, rh],
        viewport: [0.0, 0.0, rw, rh],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    };
    compositor.encode(
        device,
        &mut encoder,
        &scratch.still,
        [0, 0, 0],
        &[(placement, &picture)],
    );
    let cached = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("viewer gop frame"),
        size: wgpu::Extent3d {
            width: render_size.0.max(1),
            height: render_size.1.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: cache_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    blit.encode(
        device,
        &mut encoder,
        &scratch.still,
        &cached,
        Presentation::Sdr,
    )
    .map_err(|e| e.to_string())?;
    let submission = queue.submit([encoder.finish()]);
    lease.retire(queue);
    Ok((Arc::new(cached), submission))
}

fn open_decoder(importer: &Importer, path: &Path, surface_cap: usize) -> Result<Decoder, String> {
    let open_sw = |refusal: String| -> Result<Decoder, String> {
        let decoder = SoftwareDecoder::open(path).map_err(|e| {
            format!("{refusal}; the software decoder could not open it either: {e}")
        })?;
        Ok(Decoder::Software { decoder, refusal })
    };
    let backend = match backend_for(importer) {
        Ok(b) => b,
        Err(e) => return open_sw(e),
    };
    match VideoDecoder::open_with_surface_cap(path, backend, surface_cap) {
        Ok(d) => Ok(Decoder::Hardware(d)),
        Err(e) => open_sw(format!("the hardware decoder refused the stream ({e})")),
    }
}

fn decode_gop_with_decoder(
    decoder: &mut Decoder,
    path: &Path,
    seconds: f64,
    should_stop: impl Fn() -> bool,
    mut on_event: impl FnMut(Option<Frame>) -> Result<(), String>,
) -> Result<(Option<f64>, bool), String> {
    if should_stop() {
        return Err("viewer GOP cache stopped".into());
    }
    if let Decoder::Hardware(d) = decoder {
        match d.decode_gop_through(seconds, |f| {
            if should_stop() {
                return Err("viewer GOP cache stopped".into());
            }
            on_event(Some(Frame::Hardware(f)))
        }) {
            Ok(res) => return Ok(res),
            Err(hw_err) => {
                if should_stop() {
                    return Err("viewer GOP cache stopped".into());
                }
                // Hardware decoders (e.g. macOS VideoToolbox on open-GOP B-frame seeks) can
                // fail mid-stream with -12909; fall back to software decoding cleanly.
                on_event(None)?;
                let refusal = format!("hardware GOP decode failed ({hw_err})");
                let sw = SoftwareDecoder::open(path)
                    .map_err(|e| format!("{refusal}; software fallback failed to open: {e}"))?;
                *decoder = Decoder::Software {
                    decoder: sw,
                    refusal,
                };
            }
        }
    }
    match decoder {
        Decoder::Software { decoder, .. } => decoder
            .decode_gop_through(seconds, |f| {
                if should_stop() {
                    return Err("viewer GOP cache stopped".into());
                }
                on_event(Some(Frame::Memory(f)))
            })
            .map_err(|e| e.to_string()),
        Decoder::Hardware(_) => Err("hardware decoder failed to switch to software".into()),
    }
}

fn sample_and_ahead_with_decoder(
    decoder: &mut Decoder,
    path: &Path,
    seconds: f64,
) -> Result<(Option<Frame>, Option<Frame>), String> {
    if let Decoder::Hardware(d) = decoder {
        match d.sample_and_ahead(seconds) {
            Ok((s, a)) => return Ok((s.map(Frame::Hardware), a.map(Frame::Hardware))),
            Err(hw_err) => {
                let refusal = format!("hardware sample decode failed ({hw_err})");
                let sw = SoftwareDecoder::open(path)
                    .map_err(|e| format!("{refusal}; software fallback failed to open: {e}"))?;
                *decoder = Decoder::Software {
                    decoder: sw,
                    refusal,
                };
            }
        }
    }
    match decoder {
        Decoder::Software { decoder, .. } => {
            let (s, a) = decoder
                .sample_and_ahead(seconds)
                .map_err(|e| e.to_string())?;
            Ok((s.map(Frame::Memory), a.map(Frame::Memory)))
        }
        Decoder::Hardware(_) => Err("hardware decoder failed to switch to software".into()),
    }
}

/// Maps a sequence of rendered GOP frames `(pts_seconds, texture)` (plus optional `next_pts` and `eof`)
/// onto viewer frame indices `0..total_frames`, returning `(gop_start, gop_end, mapped_entries)`.
fn map_gop_frames_to_indices(
    rendered: &[(f64, Arc<wgpu::Texture>)],
    next_pts: Option<f64>,
    reached_eof: bool,
    target_frame: usize,
    fps: f64,
    total_frames: usize,
) -> (usize, usize, Vec<(usize, Arc<wgpu::Texture>)>) {
    if rendered.is_empty() || total_frames == 0 || fps <= 0.0 {
        return (target_frame, target_frame.saturating_add(1), Vec::new());
    }
    let first_pts = rendered[0].0;
    let start_idx = ((first_pts * fps).floor() as isize).max(0) as usize;
    let start_idx = start_idx.saturating_sub(1).min(total_frames - 1);
    let end_limit = target_frame.min(total_frames - 1);
    let mut mapped = Vec::new();
    let mut gop_start = usize::MAX;
    let mut gop_end = 0usize;

    for n in start_idx..=end_limit {
        let s = n as f64 / fps;
        // Find the last decoded frame whose pts <= s + PTS_TOLERANCE (or frame 0 if n == 0 and first_pts > 0).
        let idx = if s + PTS_TOLERANCE < first_pts {
            if n == 0 { Some(0) } else { None }
        } else {
            let pos = rendered.partition_point(|(pts, _)| *pts <= s + PTS_TOLERANCE);
            pos.checked_sub(1)
        };
        let Some(i) = idx else {
            continue;
        };
        let until = rendered
            .get(i + 1)
            .map(|(pts, _)| *pts)
            .or(next_pts)
            .unwrap_or(if reached_eof {
                f64::INFINITY
            } else {
                rendered[i].0 + 1.0 / fps
            });
        if s + PTS_TOLERANCE < until || n == end_limit {
            gop_start = gop_start.min(n);
            gop_end = gop_end.max(n + 1);
            mapped.push((n, Arc::clone(&rendered[i].1)));
        }
    }
    if mapped.is_empty() {
        let last_tex = Arc::clone(&rendered[rendered.len() - 1].1);
        mapped.push((end_limit, last_tex));
        return (end_limit, end_limit + 1, mapped);
    }
    (gop_start, gop_end, mapped)
}

/// Decodes and renders the entire GOP ending at `target_frame`, inserting every frame into `shared`.
/// Returns the rendered texture for `target_frame` (if any) and the GOP bounds `(gop_start, gop_end)`.
#[allow(clippy::too_many_arguments)]
fn populate_gop_into_cache(
    decoder: &mut Decoder,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    importer: &Importer,
    to_code: &YuvToLinear,
    compositor: &Compositor,
    blit: &mut Blit,
    scratch: &mut RenderScratch,
    config: &GopCacheConfig,
    shared: &SharedGopState,
    target_frame: usize,
    is_prefetch: bool,
) -> Result<(Option<Arc<wgpu::Texture>>, usize, usize), String> {
    let target_seconds = target_frame as f64 / config.fps;
    let mut rendered: Vec<(f64, Arc<wgpu::Texture>)> = Vec::new();
    let mut in_flight: VecDeque<wgpu::SubmissionIndex> =
        VecDeque::with_capacity(MAX_IN_FLIGHT_SUBMISSIONS + 1);
    let mut decoded_since_flush = 0usize;
    let should_stop = || shared.0.lock().unwrap_or_else(|e| e.into_inner()).stop;
    let (next_pts, eof) = decode_gop_with_decoder(
        decoder,
        &config.path,
        target_seconds,
        should_stop,
        |event| {
            let Some(frame) = event else {
                rendered.clear();
                in_flight.clear();
                return Ok(());
            };
            let pts_s = frame.info().pts as f64 * frame.info().time_base.as_f64();
            let (tex, submission) = render_decoded_frame(
                device,
                queue,
                importer,
                to_code,
                compositor,
                blit,
                scratch,
                frame,
                config.render_size,
                config.cache_format,
            )?;
            rendered.push((pts_s, tex));
            in_flight.push_back(submission);
            if in_flight.len() >= MAX_IN_FLIGHT_SUBMISSIONS
                && let Some(oldest) = in_flight.pop_front()
            {
                let _ = device.poll(wgpu::PollType::Wait {
                    submission_index: Some(oldest),
                    timeout: None,
                });
            }
            decoded_since_flush += 1;
            if decoded_since_flush.is_multiple_of(32) {
                importer.flush();
            }
            Ok(())
        },
    )?;
    if let Some(last) = in_flight.pop_back() {
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: Some(last),
            timeout: None,
        });
    } else {
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
    }
    importer.flush();
    let decoded_count = rendered.len();
    let (gop_start, gop_end, mapped) = map_gop_frames_to_indices(
        &rendered,
        next_pts,
        eof,
        target_frame,
        config.fps,
        config.total_frames,
    );
    let frame_bytes = config.bytes_per_frame();
    let mut target_tex = None;
    let (mut eff_start, mut eff_end) = (gop_start, gop_end);
    let (lock, cv) = &**shared;
    {
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.decoded_frames += decoded_count;
        if is_prefetch && !mapped.is_empty() {
            state.prefetched_gops += 1;
        }
        for (idx, tex) in &mapped {
            if *idx == target_frame {
                target_tex = Some(Arc::clone(tex));
            }
            state.insert_frame(
                *idx,
                Arc::clone(tex),
                gop_start,
                gop_end,
                frame_bytes,
                is_prefetch,
            );
        }
        // Record the effective resident `[gop_start, gop_end)` on surviving entries so that when a
        // large GOP is partially evicted to fit `max_bytes`, midpoint prefetch triggers relative to
        // what is actually resident instead of the evicted keyframe.
        let mut min_resident = usize::MAX;
        let mut max_resident = 0usize;
        for (idx, _) in &mapped {
            if state.frames.contains_key(idx) {
                min_resident = min_resident.min(*idx);
                max_resident = max_resident.max(*idx + 1);
            }
        }
        if min_resident < max_resident {
            eff_start = min_resident;
            eff_end = max_resident;
            for (idx, _) in &mapped {
                if let Some(entry) = state.frames.get_mut(idx) {
                    entry.gop_start = eff_start;
                    entry.gop_end = eff_end;
                }
            }
        }
        if is_prefetch {
            state.in_flight_target = None;
            cv.notify_all();
        }
    }
    Ok((target_tex, eff_start, eff_end))
}

struct PrefetchWorker {
    thread: Option<JoinHandle<()>>,
}

impl PrefetchWorker {
    fn spawn(gpu: Gpu, config: GopCacheConfig, shared: SharedGopState) -> Option<Self> {
        let running = Running::new();
        let thread = std::thread::Builder::new()
            .name("viewer gop prefetch".into())
            .spawn(move || {
                let _running = running;
                run_prefetch_worker(gpu, config, shared);
            })
            .ok()?;
        Some(Self {
            thread: Some(thread),
        })
    }
}

fn run_prefetch_worker(gpu: Gpu, config: GopCacheConfig, shared: SharedGopState) {
    let Ok(importer) = Importer::new(&gpu) else {
        return;
    };
    let to_code = YuvToLinear::new(&gpu.device, WorkingFormat::Float16);
    let compositor = Compositor::new(&gpu.device, PICTURE, WorkingFormat::Float16);
    let mut blit = Blit::new(&gpu.device, config.cache_format);
    let mut scratch = RenderScratch::new(&gpu.device, config.render_size);
    let mut decoder: Option<Decoder> = None;
    let (lock, cv) = &*shared;
    loop {
        let target = {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !st.stop && st.prefetch_target.is_none() {
                st = cv.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            if st.stop {
                return;
            }
            let Some(target) = st.prefetch_target.take() else {
                continue;
            };
            if st.frames.contains_key(&target) {
                continue;
            }
            st.in_flight_target = Some(target);
            target
        };
        if decoder.is_none() {
            match open_decoder(&importer, &config.path, config.surface_cap) {
                Ok(d) => decoder = Some(d),
                Err(_) => {
                    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                    st.in_flight_target = None;
                    cv.notify_all();
                    continue;
                }
            }
        }
        let Some(dec) = decoder.as_mut() else {
            continue;
        };
        let res = populate_gop_into_cache(
            dec,
            &gpu.device,
            &gpu.queue,
            &importer,
            &to_code,
            &compositor,
            &mut blit,
            &mut scratch,
            &config,
            &shared,
            target,
            true,
        );
        if res.is_err() {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.in_flight_target = None;
            cv.notify_all();
            if st.stop {
                return;
            }
            // If hardware decode failed mid-stream, fall back cleanly on next job.
            decoder = None;
        }
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        importer.flush();
    }
}

const FG_IMPORTER_FLUSH_INTERVAL: u64 = 32;

/// Per-viewer decoded GOP cache at viewer render resolution with lazy background previous-GOP prefetch.
pub(crate) struct ViewerGopCache {
    gpu: Gpu,
    config: GopCacheConfig,
    shared: SharedGopState,
    blit: Blit,
    scratch: RenderScratch,
    fg_decoder: Option<Decoder>,
    /// Next decoded frame buffered by `fg_decoder` after a forward/random seek, for zero-seek +1 stepping.
    fg_ahead: Option<Frame>,
    /// Last viewer frame index served, used to detect backward stepping and sequential +1 forward stepping.
    last_frame: Option<usize>,
    /// Whether `fg_decoder` is positioned sequentially right after `last_frame`.
    fg_sequential_at: Option<usize>,
    /// Foreground decoded frames rendered since open, used to flush CVMetalTextureCache periodically.
    fg_frames_rendered: u64,
    prefetch: Option<PrefetchWorker>,
}

impl ViewerGopCache {
    pub(crate) fn new(gpu: Gpu, config: GopCacheConfig, shared: SharedGopState) -> Self {
        let blit = Blit::new(&gpu.device, config.cache_format);
        let scratch = RenderScratch::new(&gpu.device, config.render_size);
        Self {
            gpu,
            config,
            shared,
            blit,
            scratch,
            fg_decoder: None,
            fg_ahead: None,
            last_frame: None,
            fg_sequential_at: None,
            fg_frames_rendered: 0,
            prefetch: None,
        }
    }

    fn note_fg_render(&mut self, importer: &Importer) {
        self.fg_frames_rendered = self.fg_frames_rendered.wrapping_add(1);
        if self
            .fg_frames_rendered
            .is_multiple_of(FG_IMPORTER_FLUSH_INTERVAL)
        {
            importer.flush();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.fg_ahead = None;
        self.fg_sequential_at = None;
        self.last_frame = None;
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear_frames();
    }

    fn maybe_enqueue_prev_gop(&mut self, n: usize, gop_start: usize, gop_end: usize) {
        if self.config.max_bytes == 0 || gop_start == 0 {
            return;
        }
        let gop_len = gop_end.saturating_sub(gop_start);
        let midpoint = gop_start + gop_len / 2;
        if n > midpoint {
            return;
        }
        let prev_target = gop_start - 1;
        let (lock, cv) = &*self.shared;
        let should_spawn = {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            if st.stop
                || st.frames.contains_key(&prev_target)
                || st.prefetch_target == Some(prev_target)
                || st.in_flight_target == Some(prev_target)
            {
                false
            } else {
                st.prefetch_target = Some(prev_target);
                cv.notify_one();
                true
            }
        };
        if should_spawn && self.prefetch.is_none() {
            self.prefetch = PrefetchWorker::spawn(
                self.gpu.clone(),
                self.config.clone(),
                Arc::clone(&self.shared),
            );
        }
    }

    /// Returns the cached render-size texture for viewer frame `n`, decoding on miss and prefetching the
    /// previous GOP in the background when stepping backward past the first half of the current GOP.
    pub(crate) fn get_or_render(
        &mut self,
        importer: &Importer,
        to_code: &YuvToLinear,
        compositor: &Compositor,
        n: usize,
    ) -> Result<Arc<wgpu::Texture>, String> {
        let backward = self.last_frame.is_some_and(|prev| n < prev);
        {
            let (lock, _) = &*self.shared;
            lock.lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_cursor(n, backward);
        }

        // 1. Check GOP cache (O(1) hit).
        if let Some((tex, gop_start, gop_end)) = self.lookup(n) {
            if backward {
                self.maybe_enqueue_prev_gop(n, gop_start, gop_end);
            }
            self.last_frame = Some(n);
            return Ok(tex);
        }

        // 2. If a background prefetch is already decoding the GOP that covers `n`, wait for it instead
        //    of opening a duplicate decode of the exact same GOP.
        if let Some((tex, gop_start, gop_end)) = self.wait_if_in_flight(n) {
            if backward {
                self.maybe_enqueue_prev_gop(n, gop_start, gop_end);
            }
            self.last_frame = Some(n);
            return Ok(tex);
        }

        // 3. Cache miss: count miss and decode with the foreground decoder.
        {
            let (lock, _) = &*self.shared;
            lock.lock().unwrap_or_else(|e| e.into_inner()).misses += 1;
        }
        if self.fg_decoder.is_none() {
            let dec = open_decoder(importer, &self.config.path, self.config.surface_cap)?;
            self.fg_decoder = Some(dec);
        }

        // Fast path A: sequential +1 forward step using the buffered `fg_ahead` / decoder position.
        if !backward
            && self.fg_sequential_at == n.checked_sub(1)
            && let Some(tex) = self.step_forward_one(importer, to_code, compositor, n)?
        {
            self.last_frame = Some(n);
            return Ok(tex);
        }

        // Fast path B: backward step/scrub -> decode the whole GOP `[keyframe ..= n]` into the GOP cache
        // so all subsequent backward steps in this GOP hit in O(1).
        if backward {
            self.fg_ahead = None;
            self.fg_sequential_at = None;
            let Some(dec) = self.fg_decoder.as_mut() else {
                return Err("viewer GOP decoder unavailable".into());
            };
            let (maybe_tex, gop_start, gop_end) = populate_gop_into_cache(
                dec,
                &self.gpu.device,
                &self.gpu.queue,
                importer,
                to_code,
                compositor,
                &mut self.blit,
                &mut self.scratch,
                &self.config,
                &self.shared,
                n,
                false,
            )?;
            self.maybe_enqueue_prev_gop(n, gop_start, gop_end);
            self.last_frame = Some(n);
            return maybe_tex
                .ok_or_else(|| format!("viewer GOP decode produced no frame for index {n}"));
        }

        // Fast path C: initial/random/forward jump -> fast seek skipping unreferenced B-frames for
        // minimal Source Monitor mid-GOP open/seek latency.
        self.fg_ahead = None;
        let seconds = n as f64 / self.config.fps;
        let Some(dec) = self.fg_decoder.as_mut() else {
            return Err("viewer GOP decoder unavailable".into());
        };
        let (shown, ahead) = sample_and_ahead_with_decoder(dec, &self.config.path, seconds)?;
        self.fg_ahead = ahead;
        self.fg_sequential_at = Some(n);
        let Some(frame) = shown else {
            return Err(format!("viewer decoder returned no frame at index {n}"));
        };
        let (tex, _sub) = render_decoded_frame(
            &self.gpu.device,
            &self.gpu.queue,
            importer,
            to_code,
            compositor,
            &mut self.blit,
            &mut self.scratch,
            frame,
            self.config.render_size,
            self.config.cache_format,
        )?;
        self.note_fg_render(importer);
        let frame_bytes = self.config.bytes_per_frame();
        {
            let (lock, _) = &*self.shared;
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.decoded_frames += 1;
            st.insert_frame(n, Arc::clone(&tex), n, n + 1, frame_bytes, false);
        }
        self.last_frame = Some(n);
        Ok(tex)
    }

    fn lookup(&self, n: usize) -> Option<(Arc<wgpu::Texture>, usize, usize)> {
        let (lock, _) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        let tick = st.next_tick();
        let entry = st.frames.get_mut(&n)?;
        entry.last_used = tick;
        let result = (Arc::clone(&entry.texture), entry.gop_start, entry.gop_end);
        st.hits += 1;
        Some(result)
    }

    fn wait_if_in_flight(&self, n: usize) -> Option<(Arc<wgpu::Texture>, usize, usize)> {
        let (lock, cv) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        while let Some(in_flight) = st.in_flight_target {
            if n > in_flight || in_flight.saturating_sub(n) > IN_FLIGHT_WAIT_SPAN {
                break;
            }
            if st.frames.contains_key(&n) || st.stop {
                break;
            }
            st = cv.wait(st).unwrap_or_else(|e| e.into_inner());
        }
        let tick = st.next_tick();
        let entry = st.frames.get_mut(&n)?;
        entry.last_used = tick;
        let result = (Arc::clone(&entry.texture), entry.gop_start, entry.gop_end);
        st.hits += 1;
        Some(result)
    }

    fn step_forward_one(
        &mut self,
        importer: &Importer,
        to_code: &YuvToLinear,
        compositor: &Compositor,
        n: usize,
    ) -> Result<Option<Arc<wgpu::Texture>>, String> {
        let target = n as f64 / self.config.fps + PTS_TOLERANCE;
        let Some(dec) = self.fg_decoder.as_mut() else {
            return Ok(None);
        };
        let tb = dec.time_base().as_f64();
        let mut newest: Option<Frame> = None;
        let mut stepped = 0usize;
        loop {
            let next = match self.fg_ahead.take() {
                Some(f) => Some(f),
                None => dec.next_frame()?,
            };
            match next {
                Some(f) if f.info().pts as f64 * tb <= target => {
                    stepped += 1;
                    newest = Some(f);
                }
                Some(f) => {
                    self.fg_ahead = Some(f);
                    break;
                }
                None => break,
            }
        }
        let Some(frame) = newest else {
            return Ok(None);
        };
        let (tex, _sub) = render_decoded_frame(
            &self.gpu.device,
            &self.gpu.queue,
            importer,
            to_code,
            compositor,
            &mut self.blit,
            &mut self.scratch,
            frame,
            self.config.render_size,
            self.config.cache_format,
        )?;
        self.note_fg_render(importer);
        let frame_bytes = self.config.bytes_per_frame();
        {
            let (lock, _) = &*self.shared;
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.decoded_frames += stepped.max(1);
            st.insert_frame(n, Arc::clone(&tex), n, n + 1, frame_bytes, false);
        }
        self.fg_sequential_at = Some(n);
        Ok(Some(tex))
    }
}

impl Drop for ViewerGopCache {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.shared;
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            st.stop = true;
            st.prefetch_target = None;
            cv.notify_all();
        }
        if let Some(mut worker) = self.prefetch.take()
            && let Some(handle) = worker.thread.take()
        {
            let _ = handle.join();
        }
        self.fg_ahead = None;
        self.fg_decoder = None;
        let (lock, _) = &*self.shared;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear_frames();
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    }
}

/// Ensures `Policy` stays referenced if future callers pass decode policies into `ViewerGopCache`.
#[allow(dead_code)]
const _DEFAULT_POLICY: Policy = Policy::Fallback;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn gpu_05_backward_eviction_evicts_passed_frames_and_preserves_upcoming_active_gop() {
        let gpu = Gpu::new(true).expect("GPU");
        let dummy_tex = Arc::new(gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gop-evict-test"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        }));
        let frame_bytes = 64usize;
        // Budget fits 12 frames total.
        let mut st = CacheState::new(frame_bytes * 12);
        // Active GOP [50..60) decoded at backward cursor 59 -> stepped down to 54.
        st.set_cursor(59, true);
        for idx in 50..60 {
            st.insert_frame(idx, Arc::clone(&dummy_tex), 50, 60, frame_bytes, false);
        }
        st.set_cursor(54, true);

        // Background prefetch inserts previous GOP [40..50).
        for idx in 40..50 {
            st.insert_frame(idx, Arc::clone(&dummy_tex), 40, 50, frame_bytes, true);
        }

        // All 5 upcoming active-GOP frames [50..=54] must still be resident!
        for upcoming in 50..=54 {
            assert!(
                st.frames.contains_key(&upcoming),
                "upcoming active-GOP frame {upcoming} was evicted during prefetch!"
            );
        }
        // All 5 already-passed frames [55..60) must have been evicted first!
        for passed in 55..60 {
            assert!(
                !st.frames.contains_key(&passed),
                "already-passed frame {passed} should have been evicted first"
            );
        }
        // The remaining 7 slots must hold the tail of the prefetched GOP [43..=49] closest to 50.
        for prefetched in 43..=49 {
            assert!(
                st.frames.contains_key(&prefetched),
                "tail prefetched frame {prefetched} should remain resident"
            );
        }
        assert_eq!(st.frames.len(), 12);
    }
}
