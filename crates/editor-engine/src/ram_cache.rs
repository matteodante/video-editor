//! Compressed in-memory RAM Preview cache for rendered BGRA8 viewport frames (D25 / After Effects style).
//!
//! Stores each frame as tightly packed planar Y'CbCr 4:2:0 (`1.5 bytes/pixel`, clamped full-range
//! BT.709 coefficients) keyed by frame index and visual fingerprint hash. Only the frames whose visual
//! fingerprint changed on an edit are invalidated; audio-only edits keep every cached video frame.

use std::collections::HashMap;

/// Default RAM Preview memory budget: 1.5 GiB.
pub const DEFAULT_RAM_CACHE_BYTES: usize = 1536 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvictPolicy {
    /// Evict any least-recently-used cached frame.
    Lru,
    /// Evict least-recently-used frames strictly outside `[start, end)`; refuse once only in-range frames remain.
    OutsideRange(usize, usize),
    /// Never evict any cached frame.
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertOutcome {
    Inserted,
    StaleHash,
    BudgetFull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RamPreviewState {
    #[default]
    Idle,
    Caching,
    Done,
    Full,
    Cancelled,
}

impl RamPreviewState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Caching => "caching",
            Self::Done => "done",
            Self::Full => "full",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RamCacheStatus {
    pub version: u64,
    pub ranges: Vec<(usize, usize)>,
    pub bytes: usize,
    pub max_bytes: usize,
    pub total_frames: usize,
    pub ram_preview_state: RamPreviewState,
    pub ram_preview_origin: usize,
    pub ram_preview_end: usize,
    pub ram_preview_cursor: usize,
}

struct CachedEntry {
    hash: u64,
    data: Vec<u8>,
    last_used: u64,
}

/// Byte size of one planar 4:2:0 frame (`width * height + 2 * ceil(width/2) * ceil(height/2)`).
pub fn ycbcr420_bytes(width: u32, height: u32) -> usize {
    let w = width as usize;
    let h = height as usize;
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    w * h + 2 * cw * ch
}

/// Converts BGRA8 (`B, G, R, A`) rows with `stride_bytes` into planar full-range BT.709 YCbCr 4:2:0.
pub fn encode_bgra_to_ycbcr420(
    bgra: &[u8],
    width: u32,
    height: u32,
    stride_bytes: usize,
) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let y_len = w * h;
    let c_len = cw * ch;
    let mut out = vec![0u8; y_len + 2 * c_len];
    let (y_plane, uv_planes) = out.split_at_mut(y_len);
    let (cb_plane, cr_plane) = uv_planes.split_at_mut(c_len);

    // BT.709 full-range integer approximations scaled by 256:
    // Y  = (  54*R + 183*G +  19*B + 128) >> 8
    // Cb = ( -29*R -  99*G + 128*B + 32896) >> 8
    // Cr = ( 128*R - 116*G -  12*B + 32896) >> 8
    for y in 0..h {
        let row = &bgra[y * stride_bytes..y * stride_bytes + w * 4];
        let y_row = &mut y_plane[y * w..(y + 1) * w];
        for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
            let b = px[0] as i32;
            let g = px[1] as i32;
            let r = px[2] as i32;
            y_row[x] = ((54 * r + 183 * g + 19 * b + 128) >> 8).clamp(0, 255) as u8;
        }
    }

    for cy in 0..ch {
        let y0 = cy * 2;
        let y1 = (y0 + 1).min(h - 1);
        let row0 = &bgra[y0 * stride_bytes..];
        let row1 = &bgra[y1 * stride_bytes..];
        let cb_row = &mut cb_plane[cy * cw..(cy + 1) * cw];
        let cr_row = &mut cr_plane[cy * cw..(cy + 1) * cw];
        for cx in 0..cw {
            let x0 = cx * 2;
            let x1 = (x0 + 1).min(w - 1);
            let p00 = &row0[x0 * 4..x0 * 4 + 4];
            let p01 = &row0[x1 * 4..x1 * 4 + 4];
            let p10 = &row1[x0 * 4..x0 * 4 + 4];
            let p11 = &row1[x1 * 4..x1 * 4 + 4];
            let b = (p00[0] as i32 + p01[0] as i32 + p10[0] as i32 + p11[0] as i32 + 2) >> 2;
            let g = (p00[1] as i32 + p01[1] as i32 + p10[1] as i32 + p11[1] as i32 + 2) >> 2;
            let r = (p00[2] as i32 + p01[2] as i32 + p10[2] as i32 + p11[2] as i32 + 2) >> 2;
            cb_row[cx] = ((-29 * r - 99 * g + 128 * b + 32896) >> 8).clamp(0, 255) as u8;
            cr_row[cx] = ((128 * r - 116 * g - 12 * b + 32896) >> 8).clamp(0, 255) as u8;
        }
    }

    out
}

/// Decodes planar full-range BT.709 YCbCr 4:2:0 into tightly packed BGRA8 (`width * height * 4`).
pub fn decode_ycbcr420_to_bgra(
    ycbcr: &[u8],
    width: u32,
    height: u32,
    out_bgra: &mut Vec<u8>,
) -> bool {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 {
        out_bgra.clear();
        return true;
    }
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    let y_len = w * h;
    let c_len = cw * ch;
    if ycbcr.len() < y_len + 2 * c_len {
        return false;
    }
    out_bgra.resize(w * h * 4, 255);
    let (y_plane, uv_planes) = ycbcr.split_at(y_len);
    let (cb_plane, cr_plane) = uv_planes.split_at(c_len);

    // BT.709 full-range inverse coefficients scaled by 256:
    // R = Y + (403 * (Cr - 128)) >> 8
    // G = Y - ( 48 * (Cb - 128) + 120 * (Cr - 128)) >> 8
    // B = Y + (475 * (Cb - 128)) >> 8
    for y in 0..h {
        let cy = y >> 1;
        let y_row = &y_plane[y * w..(y + 1) * w];
        let cb_row = &cb_plane[cy * cw..(cy + 1) * cw];
        let cr_row = &cr_plane[cy * cw..(cy + 1) * cw];
        let dst_row = &mut out_bgra[y * w * 4..(y + 1) * w * 4];
        for (x, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let cx = x >> 1;
            let luma = y_row[x] as i32;
            let cb = cb_row[cx] as i32 - 128;
            let cr = cr_row[cx] as i32 - 128;
            let r = (luma + ((403 * cr + 128) >> 8)).clamp(0, 255) as u8;
            let g = (luma - ((48 * cb + 120 * cr + 128) >> 8)).clamp(0, 255) as u8;
            let b = (luma + ((475 * cb + 128) >> 8)).clamp(0, 255) as u8;
            px[0] = b;
            px[1] = g;
            px[2] = r;
            px[3] = 255;
        }
    }
    true
}

/// Bounded RAM cache holding compressed BGRA viewport frames validated by per-frame hashes.
pub struct PreviewRamCache {
    width: u32,
    height: u32,
    hashes: Vec<u64>,
    entries: HashMap<usize, CachedEntry>,
    total_bytes: usize,
    max_bytes: usize,
    version: u64,
    clock: u64,
}

impl PreviewRamCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            width: 0,
            height: 0,
            hashes: Vec::new(),
            entries: HashMap::new(),
            total_bytes: 0,
            max_bytes,
            version: 0,
            clock: 0,
        }
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    pub fn total_frames(&self) -> usize {
        self.hashes.len()
    }

    pub fn bump_version(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    /// Updates resolution and visual frame hashes, retaining every cached frame whose size and hash still match.
    pub fn configure(&mut self, width: u32, height: u32, hashes: Vec<u64>) {
        if self.width != width || self.height != height {
            let had = !self.entries.is_empty() || self.hashes.len() != hashes.len();
            self.width = width;
            self.height = height;
            self.entries.clear();
            self.total_bytes = 0;
            self.hashes = hashes;
            if had || !self.hashes.is_empty() {
                self.bump_version();
            }
            return;
        }
        if self.hashes == hashes {
            return;
        }
        self.hashes = hashes;
        let len = self.hashes.len();
        self.entries.retain(|&frame, entry| {
            let valid = frame < len && self.hashes[frame] == entry.hash;
            if !valid {
                self.total_bytes = self.total_bytes.saturating_sub(entry.data.len());
            }
            valid
        });
        self.bump_version();
    }

    pub fn clear(&mut self) {
        if self.entries.is_empty() && self.total_bytes == 0 {
            return;
        }
        self.entries.clear();
        self.total_bytes = 0;
        self.bump_version();
    }

    pub fn hash_at(&self, frame: usize) -> Option<u64> {
        self.hashes.get(frame).copied()
    }

    pub fn is_cached(&self, frame: usize) -> bool {
        let Some(&expected) = self.hashes.get(frame) else {
            return false;
        };
        self.entries.get(&frame).is_some_and(|e| e.hash == expected)
    }

    pub fn is_full_for_frame(&self) -> bool {
        self.is_full_for_policy(EvictPolicy::Never)
    }

    pub fn is_full_for_policy(&self, policy: EvictPolicy) -> bool {
        if self.width == 0 || self.height == 0 {
            return true;
        }
        let needed = ycbcr420_bytes(self.width, self.height);
        if needed > self.max_bytes {
            return true;
        }
        if self.total_bytes.saturating_add(needed) <= self.max_bytes {
            return false;
        }
        match policy {
            EvictPolicy::Lru => false,
            EvictPolicy::Never => true,
            EvictPolicy::OutsideRange(start, end) => {
                let evictable_bytes: usize = self
                    .entries
                    .iter()
                    .filter(|(f, _)| **f < start || **f >= end)
                    .map(|(_, e)| e.data.len())
                    .sum();
                self.total_bytes
                    .saturating_sub(evictable_bytes)
                    .saturating_add(needed)
                    > self.max_bytes
            }
        }
    }

    pub fn get_into(&mut self, frame: usize, out_bgra: &mut Vec<u8>) -> bool {
        let Some(&expected) = self.hashes.get(frame) else {
            return false;
        };
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        let Some(entry) = self.entries.get_mut(&frame) else {
            return false;
        };
        if entry.hash != expected {
            return false;
        }
        entry.last_used = tick;
        decode_ycbcr420_to_bgra(&entry.data, self.width, self.height, out_bgra)
    }

    /// Inserts an encoded YCbCr 4:2:0 frame if its `hash` matches the current visual hash for `frame`.
    /// Evicts existing frames according to `policy` when needed to fit within `max_bytes`.
    pub fn insert_encoded(
        &mut self,
        frame: usize,
        hash: u64,
        data: Vec<u8>,
        policy: EvictPolicy,
    ) -> InsertOutcome {
        if self.hashes.get(frame) != Some(&hash) {
            return InsertOutcome::StaleHash;
        }
        let new_bytes = data.len();
        if new_bytes > self.max_bytes {
            return InsertOutcome::BudgetFull;
        }
        if let Some(prev) = self.entries.remove(&frame) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.data.len());
        }
        if self.total_bytes.saturating_add(new_bytes) > self.max_bytes {
            match policy {
                EvictPolicy::Never => return InsertOutcome::BudgetFull,
                EvictPolicy::OutsideRange(start, end) => {
                    let evictable_bytes: usize = self
                        .entries
                        .iter()
                        .filter(|(k, _)| **k < start || **k >= end)
                        .map(|(_, e)| e.data.len())
                        .sum();
                    if self
                        .total_bytes
                        .saturating_sub(evictable_bytes)
                        .saturating_add(new_bytes)
                        > self.max_bytes
                    {
                        return InsertOutcome::BudgetFull;
                    }
                    while self.total_bytes.saturating_add(new_bytes) > self.max_bytes {
                        let victim = self
                            .entries
                            .iter()
                            .filter(|(k, _)| **k < start || **k >= end)
                            .min_by_key(|(_, e)| e.last_used)
                            .map(|(&k, _)| k);
                        let Some(k) = victim else {
                            break;
                        };
                        if let Some(removed) = self.entries.remove(&k) {
                            self.total_bytes = self.total_bytes.saturating_sub(removed.data.len());
                        }
                    }
                }
                EvictPolicy::Lru => {
                    while self.total_bytes.saturating_add(new_bytes) > self.max_bytes {
                        let victim = self
                            .entries
                            .iter()
                            .min_by_key(|(_, e)| e.last_used)
                            .map(|(&k, _)| k);
                        let Some(k) = victim else {
                            break;
                        };
                        if let Some(removed) = self.entries.remove(&k) {
                            self.total_bytes = self.total_bytes.saturating_sub(removed.data.len());
                        }
                    }
                }
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.total_bytes += new_bytes;
        self.entries.insert(
            frame,
            CachedEntry {
                hash,
                data,
                last_used: self.clock,
            },
        );
        self.bump_version();
        InsertOutcome::Inserted
    }

    /// Returns coalesced sorted `[start, end)` ranges of valid cached frames.
    pub fn cached_ranges(&self) -> Vec<(usize, usize)> {
        let mut frames: Vec<usize> = self
            .entries
            .iter()
            .filter_map(|(&f, e)| (self.hashes.get(f) == Some(&e.hash)).then_some(f))
            .collect();
        if frames.is_empty() {
            return Vec::new();
        }
        frames.sort_unstable();
        let mut ranges = Vec::new();
        let mut start = frames[0];
        let mut end = start + 1;
        for f in frames.into_iter().skip(1) {
            if f == end {
                end += 1;
            } else {
                ranges.push((start, end));
                start = f;
                end = f + 1;
            }
        }
        ranges.push((start, end));
        ranges
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ycbcr420_round_trip_handles_even_and_odd_dimensions() {
        for (w, h) in [(8u32, 8u32), (11u32, 7u32)] {
            let stride = (w as usize * 4).div_ceil(256) * 256;
            let mut src = vec![0u8; stride * h as usize];
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p = y * stride + x * 4;
                    // Smooth ramp within 0..=255 (no modulo-256 wrap discontinuity inside a 2x2 block)
                    src[p] = (20 + x * 12 + y * 10) as u8;
                    src[p + 1] = (30 + x * 8 + y * 14) as u8;
                    src[p + 2] = (40 + x * 14 + y * 6) as u8;
                    src[p + 3] = 255;
                }
            }
            let encoded = encode_bgra_to_ycbcr420(&src, w, h, stride);
            assert_eq!(encoded.len(), ycbcr420_bytes(w, h));
            let mut decoded = Vec::new();
            assert!(decode_ycbcr420_to_bgra(&encoded, w, h, &mut decoded));
            assert_eq!(decoded.len(), (w * h * 4) as usize);
            // Verify BT.709 YCbCr 4:2:0 round-trip accuracy across smooth luma and chroma gradients
            let y_diff: i32 = (0..h as usize)
                .flat_map(|y| {
                    let src_ref = &src;
                    let dec_ref = &decoded;
                    (0..w as usize).map(move |x| {
                        let s = &src_ref[y * stride + x * 4..];
                        let d = &dec_ref[(y * w as usize + x) * 4..];
                        let sy = 54 * s[2] as i32 + 183 * s[1] as i32 + 19 * s[0] as i32;
                        let dy = 54 * d[2] as i32 + 183 * d[1] as i32 + 19 * d[0] as i32;
                        (sy - dy).abs() >> 8
                    })
                })
                .max()
                .unwrap_or(0);
            assert!(y_diff <= 4, "max luma drift {y_diff} for {w}x{h}");
        }
    }

    #[test]
    fn partial_invalidation_range_coalescing_and_full_budget_behave_cleanly() {
        let frame_bytes = ycbcr420_bytes(8, 8);
        let mut cache = PreviewRamCache::new(frame_bytes * 3);
        cache.configure(8, 8, vec![10, 10, 20, 20, 30]);
        let dummy = vec![128u8; frame_bytes];

        assert_eq!(
            cache.insert_encoded(0, 10, dummy.clone(), EvictPolicy::Never),
            InsertOutcome::Inserted
        );
        assert_eq!(
            cache.insert_encoded(1, 10, dummy.clone(), EvictPolicy::Never),
            InsertOutcome::Inserted
        );
        assert_eq!(
            cache.insert_encoded(3, 20, dummy.clone(), EvictPolicy::Never),
            InsertOutcome::Inserted
        );
        // 4th insert without eviction must fail with BudgetFull (budget = 3 frames)
        assert_eq!(
            cache.insert_encoded(4, 30, dummy.clone(), EvictPolicy::Never),
            InsertOutcome::BudgetFull
        );
        // Stale hash returns StaleHash rather than BudgetFull
        assert_eq!(
            cache.insert_encoded(4, 999, dummy.clone(), EvictPolicy::Never),
            InsertOutcome::StaleHash
        );
        assert_eq!(cache.cached_ranges(), vec![(0, 2), (3, 4)]);

        // Reconfigure where only frame 1's hash changed: frames 0 and 3 remain cached
        cache.configure(8, 8, vec![10, 99, 20, 20, 30]);
        assert!(cache.is_cached(0));
        assert!(!cache.is_cached(1));
        assert!(cache.is_cached(3));
        assert_eq!(cache.cached_ranges(), vec![(0, 1), (3, 4)]);

        // LRU eviction works when EvictPolicy::Lru is used
        assert_eq!(
            cache.insert_encoded(2, 20, dummy.clone(), EvictPolicy::Lru),
            InsertOutcome::Inserted
        );
        assert_eq!(
            cache.insert_encoded(4, 30, dummy, EvictPolicy::Lru),
            InsertOutcome::Inserted
        );
        assert_eq!(cache.total_bytes(), frame_bytes * 3);
    }

    #[test]
    fn outside_range_evicts_prior_frames_but_preserves_target_span() {
        let frame_bytes = ycbcr420_bytes(8, 8);
        let mut cache = PreviewRamCache::new(frame_bytes * 3);
        let hashes = vec![1u64; 25];
        cache.configure(8, 8, hashes);
        let dummy = vec![128u8; frame_bytes];

        // Fill cache with stale pre-origin frames 0, 1, 2
        assert_eq!(
            cache.insert_encoded(0, 1, dummy.clone(), EvictPolicy::Lru),
            InsertOutcome::Inserted
        );
        assert_eq!(
            cache.insert_encoded(1, 1, dummy.clone(), EvictPolicy::Lru),
            InsertOutcome::Inserted
        );
        assert_eq!(
            cache.insert_encoded(2, 1, dummy.clone(), EvictPolicy::Lru),
            InsertOutcome::Inserted
        );
        assert!(cache.is_full_for_frame());

        // Building RAM Preview for [10, 20) can evict 0, 1, 2
        let policy = EvictPolicy::OutsideRange(10, 20);
        assert!(!cache.is_full_for_policy(policy));
        assert_eq!(
            cache.insert_encoded(10, 1, dummy.clone(), policy),
            InsertOutcome::Inserted
        );
        assert_eq!(
            cache.insert_encoded(11, 1, dummy.clone(), policy),
            InsertOutcome::Inserted
        );
        assert_eq!(
            cache.insert_encoded(12, 1, dummy.clone(), policy),
            InsertOutcome::Inserted
        );
        assert!(!cache.is_cached(0));
        assert!(!cache.is_cached(1));
        assert!(!cache.is_cached(2));

        // Once only in-range frames remain, capacity reports full and 13 is refused without evicting 10..=12
        assert!(cache.is_full_for_policy(policy));
        assert_eq!(
            cache.insert_encoded(13, 1, dummy, policy),
            InsertOutcome::BudgetFull
        );
        assert!(cache.is_cached(10));
        assert!(cache.is_cached(11));
        assert!(cache.is_cached(12));
    }
}
