use std::collections::HashMap;

const MIB: usize = 1024 * 1024;
const GIB: u64 = 1024 * 1024 * 1024;

/// Conservative default RAM preview cache ceiling (512 MiB, <= 768 MiB).
const CONSERVATIVE_RAM_CACHE_BYTES: usize = 512 * MIB;

/// Explicit memory ceilings for playback, decode, and GPU pooling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryBudget {
    /// Ceiling for the YCbCr420 RAM preview cache in bytes.
    pub ram_cache_bytes: usize,
    /// Ceiling for decoded linear GPU frame cache in `Videos`.
    pub video_frame_cache_bytes: usize,
    /// Maximum concurrent open decoders in `Videos` during playback.
    pub max_decoders: usize,
    /// Maximum concurrent open decoders in `Videos` during export. Each overlapping video layer needs its own: with
    /// fewer, every frame (and every 3D motion-blur sample) reopens and seeks them. Idle ones close after
    /// `export_idle_decoder_frames`, so a plain cut never holds more than it shows.
    pub export_max_decoders: usize,
    /// Maximum hardware decoder surfaces retained outside the decoder (`extra_hw_frames`).
    pub decoder_surface_cap: usize,
    /// Idle `TexturePool` byte ceiling during playback.
    pub texture_pool_bytes: u64,
    /// Idle `TexturePool` byte ceiling during export.
    pub export_texture_pool_bytes: u64,
    /// Retired frames before closing idle decoders during playback.
    pub idle_decoder_frames: Option<usize>,
    /// Retired frames before closing idle decoders during export.
    pub export_idle_decoder_frames: usize,
    /// Decoded GPU linear frame cache budget during export.
    pub export_frame_cache_bytes: usize,
    /// Ceiling for one loaded inference model (weights, a prepacked copy and its working set).
    pub inference_bytes: u64,
    /// Memory a local transcription may reserve (the model's measured peak plus its decoded audio). On 16 GB hosts
    /// it is 1.25 GB, above `inference_bytes`, so Whisper base (measured peak 1.18 GB on Apple M4) fits.
    pub transcription_bytes: u64,
}

/// 1.25 GB, the transcription reservation granted on 16 GB hosts.
const TRANSCRIPTION_MID_BYTES: u64 = 1_250_000_000;

/// Total RAM of this machine where the platform reports it without native calls (`sysctl hw.memsize` on macOS);
/// `None` elsewhere, which leaves [`MemoryBudget::default`] in force.
pub fn host_ram_bytes() -> Option<u64> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()?;
    String::from_utf8(out.stdout).ok()?.trim().parse().ok()
}

impl Default for MemoryBudget {
    fn default() -> Self {
        Self {
            ram_cache_bytes: CONSERVATIVE_RAM_CACHE_BYTES,
            video_frame_cache_bytes: 192 * MIB,
            max_decoders: 5,
            export_max_decoders: 12,
            decoder_surface_cap: 2,
            texture_pool_bytes: (320 * MIB) as u64,
            export_texture_pool_bytes: (384 * MIB) as u64,
            idle_decoder_frames: Some(24),
            export_idle_decoder_frames: 1,
            export_frame_cache_bytes: 0,
            inference_bytes: 1024 * MIB as u64,
            transcription_bytes: TRANSCRIPTION_MID_BYTES,
        }
    }
}

impl MemoryBudget {
    /// Derives bounded memory ceilings from host system RAM and/or GPU VRAM / unified working-set bytes.
    pub fn for_host_bytes(total_ram_bytes: Option<u64>, vram_bytes: Option<u64>) -> Self {
        let constrained_low = total_ram_bytes.is_some_and(|r| r <= 8 * GIB)
            || vram_bytes.is_some_and(|v| v <= 6 * GIB);
        if constrained_low {
            return Self {
                ram_cache_bytes: 256 * MIB,
                video_frame_cache_bytes: 64 * MIB,
                max_decoders: 3,
                export_max_decoders: 4,
                decoder_surface_cap: 1,
                texture_pool_bytes: (192 * MIB) as u64,
                export_texture_pool_bytes: (256 * MIB) as u64,
                idle_decoder_frames: Some(12),
                export_idle_decoder_frames: 1,
                export_frame_cache_bytes: 0,
                inference_bytes: 768 * MIB as u64,
                transcription_bytes: 768 * MIB as u64,
            };
        }

        // 8 GB discrete VRAM or 16 GB Apple Silicon unified memory (~10.7 GB recommended working set).
        let constrained_mid = total_ram_bytes.is_some_and(|r| r <= 16 * GIB)
            || vram_bytes.is_some_and(|v| v <= 11 * GIB);
        if constrained_mid {
            return Self {
                ram_cache_bytes: 384 * MIB,
                video_frame_cache_bytes: 128 * MIB,
                max_decoders: 4,
                export_max_decoders: 12,
                decoder_surface_cap: 2,
                texture_pool_bytes: (256 * MIB) as u64,
                export_texture_pool_bytes: (384 * MIB) as u64,
                idle_decoder_frames: Some(20),
                export_idle_decoder_frames: 1,
                export_frame_cache_bytes: 0,
                inference_bytes: 1024 * MIB as u64,
                transcription_bytes: TRANSCRIPTION_MID_BYTES,
            };
        }

        if total_ram_bytes.is_some() || vram_bytes.is_some() {
            return Self {
                ram_cache_bytes: 768 * MIB,
                video_frame_cache_bytes: 256 * MIB,
                max_decoders: 6,
                export_max_decoders: 16,
                decoder_surface_cap: 2,
                texture_pool_bytes: (384 * MIB) as u64,
                export_texture_pool_bytes: (384 * MIB) as u64,
                idle_decoder_frames: Some(30),
                export_idle_decoder_frames: 1,
                export_frame_cache_bytes: 0,
                inference_bytes: 2048 * MIB as u64,
                transcription_bytes: 2048 * MIB as u64,
            };
        }

        Self::default()
    }

    /// The tier for this machine's RAM (see [`host_ram_bytes`]).
    pub fn for_this_host() -> Self {
        Self::for_host_bytes(host_ram_bytes(), None)
    }

    /// Scales sub-budgets around a target RAM preview cache ceiling.
    pub fn from_ceiling_bytes(ram_cache_bytes: usize) -> Self {
        let clamped_ram = ram_cache_bytes.min(768 * MIB);
        let mut budget = if clamped_ram <= 256 * MIB {
            Self::for_host_bytes(Some(8 * GIB), None)
        } else if clamped_ram <= 512 * MIB {
            Self::for_host_bytes(Some(16 * GIB), None)
        } else {
            Self::for_host_bytes(Some(32 * GIB), Some(16 * GIB))
        };
        budget.ram_cache_bytes = clamped_ram;
        budget
    }

    /// Adapts ceilings to the active GPU adapter / unified memory host.
    pub fn for_gpu(gpu: &editor_gpu::device::Gpu) -> Self {
        Self::for_host_bytes(None, gpu.memory_budget_hint_bytes())
    }

    /// Sizes the export texture pool's idle budget and GPU-wait live ceiling for `project` at
    /// `export_size`: retains at least one target plus two compositing accumulators for the
    /// largest nested composition canvas (plus root accumulators) within a safe memory ceiling,
    /// so large nested textures are reused across frames instead of dropped and recreated per frame.
    pub fn export_pool_budget_for_project(
        self,
        project: &editor_core::project::Project,
        export_size: (u32, u32),
        canvas_format: wgpu::TextureFormat,
        gpu_memory_hint: Option<u64>,
    ) -> (u64, u64) {
        let sx = f64::from(export_size.0.max(1)) / f64::from(project.width.max(1));
        let sy = f64::from(export_size.1.max(1)) / f64::from(project.height.max(1));
        let max_side = editor_core::timeline::precomp::MAX_NESTED_CANVAS as u32;
        let mut largest_nested: Option<(u32, u32)> = None;
        let mut largest_area = 0u64;
        for comp in project.compositions.values() {
            let nw = ((comp.width * sx).round().max(2.0) as u32).min(max_side);
            let nh = ((comp.height * sy).round().max(2.0) as u32).min(max_side);
            let area = u64::from(nw).saturating_mul(u64::from(nh));
            if area > largest_area {
                largest_area = area;
                largest_nested = Some((nw, nh));
            }
        }

        let root_accum = editor_gpu::compositing::Compositor::accumulator_bytes(export_size);
        let root_working = if project.color_management.is_some() {
            editor_gpu::pool::texture_bytes(export_size.0, export_size.1, canvas_format)
        } else {
            0
        };
        let scratch_headroom = (64 * MIB) as u64;
        let desired = if let Some(nested) = largest_nested {
            let nested_target = editor_gpu::pool::texture_bytes(nested.0, nested.1, canvas_format);
            let nested_accum = editor_gpu::compositing::Compositor::accumulator_bytes(nested);
            self.export_texture_pool_bytes.max(
                nested_target
                    .saturating_add(nested_accum)
                    .saturating_add(root_accum)
                    .saturating_add(root_working)
                    .saturating_add(scratch_headroom),
            )
        } else {
            self.export_texture_pool_bytes.max(
                root_accum
                    .saturating_add(root_working)
                    .saturating_add(scratch_headroom),
            )
        };

        let host_mem = gpu_memory_hint.or_else(host_ram_bytes);
        let cap = if host_mem.is_some_and(|m| m <= 8 * GIB) {
            (1024 * MIB) as u64
        } else if host_mem.is_some_and(|m| m > 16 * GIB) {
            (2048 * MIB) as u64
        } else {
            (1536 * MIB) as u64
        };
        // Keep `idle_budget` strictly below `live_wait_ceiling` (= `cap`) when `desired >= cap`
        // so full idle reuse headroom never forces in-flight encoder frames to drain to 0.
        let idle_cap = cap
            .saturating_sub(scratch_headroom)
            .max(self.export_texture_pool_bytes);
        let idle_budget = desired.min(idle_cap).max(self.export_texture_pool_bytes);
        let live_wait_ceiling = cap.max(idle_budget);
        (idle_budget, live_wait_ceiling)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvictPolicy {
    Lru,
    OutsideRange(usize, usize),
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

pub fn ycbcr420_bytes(width: u32, height: u32) -> usize {
    let w = width as usize;
    let h = height as usize;
    let cw = w.div_ceil(2);
    let ch = h.div_ceil(2);
    w * h + 2 * cw * ch
}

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
        self.entries.shrink_to_fit();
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
    fn memory_budget_scales_conservatively_across_host_tiers() {
        let low = MemoryBudget::for_host_bytes(Some(8 * GIB), Some(6 * GIB));
        assert!(low.ram_cache_bytes <= 256 * MIB);
        assert!(low.max_decoders <= 4);
        assert!((3..=4).contains(&low.export_max_decoders));

        let mid_vram = MemoryBudget::for_host_bytes(None, Some(8 * GIB));
        assert!((256 * MIB..=512 * MIB).contains(&mid_vram.ram_cache_bytes));
        assert!(mid_vram.texture_pool_bytes <= 256 * MIB as u64);
        assert!(
            mid_vram.export_max_decoders >= 8,
            "overlapping layers must not reopen their files on every frame"
        );

        let mid_unified = MemoryBudget::for_host_bytes(Some(16 * GIB), Some(10 * GIB));
        assert!((256 * MIB..=512 * MIB).contains(&mid_unified.ram_cache_bytes));

        let high = MemoryBudget::for_host_bytes(Some(32 * GIB), Some(16 * GIB));
        assert!(high.ram_cache_bytes <= 768 * MIB);
        assert!(high.ram_cache_bytes > mid_vram.ram_cache_bytes);

        let default_budget = MemoryBudget::default();
        assert!(default_budget.ram_cache_bytes <= 768 * MIB);
    }

    #[test]
    fn export_pool_budget_keeps_live_wait_ceiling_above_idle_budget_when_desired_exceeds_cap() {
        let doc = serde_json::json!({
            "schemaVersion": editor_core::project::SCHEMA_VERSION,
            "id": "huge-nested",
            "name": "Huge Nested",
            "metadata": { "width": 3840, "height": 2160, "fps": 30, "workingFormat": "float32" },
            "timeline": {
                "tracks": [],
                "items": [],
                "transitions": [],
                "keyframes": [],
                "compositions": [{
                    "id": "big",
                    "name": "Big 8K",
                    "fps": 30,
                    "width": 7680,
                    "height": 4320,
                    "durationInFrames": 30,
                    "tracks": [],
                    "items": [],
                    "transitions": [],
                    "keyframes": []
                }]
            }
        })
        .to_string();
        let project = editor_core::project::Project::parse(&doc).expect("parse");
        for (ram, cap_mib) in [(8 * GIB, 1024u64), (16 * GIB, 1536), (32 * GIB, 2048)] {
            let budget = MemoryBudget::for_host_bytes(Some(ram), Some(ram));
            let (idle, live_ceiling) = budget.export_pool_budget_for_project(
                &project,
                (3840, 2160),
                wgpu::TextureFormat::Rgba32Float,
                Some(ram),
            );
            assert_eq!(live_ceiling, cap_mib * MIB as u64);
            assert!(
                idle < live_ceiling,
                "idle_budget ({idle}) must stay strictly below live_wait_ceiling ({live_ceiling}) to avoid serializing export pipelining"
            );
        }
    }

    #[test]
    fn ycbcr420_round_trip_handles_even_and_odd_dimensions() {
        for (w, h) in [(8u32, 8u32), (11u32, 7u32)] {
            let stride = (w as usize * 4).div_ceil(256) * 256;
            let mut src = vec![0u8; stride * h as usize];
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p = y * stride + x * 4;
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
        assert_eq!(
            cache.insert_encoded(4, 30, dummy.clone(), EvictPolicy::Never),
            InsertOutcome::BudgetFull
        );
        assert_eq!(
            cache.insert_encoded(4, 999, dummy.clone(), EvictPolicy::Never),
            InsertOutcome::StaleHash
        );
        assert_eq!(cache.cached_ranges(), vec![(0, 2), (3, 4)]);

        cache.configure(8, 8, vec![10, 99, 20, 20, 30]);
        assert!(cache.is_cached(0));
        assert!(!cache.is_cached(1));
        assert!(cache.is_cached(3));
        assert_eq!(cache.cached_ranges(), vec![(0, 1), (3, 4)]);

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
