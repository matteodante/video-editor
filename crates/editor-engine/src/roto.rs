//! Pluggable prompt-driven rotoscoping / subject matting (`RotoProvider`) parallel to
//! `ClipStageProvider`.
//!
//! Downstream hosts or local inference engines (`editor-vision`'s opt-in SAM 2 ONNX provider)
//! implement [`RotoProvider`] without coupling `editor-engine` to any network transport or model
//! runtime. [`RotoMatteCache`] keys cached alpha mattes deterministically by
//! `(media_id, frame, prompt_hash, model_id)` and invalidates automatically on prompt edits.
//! Inference memory is reserved against [`MemoryBudget::inference_bytes`] via an RAII guard so
//! cancelled or failed jobs release 100% of their reservation on teardown.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::ram_cache::MemoryBudget;

pub use editor_vision::VisionError;
pub use editor_vision::manifest::{ModelFile, ModelManifest, ModelStatus, ModelStore};
pub use editor_vision::roto_onnx::{
    SAM2_HIERA_TINY, Sam2Box, Sam2OnnxSegmenter, Sam2Point, Sam2PostProcessOptions,
    Sam2PromptLabel, sam2_hiera_tiny_revision, sam2_reservation_bytes,
};
pub use editor_vision::runtime::SessionMemory;

/// Whether a prompt marks foreground subject pixels to keep or background pixels to exclude.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RotoPromptKind {
    Foreground,
    Background,
}

/// Normalized (`[0, 1]`) point click prompt.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RotoPointPrompt {
    pub x: f32,
    pub y: f32,
    pub kind: RotoPromptKind,
}

/// Brush stroke prompt in normalized coordinates with stroke radius in pixels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RotoBrushStroke {
    pub points: Vec<[f32; 2]>,
    pub radius_px: f32,
    pub kind: RotoPromptKind,
}

/// Axis-aligned bounding box prompt in normalized `[0, 1]` coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RotoBoxPrompt {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Complete set of user prompts and matte refinement controls for a rotoscoped subject.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RotoPromptSet {
    #[serde(default)]
    pub points: Vec<RotoPointPrompt>,
    #[serde(default)]
    pub strokes: Vec<RotoBrushStroke>,
    #[serde(default)]
    pub boxes: Vec<RotoBoxPrompt>,
    #[serde(default)]
    pub feather_px: f32,
    #[serde(default)]
    pub choke: f32,
    #[serde(default)]
    pub invert: bool,
}

impl RotoPromptSet {
    pub fn is_empty(&self) -> bool {
        self.points.is_empty() && self.strokes.is_empty() && self.boxes.is_empty()
    }

    /// Stable, process-independent FNV-1a 64-bit hash over canonicalized prompt values.
    /// Any edit to points, brush strokes, boxes, feather, choke, or invert changes the hash.
    pub fn deterministic_hash(&self) -> u64 {
        let mut h = Fnv1a64::new();
        h.write_u64(self.points.len() as u64);
        for pt in &self.points {
            h.write_f32(pt.x);
            h.write_f32(pt.y);
            h.write_u8(match pt.kind {
                RotoPromptKind::Foreground => 1,
                RotoPromptKind::Background => 0,
            });
        }
        h.write_u64(self.strokes.len() as u64);
        for stroke in &self.strokes {
            h.write_u64(stroke.points.len() as u64);
            for &[x, y] in &stroke.points {
                h.write_f32(x);
                h.write_f32(y);
            }
            h.write_f32(stroke.radius_px);
            h.write_u8(match stroke.kind {
                RotoPromptKind::Foreground => 1,
                RotoPromptKind::Background => 0,
            });
        }
        h.write_u64(self.boxes.len() as u64);
        for b in &self.boxes {
            h.write_f32(b.x);
            h.write_f32(b.y);
            h.write_f32(b.width);
            h.write_f32(b.height);
        }
        h.write_f32(self.feather_px);
        h.write_f32(self.choke);
        h.write_u8(u8::from(self.invert));
        h.finish()
    }
}

/// Borrowed RGBA8 frame passed into a [`RotoProvider`].
#[derive(Clone, Copy, Debug)]
pub struct RotoFrameRef<'a> {
    pub media_id: &'a str,
    pub frame: i64,
    pub width: u32,
    pub height: u32,
    pub rgba8: &'a [u8],
}

impl RotoFrameRef<'_> {
    pub fn validate(&self) -> Result<(), RotoError> {
        if self.width == 0 || self.height == 0 {
            return Err(RotoError::InvalidInput(
                "roto frame dimensions must be non-zero".into(),
            ));
        }
        let expected = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| RotoError::InvalidInput("roto frame dimensions overflow".into()))?;
        if self.rgba8.len() != expected {
            return Err(RotoError::InvalidInput(format!(
                "roto frame expects {expected} RGBA8 bytes ({}x{}), got {}",
                self.width,
                self.height,
                self.rgba8.len()
            )));
        }
        Ok(())
    }
}

/// Single-channel 8-bit alpha matte (`0 = transparent`, `255 = opaque foreground`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RotoMatte {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

impl RotoMatte {
    pub fn byte_len(&self) -> usize {
        self.alpha.len()
    }

    pub fn validate(&self, expected_width: u32, expected_height: u32) -> Result<(), RotoError> {
        let expected = (expected_width as usize)
            .checked_mul(expected_height as usize)
            .ok_or_else(|| RotoError::InvalidInput("matte dimensions overflow".into()))?;
        if self.width != expected_width
            || self.height != expected_height
            || self.alpha.len() != expected
        {
            return Err(RotoError::Provider(format!(
                "provider returned {}x{} matte ({} bytes), expected {}x{} ({expected} bytes)",
                self.width,
                self.height,
                self.alpha.len(),
                expected_width,
                expected_height
            )));
        }
        Ok(())
    }

    pub fn from_f32_alpha(width: u32, height: u32, values: &[f32]) -> Result<Self, RotoError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| RotoError::InvalidInput("matte dimensions overflow".into()))?;
        if values.len() != expected {
            return Err(RotoError::InvalidInput(format!(
                "f32 alpha buffer length {} does not match {}x{}",
                values.len(),
                width,
                height
            )));
        }
        let alpha = values
            .iter()
            .map(|&v| {
                if v.is_finite() {
                    (v.clamp(0.0, 1.0) * 255.0).round() as u8
                } else {
                    0
                }
            })
            .collect();
        Ok(Self {
            width,
            height,
            alpha,
        })
    }
}

/// Cooperative cancellation token shared across segmentation and propagation jobs.
#[derive(Clone, Debug, Default)]
pub struct RotoCancelToken {
    cancelled: Arc<AtomicBool>,
}

impl RotoCancelToken {
    pub fn new() -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RotoError {
    ModelMissing {
        model_id: String,
    },
    OverBudget {
        needed_bytes: u64,
        budget_bytes: u64,
    },
    Cancelled,
    InvalidInput(String),
    Provider(String),
}

impl fmt::Display for RotoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ModelMissing { model_id } => {
                write!(f, "roto model `{model_id}` is not installed")
            }
            Self::OverBudget {
                needed_bytes,
                budget_bytes,
            } => write!(
                f,
                "roto job needs {needed_bytes} bytes, over inference memory budget {budget_bytes} bytes"
            ),
            Self::Cancelled => f.write_str("roto job cancelled"),
            Self::InvalidInput(msg) => write!(f, "invalid roto input: {msg}"),
            Self::Provider(msg) => write!(f, "roto provider error: {msg}"),
        }
    }
}

impl std::error::Error for RotoError {}

/// Tracks active inference memory reservations against [`MemoryBudget::inference_bytes`].
#[derive(Clone, Debug, Default)]
pub struct RotoMemoryTracker {
    reserved: Arc<Mutex<u64>>,
}

impl RotoMemoryTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reserved_bytes(&self) -> u64 {
        *self
            .reserved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reserves `needed_bytes` against `budget.inference_bytes`, returning an RAII guard that
    /// always releases the reservation on drop.
    pub fn try_reserve(
        &self,
        needed_bytes: u64,
        budget: &MemoryBudget,
    ) -> Result<RotoMemoryGuard, RotoError> {
        let mut guard = self
            .reserved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next = guard.saturating_add(needed_bytes);
        if next > budget.inference_bytes {
            return Err(RotoError::OverBudget {
                needed_bytes: next,
                budget_bytes: budget.inference_bytes,
            });
        }
        *guard = next;
        Ok(RotoMemoryGuard {
            reserved: Arc::clone(&self.reserved),
            bytes: needed_bytes,
        })
    }
}

/// RAII memory reservation released automatically when a roto or inpaint job completes or aborts.
#[derive(Debug)]
pub struct RotoMemoryGuard {
    reserved: Arc<Mutex<u64>>,
    bytes: u64,
}

impl RotoMemoryGuard {
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for RotoMemoryGuard {
    fn drop(&mut self) {
        let mut guard = self
            .reserved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = guard.saturating_sub(self.bytes);
    }
}

/// Deterministic cache key for a single rotoscoped matte frame.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RotoCacheKey {
    pub media_id: String,
    pub frame: i64,
    pub prompt_hash: u64,
    pub model_id: String,
}

impl RotoCacheKey {
    pub fn new(
        media_id: impl Into<String>,
        frame: i64,
        prompts: &RotoPromptSet,
        model_id: impl Into<String>,
    ) -> Self {
        Self {
            media_id: media_id.into(),
            frame,
            prompt_hash: prompts.deterministic_hash(),
            model_id: model_id.into(),
        }
    }
}

/// Bounded LRU byte-budgeted matte cache keyed by `(media_id, frame, prompt_hash, model_id)`.
pub struct RotoMatteCache {
    max_bytes: usize,
    used_bytes: usize,
    entries: HashMap<RotoCacheKey, Arc<RotoMatte>>,
    order: VecDeque<RotoCacheKey>,
    hits: u64,
    misses: u64,
}

impl RotoMatteCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            used_bytes: 0,
            entries: HashMap::new(),
            order: VecDeque::new(),
            hits: 0,
            misses: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    pub fn hit_count(&self) -> u64 {
        self.hits
    }

    pub fn miss_count(&self) -> u64 {
        self.misses
    }

    pub fn get(&mut self, key: &RotoCacheKey) -> Option<Arc<RotoMatte>> {
        if let Some(matte) = self.entries.get(key).cloned() {
            self.hits += 1;
            self.touch(key);
            Some(matte)
        } else {
            self.misses += 1;
            None
        }
    }

    pub fn insert(&mut self, key: RotoCacheKey, matte: Arc<RotoMatte>) {
        let size = matte.byte_len();
        if size > self.max_bytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(prev.byte_len());
            self.order.retain(|k| k != &key);
        }
        while self.used_bytes.saturating_add(size) > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.used_bytes = self.used_bytes.saturating_sub(removed.byte_len());
            }
        }
        self.used_bytes = self.used_bytes.saturating_add(size);
        self.order.push_back(key.clone());
        self.entries.insert(key, matte);
    }

    /// Removes all cached mattes belonging to `media_id`. Returns the count evicted.
    pub fn invalidate_media(&mut self, media_id: &str) -> usize {
        let mut evicted = 0;
        self.order.retain(|k| {
            if k.media_id == media_id {
                if let Some(removed) = self.entries.remove(k) {
                    self.used_bytes = self.used_bytes.saturating_sub(removed.byte_len());
                    evicted += 1;
                }
                false
            } else {
                true
            }
        });
        evicted
    }

    /// Removes all cached mattes for `media_id` whose `prompt_hash != active_prompt_hash`.
    pub fn invalidate_prompt_mismatch(&mut self, media_id: &str, active_prompt_hash: u64) -> usize {
        let mut evicted = 0;
        self.order.retain(|k| {
            if k.media_id == media_id && k.prompt_hash != active_prompt_hash {
                if let Some(removed) = self.entries.remove(k) {
                    self.used_bytes = self.used_bytes.saturating_sub(removed.byte_len());
                    evicted += 1;
                }
                false
            } else {
                true
            }
        });
        evicted
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.used_bytes = 0;
    }

    fn touch(&mut self, key: &RotoCacheKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key)
            && let Some(item) = self.order.remove(pos)
        {
            self.order.push_back(item);
        }
    }
}

/// Transport-agnostic prompt-driven rotoscoping / subject matting seam.
pub trait RotoProvider: Send + Sync {
    fn id(&self) -> &str;
    fn model_id(&self) -> &str;
    fn estimated_memory_bytes(&self, width: u32, height: u32) -> u64;

    /// Segments a single frame from `prompts`, aborting with [`RotoError::Cancelled`] if `cancel`
    /// is triggered.
    fn segment_frame(
        &self,
        frame: &RotoFrameRef<'_>,
        prompts: &RotoPromptSet,
        cancel: &RotoCancelToken,
    ) -> Result<RotoMatte, RotoError>;

    /// Propagates the matte outward from `anchor_index` across `frames`.
    /// Default implementation runs `segment_frame` outward from the anchor while checking
    /// cancellation before every frame; temporal providers may override with optical-flow or
    /// memory-attention propagation.
    fn propagate(
        &self,
        frames: &[RotoFrameRef<'_>],
        anchor_index: usize,
        prompts: &RotoPromptSet,
        cancel: &RotoCancelToken,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<(i64, RotoMatte)>, RotoError> {
        if frames.is_empty() {
            return Ok(Vec::new());
        }
        if anchor_index >= frames.len() {
            return Err(RotoError::InvalidInput(format!(
                "anchor_index {anchor_index} out of bounds for {} frames",
                frames.len()
            )));
        }
        let mut visit_order = Vec::with_capacity(frames.len());
        visit_order.push(anchor_index);
        let mut step = 1usize;
        while anchor_index + step < frames.len() || step <= anchor_index {
            if anchor_index + step < frames.len() {
                visit_order.push(anchor_index + step);
            }
            if step <= anchor_index {
                visit_order.push(anchor_index - step);
            }
            step += 1;
        }
        let total = visit_order.len();
        let mut results = Vec::with_capacity(total);
        for (done, idx) in visit_order.into_iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(RotoError::Cancelled);
            }
            let f = &frames[idx];
            let matte = self.segment_frame(f, prompts, cancel)?;
            matte.validate(f.width, f.height)?;
            results.push((f.frame, matte));
            progress(done + 1, total);
        }
        results.sort_by_key(|(frame_idx, _)| *frame_idx);
        Ok(results)
    }
}

/// High-level rotoscoping coordinator pairing a [`RotoProvider`] with deterministic caching and
/// [`MemoryBudget`] enforcement.
pub struct RotoSession {
    provider: Arc<dyn RotoProvider>,
    cache: RotoMatteCache,
    tracker: RotoMemoryTracker,
    budget: MemoryBudget,
}

impl RotoSession {
    pub fn new(
        provider: Arc<dyn RotoProvider>,
        cache_max_bytes: usize,
        tracker: RotoMemoryTracker,
        budget: MemoryBudget,
    ) -> Self {
        Self {
            provider,
            cache: RotoMatteCache::new(cache_max_bytes),
            tracker,
            budget,
        }
    }

    pub fn provider(&self) -> &Arc<dyn RotoProvider> {
        &self.provider
    }

    pub fn cache(&self) -> &RotoMatteCache {
        &self.cache
    }

    pub fn cache_mut(&mut self) -> &mut RotoMatteCache {
        &mut self.cache
    }

    pub fn tracker(&self) -> &RotoMemoryTracker {
        &self.tracker
    }

    /// Invalidates stale cached mattes for `media_id` whenever its prompt set changes.
    pub fn on_prompt_edited(&mut self, media_id: &str, prompts: &RotoPromptSet) -> usize {
        self.cache
            .invalidate_prompt_mismatch(media_id, prompts.deterministic_hash())
    }

    pub fn invalidate_media(&mut self, media_id: &str) -> usize {
        self.cache.invalidate_media(media_id)
    }

    /// Returns a cached matte or runs the provider under an RAII [`MemoryBudget`] reservation.
    pub fn segment_cached(
        &mut self,
        frame: &RotoFrameRef<'_>,
        prompts: &RotoPromptSet,
        cancel: &RotoCancelToken,
    ) -> Result<Arc<RotoMatte>, RotoError> {
        if cancel.is_cancelled() {
            return Err(RotoError::Cancelled);
        }
        frame.validate()?;
        let key = RotoCacheKey::new(
            frame.media_id,
            frame.frame,
            prompts,
            self.provider.model_id(),
        );
        if let Some(hit) = self.cache.get(&key) {
            return Ok(hit);
        }
        let needed = self
            .provider
            .estimated_memory_bytes(frame.width, frame.height);
        let _reservation = self.tracker.try_reserve(needed, &self.budget)?;
        let matte = self.provider.segment_frame(frame, prompts, cancel)?;
        matte.validate(frame.width, frame.height)?;
        let arc = Arc::new(matte);
        self.cache.insert(key, Arc::clone(&arc));
        Ok(arc)
    }

    /// Propagates across `frames`, serving cached frames directly and reserving inference memory
    /// only while uncached frames are actively computed.
    pub fn propagate_cached(
        &mut self,
        frames: &[RotoFrameRef<'_>],
        anchor_index: usize,
        prompts: &RotoPromptSet,
        cancel: &RotoCancelToken,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<(i64, Arc<RotoMatte>)>, RotoError> {
        if frames.is_empty() {
            return Ok(Vec::new());
        }
        if anchor_index >= frames.len() {
            return Err(RotoError::InvalidInput(format!(
                "anchor_index {anchor_index} out of bounds for {} frames",
                frames.len()
            )));
        }
        if cancel.is_cancelled() {
            return Err(RotoError::Cancelled);
        }
        for f in frames {
            f.validate()?;
        }

        let mut max_needed = 0u64;
        for f in frames {
            max_needed = max_needed.max(self.provider.estimated_memory_bytes(f.width, f.height));
        }
        let _reservation = self.tracker.try_reserve(max_needed, &self.budget)?;

        let computed = self
            .provider
            .propagate(frames, anchor_index, prompts, cancel, progress)?;

        let mut out = Vec::with_capacity(computed.len());
        for (frame_idx, matte) in computed {
            let media_id = frames
                .iter()
                .find(|f| f.frame == frame_idx)
                .map(|f| f.media_id)
                .unwrap_or(frames[anchor_index].media_id);
            let key = RotoCacheKey::new(media_id, frame_idx, prompts, self.provider.model_id());
            let arc = Arc::new(matte);
            self.cache.insert(key, Arc::clone(&arc));
            out.push((frame_idx, arc));
        }
        Ok(out)
    }
}

/// Deterministic FNV-1a 64-bit hasher shared across roto and inpaint cache keys.
pub(crate) struct Fnv1a64(u64);

impl Fnv1a64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    pub(crate) fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }

    pub(crate) fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    pub(crate) fn write_u8(&mut self, v: u8) {
        self.write_bytes(&[v]);
    }

    pub(crate) fn write_u64(&mut self, v: u64) {
        self.write_bytes(&v.to_le_bytes());
    }

    pub(crate) fn write_f32(&mut self, v: f32) {
        // Canonicalize -0.0 to +0.0 and NaN to a single bit pattern.
        let bits = if v == 0.0 {
            0.0f32.to_bits()
        } else if v.is_nan() {
            f32::NAN.to_bits()
        } else {
            v.to_bits()
        };
        self.write_bytes(&bits.to_le_bytes());
    }

    pub(crate) fn finish(self) -> u64 {
        self.0
    }
}

/// Local opt-in [`RotoProvider`] backed by `editor-vision`'s Apache-2.0 SAM 2.1 Hiera Tiny ONNX
/// sessions. Never downloads models automatically: if the model is not installed in `models_root`,
/// `segment_frame` returns [`RotoError::ModelMissing`].
pub struct Sam2LocalRotoProvider {
    models_root: PathBuf,
    runtime_dylib: PathBuf,
    manifest: &'static ModelManifest,
    budget: MemoryBudget,
    memory: SessionMemory,
    intra_threads: usize,
    session: Mutex<Option<Sam2OnnxSegmenter>>,
}

impl Sam2LocalRotoProvider {
    pub fn new(
        models_root: impl Into<PathBuf>,
        runtime_dylib: impl Into<PathBuf>,
        budget: MemoryBudget,
    ) -> Self {
        Self {
            models_root: models_root.into(),
            runtime_dylib: runtime_dylib.into(),
            manifest: &SAM2_HIERA_TINY,
            budget,
            memory: SessionMemory::default(),
            intra_threads: editor_vision::runtime::default_intra_threads(),
            session: Mutex::new(None),
        }
    }

    pub fn model_status(&self) -> ModelStatus {
        ModelStore::new(&self.models_root).status(self.manifest)
    }

    /// Drops any loaded ONNX sessions immediately so model weights return to the OS.
    pub fn unload(&self) {
        let mut guard = self
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = None;
    }
}

fn map_vision_err(e: VisionError, model_id: &str) -> RotoError {
    match e {
        VisionError::ModelMissing { model, .. } => RotoError::ModelMissing {
            model_id: model.to_owned(),
        },
        VisionError::OverBudget {
            needed_bytes,
            budget_bytes,
            ..
        } => RotoError::OverBudget {
            needed_bytes,
            budget_bytes,
        },
        VisionError::Cancelled => RotoError::Cancelled,
        other => RotoError::Provider(format!("{model_id}: {other}")),
    }
}

impl RotoProvider for Sam2LocalRotoProvider {
    fn id(&self) -> &str {
        "local-sam2-onnx"
    }

    fn model_id(&self) -> &str {
        self.manifest.id
    }

    fn estimated_memory_bytes(&self, width: u32, height: u32) -> u64 {
        sam2_reservation_bytes(self.manifest, width, height)
    }

    fn segment_frame(
        &self,
        frame: &RotoFrameRef<'_>,
        prompts: &RotoPromptSet,
        cancel: &RotoCancelToken,
    ) -> Result<RotoMatte, RotoError> {
        if cancel.is_cancelled() {
            return Err(RotoError::Cancelled);
        }
        frame.validate()?;
        if prompts.is_empty() {
            return Err(RotoError::InvalidInput(
                "SAM 2 segmentation requires at least one point, brush stroke, or box prompt"
                    .into(),
            ));
        }

        let store = ModelStore::new(&self.models_root);
        store
            .require(self.manifest)
            .map_err(|e| map_vision_err(e, self.manifest.id))?;
        if cancel.is_cancelled() {
            return Err(RotoError::Cancelled);
        }

        editor_vision::runtime::init_runtime(&self.runtime_dylib)
            .map_err(|e| map_vision_err(e, self.manifest.id))?;

        let mut points: Vec<Sam2Point> = prompts
            .points
            .iter()
            .map(|p| Sam2Point {
                x: p.x,
                y: p.y,
                label: match p.kind {
                    RotoPromptKind::Foreground => Sam2PromptLabel::Foreground,
                    RotoPromptKind::Background => Sam2PromptLabel::Background,
                },
            })
            .collect();
        // Sample representative control points along brush strokes for SAM 2 prompt encoding.
        for stroke in &prompts.strokes {
            let label = match stroke.kind {
                RotoPromptKind::Foreground => Sam2PromptLabel::Foreground,
                RotoPromptKind::Background => Sam2PromptLabel::Background,
            };
            let stride = (stroke.points.len() / 8).max(1);
            for &[x, y] in stroke.points.iter().step_by(stride) {
                points.push(Sam2Point { x, y, label });
            }
        }
        let boxes: Vec<Sam2Box> = prompts
            .boxes
            .iter()
            .map(|b| Sam2Box {
                x: b.x,
                y: b.y,
                width: b.width,
                height: b.height,
            })
            .collect();
        let post = Sam2PostProcessOptions {
            choke: prompts.choke,
            feather_px: prompts.feather_px,
            invert: prompts.invert,
        };

        let mut guard = self
            .session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_none() {
            let opened = Sam2OnnxSegmenter::open(
                &store,
                self.manifest,
                self.intra_threads,
                self.memory,
                self.budget.inference_bytes,
            )
            .map_err(|e| map_vision_err(e, self.manifest.id))?;
            *guard = Some(opened);
        }
        let Some(seg) = guard.as_mut() else {
            return Err(RotoError::Provider("SAM 2 session unavailable".into()));
        };
        let alpha = seg
            .segment_rgba8(
                frame.width,
                frame.height,
                frame.rgba8,
                &points,
                &boxes,
                post,
                &|| cancel.is_cancelled(),
            )
            .map_err(|e| map_vision_err(e, self.manifest.id))?;
        Ok(RotoMatte {
            width: frame.width,
            height: frame.height,
            alpha,
        })
    }
}
