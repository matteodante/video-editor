//! Computes the rasterization target resolution needed for SVG image layers in a project and
//! provides a bounded, quantized LRU cache ([`SvgRasterCache`]) for dynamic SVG upscaling
//! (nested compositions scaled up, viewer zoom, scale keyframes) up to
//! [`editor_media::svg::MAX_SVG_DIM`].

use editor_core::project::{Content, Layer, MediaFit, Project, Timeline};
use editor_core::transforms::covered_rect;
use editor_gpu::compositing::Picture;
use editor_media::svg::MAX_SVG_DIM;
use editor_types::property::{PropertyId, PropertyValue};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

/// Discrete rasterization steps so smooth scale animations produce at most a handful of
/// quantized rasters instead of one per frame.
const SVG_RASTER_STEPS: &[u32] = &[256, 384, 512, 768, 1024, 1536, 2048, 3072, 4096];

/// Default maximum number of dynamically upscaled SVG textures retained per playback/export cache.
pub const DEFAULT_SVG_CACHE_MAX_ENTRIES: usize = 16;

/// Default maximum uncompressed RGBA byte budget for dynamically upscaled SVG textures (128 MiB).
pub const DEFAULT_SVG_CACHE_MAX_BYTES: usize = 128 * 1024 * 1024;

/// Rounds `dim` up to the next discrete SVG rasterization step (clamped to `1..=MAX_SVG_DIM`).
pub fn quantize_svg_dim(dim: u32) -> u32 {
    let clamped = dim.clamp(1, MAX_SVG_DIM);
    SVG_RASTER_STEPS
        .iter()
        .copied()
        .find(|&step| step >= clamped)
        .unwrap_or(MAX_SVG_DIM)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MediaFileStamp {
    path: PathBuf,
    byte_len: u64,
    modified_nanos: u128,
}

fn file_stamp(path: &Path) -> Result<MediaFileStamp, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let modified_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Ok(MediaFileStamp {
        path: path.to_path_buf(),
        byte_len: meta.len(),
        modified_nanos,
    })
}

struct CachedSvgEntry {
    media_id: String,
    bucket: (u32, u32),
    stamp: MediaFileStamp,
    picture: Picture,
    size: (u32, u32),
    bytes: usize,
}

#[derive(Default)]
struct SvgCacheInner {
    entries: VecDeque<CachedSvgEntry>,
    total_bytes: usize,
}

/// Bounded LRU cache of dynamically upscaled SVG [`Picture`]s keyed by `(media_id, quantized_size)`
/// and automatically invalidated whenever the underlying file's path, length, or modification time
/// changes (or when [`Self::invalidate_media`] / [`Self::clear`] is called).
///
/// Reusing the cached [`Picture`] preserves its GPU `Picture::id()`, so colour-managed
/// `Compositor::cached_converted_still` entries stay warm across frames instead of churning.
pub struct SvgRasterCache {
    inner: Mutex<SvgCacheInner>,
    max_entries: usize,
    max_bytes: usize,
    rasterizations: AtomicU64,
}

thread_local! {
    static ACTIVE_SVG_CACHE: RefCell<Option<Arc<SvgRasterCache>>> = const { RefCell::new(None) };
}

/// RAII guard binding an [`SvgRasterCache`] to the current thread for the duration of a render pass.
pub struct SvgCacheGuard {
    prev: Option<Arc<SvgRasterCache>>,
}

impl Drop for SvgCacheGuard {
    fn drop(&mut self) {
        let prev = self.prev.take();
        ACTIVE_SVG_CACHE.with(|cell| {
            *cell.borrow_mut() = prev;
        });
    }
}

impl SvgRasterCache {
    pub fn new() -> Arc<Self> {
        Self::with_limits(DEFAULT_SVG_CACHE_MAX_ENTRIES, DEFAULT_SVG_CACHE_MAX_BYTES)
    }

    pub fn with_limits(max_entries: usize, max_bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(SvgCacheInner::default()),
            max_entries: max_entries.max(1),
            max_bytes: max_bytes.max(1),
            rasterizations: AtomicU64::new(0),
        })
    }

    /// Binds this cache to the current thread until the returned [`SvgCacheGuard`] is dropped.
    pub fn enter(self: &Arc<Self>) -> SvgCacheGuard {
        let prev = ACTIVE_SVG_CACHE.with(|cell| cell.borrow_mut().replace(Arc::clone(self)));
        SvgCacheGuard { prev }
    }

    /// Returns the thread's active [`SvgRasterCache`], if one is bound.
    pub fn current() -> Option<Arc<Self>> {
        ACTIVE_SVG_CACHE.with(|cell| cell.borrow().clone())
    }

    /// Returns a cached SVG [`Picture`] for `(media_id, quantized(needed_w, needed_h))`, or
    /// rasterizes and caches it on miss. Automatically evicts stale entries if `path`'s metadata
    /// changed since they were cached.
    pub fn get_or_rasterize(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        media_id: &str,
        path: &Path,
        needed_w: u32,
        needed_h: u32,
    ) -> Result<(Picture, (u32, u32)), String> {
        let bucket = (quantize_svg_dim(needed_w), quantize_svg_dim(needed_h));
        let stamp = file_stamp(path)?;

        if let Ok(mut guard) = self.inner.lock() {
            evict_stale_for_media(&mut guard, media_id, &stamp);
            if let Some(pos) = guard
                .entries
                .iter()
                .position(|e| e.media_id == media_id && e.bucket == bucket)
                && let Some(entry) = guard.entries.remove(pos)
            {
                let result = (entry.picture.clone(), entry.size);
                guard.entries.push_back(entry);
                return Ok(result);
            }
        }

        let (rgba, new_size) = editor_media::svg::read_svg_for_target(path, bucket.0, bucket.1)?;
        let bytes = rgba.len();
        let picture = Picture::upload(device, queue, &rgba, new_size);
        self.rasterizations.fetch_add(1, Ordering::Relaxed);

        if let Ok(mut guard) = self.inner.lock() {
            evict_stale_for_media(&mut guard, media_id, &stamp);
            if let Some(pos) = guard
                .entries
                .iter()
                .position(|e| e.media_id == media_id && e.bucket == bucket)
                && let Some(old) = guard.entries.remove(pos)
            {
                guard.total_bytes = guard.total_bytes.saturating_sub(old.bytes);
            }
            guard.total_bytes = guard.total_bytes.saturating_add(bytes);
            guard.entries.push_back(CachedSvgEntry {
                media_id: media_id.to_owned(),
                bucket,
                stamp,
                picture: picture.clone(),
                size: new_size,
                bytes,
            });
            while guard.entries.len() > 1
                && (guard.entries.len() > self.max_entries || guard.total_bytes > self.max_bytes)
            {
                if let Some(evicted) = guard.entries.pop_front() {
                    guard.total_bytes = guard.total_bytes.saturating_sub(evicted.bytes);
                }
            }
        }

        Ok((picture, new_size))
    }

    /// Drops all cached rasters belonging to `media_id`.
    pub fn invalidate_media(&self, media_id: &str) {
        if let Ok(mut guard) = self.inner.lock() {
            let mut idx = 0;
            while idx < guard.entries.len() {
                if guard.entries[idx].media_id == media_id {
                    if let Some(removed) = guard.entries.remove(idx) {
                        guard.total_bytes = guard.total_bytes.saturating_sub(removed.bytes);
                    }
                } else {
                    idx += 1;
                }
            }
        }
    }

    /// Drops all cached SVG textures.
    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.entries.clear();
            guard.total_bytes = 0;
        }
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map_or(0, |g| g.entries.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn total_bytes(&self) -> usize {
        self.inner.lock().map_or(0, |g| g.total_bytes)
    }

    /// Total CPU SVG rasterizations performed by this cache (cache misses).
    pub fn rasterization_count(&self) -> u64 {
        self.rasterizations.load(Ordering::Relaxed)
    }
}

fn evict_stale_for_media(guard: &mut SvgCacheInner, media_id: &str, stamp: &MediaFileStamp) {
    let mut idx = 0;
    while idx < guard.entries.len() {
        if guard.entries[idx].media_id == media_id && guard.entries[idx].stamp != *stamp {
            if let Some(removed) = guard.entries.remove(idx) {
                guard.total_bytes = guard.total_bytes.saturating_sub(removed.bytes);
            }
        } else {
            idx += 1;
        }
    }
}

fn max_keyframe_scalar(tl: &Timeline, item_id: &str, prop: PropertyId) -> Option<f64> {
    let kf = tl.keyframes(item_id)?;
    let lane = kf.lane(&prop);
    lane.iter()
        .filter_map(|k| match k.value {
            PropertyValue::Scalar(v) => Some(v),
            _ => None,
        })
        .filter(|v| v.is_finite() && *v > 0.0)
        .reduce(f64::max)
}

fn layer_needed_size(
    tl: &Timeline,
    layer: &Layer,
    canvas: (f64, f64),
    scale_x: f64,
    scale_y: f64,
) -> (u32, u32) {
    let base_w = layer
        .live
        .as_ref()
        .and_then(|l| l.width)
        .or_else(|| layer.transform.and_then(|t| t.width))
        .unwrap_or(canvas.0)
        .max(1.0);
    let base_h = layer
        .live
        .as_ref()
        .and_then(|l| l.height)
        .or_else(|| layer.transform.and_then(|t| t.height))
        .unwrap_or(canvas.1)
        .max(1.0);

    let max_w =
        max_keyframe_scalar(tl, &layer.id, PropertyId::Width).map_or(base_w, |v| base_w.max(v));
    let max_h =
        max_keyframe_scalar(tl, &layer.id, PropertyId::Height).map_or(base_h, |v| base_h.max(v));

    let sx3d = if layer.transform_3d.is_3d {
        (layer.transform_3d.scale[0] / 100.0).abs().max(1.0)
    } else {
        1.0
    };
    let sy3d = if layer.transform_3d.is_3d {
        (layer.transform_3d.scale[1] / 100.0).abs().max(1.0)
    } else {
        1.0
    };

    let (target_w, target_h) = if layer.media_fit() == Some(MediaFit::Cover)
        && let Some((sw, sh)) = layer.source_size
    {
        let covered = covered_rect(sw, sh, max_w, max_h);
        (covered.width, covered.height)
    } else {
        (max_w, max_h)
    };
    let w = ((target_w * sx3d * scale_x).ceil() as u32).clamp(1, MAX_SVG_DIM);
    let h = ((target_h * sy3d * scale_y).ceil() as u32).clamp(1, MAX_SVG_DIM);
    (w, h)
}

fn collect_timeline(
    tl: &Timeline,
    canvas: (f64, f64),
    scale_x: f64,
    scale_y: f64,
    out: &mut HashMap<String, (u32, u32)>,
) {
    for layer in tl.layers() {
        let Content::Image { media_id, .. } = &layer.content else {
            continue;
        };
        let (w, h) = layer_needed_size(tl, layer, canvas, scale_x, scale_y);
        out.entry(media_id.clone())
            .and_modify(|prev| {
                prev.0 = prev.0.max(w);
                prev.1 = prev.1.max(h);
            })
            .or_insert((w, h));
    }
}

/// Computes the maximum pixel dimensions `(w, h)` needed per `Content::Image` `media_id`
/// across the root timeline and all nested compositions, scaled to `output_size` if given.
pub fn project_svg_target_sizes(
    project: &Project,
    output_size: Option<(u32, u32)>,
) -> HashMap<String, (u32, u32)> {
    let pw = f64::from(project.width.max(1));
    let ph = f64::from(project.height.max(1));
    let (scale_x, scale_y) = match output_size {
        Some((ow, oh)) => (f64::from(ow.max(1)) / pw, f64::from(oh.max(1)) / ph),
        None => (1.0, 1.0),
    };
    let mut out = HashMap::new();
    collect_timeline(&project.timeline, (pw, ph), scale_x, scale_y, &mut out);
    for comp in project.compositions.values() {
        let cw = comp.width.max(1.0);
        let ch = comp.height.max(1.0);
        collect_timeline(
            &comp.timeline,
            (cw, ch),
            scale_x.max(1.0),
            scale_y.max(1.0),
            &mut out,
        );
    }
    out
}

/// Loads a still picture for `media_id` at the resolution needed by the project (for SVGs,
/// rasterizing up to [`MAX_SVG_DIM`] so scaled-up layers stay sharp).
pub fn read_project_picture(
    targets: &HashMap<String, (u32, u32)>,
    media_id: &str,
    file: &Path,
) -> Result<(Vec<u8>, (u32, u32)), String> {
    editor_media::picture::read_picture_for_target(file, targets.get(media_id).copied())
}
