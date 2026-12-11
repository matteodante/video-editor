//! Pluggable mask-driven object / wire removal (`InpaintProvider`) parallel to
//! `ClipStageProvider` and `RotoProvider`.
//!
//! Downstream hosts plug in either a local ONNX/GPU inpainter or a remote cloud removal backend
//! behind one uniform trait, with deterministic mask-keyed caching, immediate cooperative
//! cancellation, and bounded [`MemoryBudget`] reservations.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ram_cache::MemoryBudget;
use crate::roto::{Fnv1a64, RotoCancelToken, RotoError, RotoMemoryTracker};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InpaintQuality {
    Draft,
    #[default]
    Balanced,
    High,
}

impl InpaintQuality {
    fn tag(self) -> u8 {
        match self {
            Self::Draft => 0,
            Self::Balanced => 1,
            Self::High => 2,
        }
    }
}

/// Borrowed frame and binary/soft removal mask handed to an [`InpaintProvider`].
#[derive(Clone, Copy, Debug)]
pub struct InpaintRequest<'a> {
    pub media_id: &'a str,
    pub frame: i64,
    pub width: u32,
    pub height: u32,
    pub rgba8: &'a [u8],
    /// Single-channel 8-bit removal mask (`> 0` marks pixels to synthesize/remove).
    pub mask_alpha: &'a [u8],
    pub quality: InpaintQuality,
    pub temporal_radius: u32,
}

impl InpaintRequest<'_> {
    pub fn validate(&self) -> Result<(), InpaintError> {
        if self.width == 0 || self.height == 0 {
            return Err(InpaintError::InvalidInput(
                "inpaint dimensions must be non-zero".into(),
            ));
        }
        let px = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or_else(|| InpaintError::InvalidInput("inpaint dimensions overflow".into()))?;
        let rgba_len = px
            .checked_mul(4)
            .ok_or_else(|| InpaintError::InvalidInput("inpaint buffer size overflow".into()))?;
        if self.rgba8.len() != rgba_len {
            return Err(InpaintError::InvalidInput(format!(
                "inpaint frame expects {rgba_len} RGBA8 bytes, got {}",
                self.rgba8.len()
            )));
        }
        if self.mask_alpha.len() != px {
            return Err(InpaintError::InvalidInput(format!(
                "inpaint mask expects {px} alpha bytes, got {}",
                self.mask_alpha.len()
            )));
        }
        Ok(())
    }

    pub fn deterministic_mask_hash(&self) -> u64 {
        let mut h = Fnv1a64::new();
        h.write_u64(u64::from(self.width));
        h.write_u64(u64::from(self.height));
        h.write_u8(self.quality.tag());
        h.write_u64(u64::from(self.temporal_radius));
        h.write_bytes(self.mask_alpha);
        h.finish()
    }
}

/// Repaired RGBA8 frame produced by an [`InpaintProvider`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InpaintResult {
    pub width: u32,
    pub height: u32,
    pub rgba8: Vec<u8>,
}

impl InpaintResult {
    pub fn byte_len(&self) -> usize {
        self.rgba8.len()
    }

    pub fn validate(&self, expected_width: u32, expected_height: u32) -> Result<(), InpaintError> {
        let expected = (expected_width as usize)
            .checked_mul(expected_height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| InpaintError::InvalidInput("inpaint dimensions overflow".into()))?;
        if self.width != expected_width
            || self.height != expected_height
            || self.rgba8.len() != expected
        {
            return Err(InpaintError::Provider(format!(
                "inpaint provider returned {}x{} ({} bytes), expected {}x{} ({expected} bytes)",
                self.width,
                self.height,
                self.rgba8.len(),
                expected_width,
                expected_height
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InpaintError {
    ProviderUnavailable(String),
    OverBudget {
        needed_bytes: u64,
        budget_bytes: u64,
    },
    Cancelled,
    InvalidInput(String),
    Provider(String),
}

impl fmt::Display for InpaintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProviderUnavailable(msg) => write!(f, "inpaint provider unavailable: {msg}"),
            Self::OverBudget {
                needed_bytes,
                budget_bytes,
            } => write!(
                f,
                "inpaint job needs {needed_bytes} bytes, over inference memory budget {budget_bytes} bytes"
            ),
            Self::Cancelled => f.write_str("inpaint job cancelled"),
            Self::InvalidInput(msg) => write!(f, "invalid inpaint input: {msg}"),
            Self::Provider(msg) => write!(f, "inpaint provider error: {msg}"),
        }
    }
}

impl std::error::Error for InpaintError {}

impl From<RotoError> for InpaintError {
    fn from(e: RotoError) -> Self {
        match e {
            RotoError::OverBudget {
                needed_bytes,
                budget_bytes,
            } => Self::OverBudget {
                needed_bytes,
                budget_bytes,
            },
            RotoError::Cancelled => Self::Cancelled,
            RotoError::InvalidInput(msg) => Self::InvalidInput(msg),
            RotoError::ModelMissing { model_id } => Self::ProviderUnavailable(model_id),
            RotoError::Provider(msg) => Self::Provider(msg),
        }
    }
}

/// Deterministic cache key for an inpainted frame.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InpaintCacheKey {
    pub media_id: String,
    pub frame: i64,
    pub mask_hash: u64,
    pub quality: InpaintQuality,
    pub provider_id: String,
}

impl InpaintCacheKey {
    pub fn from_request(req: &InpaintRequest<'_>, provider_id: impl Into<String>) -> Self {
        Self {
            media_id: req.media_id.to_owned(),
            frame: req.frame,
            mask_hash: req.deterministic_mask_hash(),
            quality: req.quality,
            provider_id: provider_id.into(),
        }
    }
}

/// Bounded LRU byte-budgeted cache for inpainted frames.
pub struct InpaintCache {
    max_bytes: usize,
    used_bytes: usize,
    entries: HashMap<InpaintCacheKey, Arc<InpaintResult>>,
    order: VecDeque<InpaintCacheKey>,
    hits: u64,
    misses: u64,
}

impl InpaintCache {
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

    pub fn hit_count(&self) -> u64 {
        self.hits
    }

    pub fn miss_count(&self) -> u64 {
        self.misses
    }

    pub fn get(&mut self, key: &InpaintCacheKey) -> Option<Arc<InpaintResult>> {
        if let Some(val) = self.entries.get(key).cloned() {
            self.hits += 1;
            self.touch(key);
            Some(val)
        } else {
            self.misses += 1;
            None
        }
    }

    pub fn insert(&mut self, key: InpaintCacheKey, result: Arc<InpaintResult>) {
        let size = result.byte_len();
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
        self.entries.insert(key, result);
    }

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

    pub fn invalidate_frame(&mut self, media_id: &str, frame: i64) -> usize {
        let mut evicted = 0;
        self.order.retain(|k| {
            if k.media_id == media_id && k.frame == frame {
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

    fn touch(&mut self, key: &InpaintCacheKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key)
            && let Some(item) = self.order.remove(pos)
        {
            self.order.push_back(item);
        }
    }
}

/// Transport-agnostic mask-driven object/wire removal stage trait.
pub trait InpaintProvider: Send + Sync {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    fn is_remote(&self) -> bool {
        false
    }
    fn estimated_memory_bytes(&self, width: u32, height: u32) -> u64;

    fn inpaint_frame(
        &self,
        req: &InpaintRequest<'_>,
        cancel: &RotoCancelToken,
    ) -> Result<InpaintResult, InpaintError>;

    fn inpaint_sequence(
        &self,
        frames: &[InpaintRequest<'_>],
        cancel: &RotoCancelToken,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<(i64, InpaintResult)>, InpaintError> {
        let total = frames.len();
        let mut out = Vec::with_capacity(total);
        for (i, req) in frames.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(InpaintError::Cancelled);
            }
            req.validate()?;
            let res = self.inpaint_frame(req, cancel)?;
            res.validate(req.width, req.height)?;
            out.push((req.frame, res));
            progress(i + 1, total);
        }
        Ok(out)
    }
}

/// Coordinator pairing an [`InpaintProvider`] with deterministic mask-keyed caching and
/// [`MemoryBudget`] enforcement.
pub struct InpaintSession {
    provider: Arc<dyn InpaintProvider>,
    cache: InpaintCache,
    tracker: RotoMemoryTracker,
    budget: MemoryBudget,
}

impl InpaintSession {
    pub fn new(
        provider: Arc<dyn InpaintProvider>,
        cache_max_bytes: usize,
        tracker: RotoMemoryTracker,
        budget: MemoryBudget,
    ) -> Self {
        Self {
            provider,
            cache: InpaintCache::new(cache_max_bytes),
            tracker,
            budget,
        }
    }

    pub fn provider(&self) -> &Arc<dyn InpaintProvider> {
        &self.provider
    }

    pub fn cache(&self) -> &InpaintCache {
        &self.cache
    }

    pub fn cache_mut(&mut self) -> &mut InpaintCache {
        &mut self.cache
    }

    pub fn tracker(&self) -> &RotoMemoryTracker {
        &self.tracker
    }

    pub fn invalidate_media(&mut self, media_id: &str) -> usize {
        self.cache.invalidate_media(media_id)
    }

    pub fn inpaint_cached(
        &mut self,
        req: &InpaintRequest<'_>,
        cancel: &RotoCancelToken,
    ) -> Result<Arc<InpaintResult>, InpaintError> {
        if cancel.is_cancelled() {
            return Err(InpaintError::Cancelled);
        }
        req.validate()?;
        let key = InpaintCacheKey::from_request(req, self.provider.id());
        if let Some(hit) = self.cache.get(&key) {
            return Ok(hit);
        }
        let needed = self.provider.estimated_memory_bytes(req.width, req.height);
        let _reservation = self.tracker.try_reserve(needed, &self.budget)?;
        let res = self.provider.inpaint_frame(req, cancel)?;
        res.validate(req.width, req.height)?;
        let arc = Arc::new(res);
        self.cache.insert(key, Arc::clone(&arc));
        Ok(arc)
    }

    pub fn inpaint_sequence_cached(
        &mut self,
        frames: &[InpaintRequest<'_>],
        cancel: &RotoCancelToken,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<(i64, Arc<InpaintResult>)>, InpaintError> {
        if frames.is_empty() {
            return Ok(Vec::new());
        }
        if cancel.is_cancelled() {
            return Err(InpaintError::Cancelled);
        }
        let mut max_needed = 0u64;
        for req in frames {
            req.validate()?;
            max_needed =
                max_needed.max(self.provider.estimated_memory_bytes(req.width, req.height));
        }
        let _reservation = self.tracker.try_reserve(max_needed, &self.budget)?;

        let total = frames.len();
        let mut out = Vec::with_capacity(total);
        for (i, req) in frames.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(InpaintError::Cancelled);
            }
            let key = InpaintCacheKey::from_request(req, self.provider.id());
            if let Some(hit) = self.cache.get(&key) {
                out.push((req.frame, hit));
                progress(i + 1, total);
                continue;
            }
            let res = self.provider.inpaint_frame(req, cancel)?;
            res.validate(req.width, req.height)?;
            let arc = Arc::new(res);
            self.cache.insert(key, Arc::clone(&arc));
            out.push((req.frame, arc));
            progress(i + 1, total);
        }
        Ok(out)
    }
}
