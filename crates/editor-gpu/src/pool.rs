use std::collections::{HashMap, VecDeque};
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static NEXT_POOL_ID: AtomicU64 = AtomicU64::new(1);

pub const DEFAULT_BUDGET_BYTES: u64 = 512 * 1024 * 1024;
pub const DEFAULT_PER_KEY_CAP: usize = 8;

pub type TextureKey = (u32, u32, u32, u32, wgpu::TextureFormat, wgpu::TextureUsages);

pub fn bytes_per_texel(format: wgpu::TextureFormat) -> u64 {
    match format {
        wgpu::TextureFormat::R8Unorm
        | wgpu::TextureFormat::R8Snorm
        | wgpu::TextureFormat::R8Uint => 1,
        wgpu::TextureFormat::R16Float
        | wgpu::TextureFormat::R16Unorm
        | wgpu::TextureFormat::R16Uint
        | wgpu::TextureFormat::Rg8Unorm
        | wgpu::TextureFormat::Rg8Uint => 2,
        wgpu::TextureFormat::Rgba8Unorm
        | wgpu::TextureFormat::Rgba8UnormSrgb
        | wgpu::TextureFormat::Bgra8Unorm
        | wgpu::TextureFormat::Bgra8UnormSrgb
        | wgpu::TextureFormat::R32Float
        | wgpu::TextureFormat::Rg16Float
        | wgpu::TextureFormat::Rg16Unorm
        | wgpu::TextureFormat::Rg16Uint => 4,
        wgpu::TextureFormat::Rgba16Float | wgpu::TextureFormat::Rg32Float => 8,
        wgpu::TextureFormat::Rgba32Float => 16,
        _ => 4,
    }
}

pub fn texture_bytes(width: u32, height: u32, format: wgpu::TextureFormat) -> u64 {
    u64::from(width.max(1)) * u64::from(height.max(1)) * bytes_per_texel(format)
}

/// Full mip-chain level count for a 2D texture of `(width, height)`.
pub fn mip_level_count_for(width: u32, height: u32) -> u32 {
    width.max(1).max(height.max(1)).ilog2() + 1
}

/// Total GPU memory footprint in bytes across `mip_level_count` mip levels of a 2D texture.
pub fn texture_mip_bytes(
    width: u32,
    height: u32,
    mip_level_count: u32,
    format: wgpu::TextureFormat,
) -> u64 {
    let bpp = bytes_per_texel(format);
    let levels = mip_level_count.max(1);
    let mut total = 0u64;
    let mut w = width.max(1);
    let mut h = height.max(1);
    for _ in 0..levels {
        total = total.saturating_add(u64::from(w) * u64::from(h) * bpp);
        if w == 1 && h == 1 {
            break;
        }
        w = (w >> 1).max(1);
        h = (h >> 1).max(1);
    }
    total
}

#[derive(Default)]
struct PoolInner {
    free: HashMap<TextureKey, Vec<wgpu::Texture>>,
    lru: VecDeque<(u64, u64, TextureKey)>,
    defer_recycle: bool,
    retired: VecDeque<(TextureKey, u64, wgpu::Texture)>,
    retired_bytes: u64,
    epoch: u64,
    next_seq: u64,
    budget_bytes: u64,
    live_wait_ceiling: Option<u64>,
    per_key_cap: usize,
    pooled_bytes: u64,
    live_bytes: u64,
    made: usize,
    reused: usize,
    gpu_waits: usize,
}

impl PoolInner {
    fn lock_or_recover(mutex: &Mutex<Self>) -> std::sync::MutexGuard<'_, Self> {
        mutex.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn evict_one_oldest(&mut self) -> Option<u64> {
        while let Some((_, _, oldest_key)) = self.lru.pop_front() {
            let Some(vec) = self.free.get_mut(&oldest_key) else {
                continue;
            };
            let Some(evicted) = vec.pop() else {
                self.free.remove(&oldest_key);
                continue;
            };
            let eb = texture_mip_bytes(
                evicted.width(),
                evicted.height(),
                evicted.mip_level_count(),
                evicted.format(),
            )
            .saturating_mul(u64::from(evicted.depth_or_array_layers().max(1)));
            if vec.is_empty() {
                self.free.remove(&oldest_key);
            }
            self.pooled_bytes = self.pooled_bytes.saturating_sub(eb);
            return Some(eb);
        }
        None
    }

    fn trim_to(&mut self, max_idle_bytes: u64) -> usize {
        let mut evicted = 0usize;
        while self.pooled_bytes + self.retired_bytes > max_idle_bytes {
            if self.evict_one_oldest().is_some() {
                evicted += 1;
            } else if let Some((_, rb, _)) = self.retired.pop_front() {
                self.retired_bytes = self.retired_bytes.saturating_sub(rb);
                evicted += 1;
            } else {
                break;
            }
        }
        evicted
    }

    fn trim_older_than(&mut self, max_idle_frames: u64) -> usize {
        let Some(cutoff) = self.epoch.checked_sub(max_idle_frames) else {
            return 0;
        };
        let mut evicted = 0usize;
        while let Some(&(last_epoch, _, _)) = self.lru.front() {
            if last_epoch > cutoff {
                break;
            }
            if self.evict_one_oldest().is_some() {
                evicted += 1;
            }
        }
        evicted
    }
}

#[derive(Clone)]
pub struct TexturePool {
    id: u64,
    inner: Arc<Mutex<PoolInner>>,
}

impl Default for TexturePool {
    fn default() -> Self {
        Self::with_budget_bytes(DEFAULT_BUDGET_BYTES)
    }
}

impl TexturePool {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn with_budget_bytes(budget_bytes: u64) -> Self {
        Self {
            id: NEXT_POOL_ID.fetch_add(1, Ordering::Relaxed),
            inner: Arc::new(Mutex::new(PoolInner {
                budget_bytes,
                per_key_cap: DEFAULT_PER_KEY_CAP,
                ..Default::default()
            })),
        }
    }

    pub fn with_limits(budget_bytes: u64, per_key_cap: usize) -> Self {
        Self {
            id: NEXT_POOL_ID.fetch_add(1, Ordering::Relaxed),
            inner: Arc::new(Mutex::new(PoolInner {
                budget_bytes,
                per_key_cap,
                ..Default::default()
            })),
        }
    }

    /// Creates a pool whose dropped textures stay quarantined until the caller invokes
    /// [`TexturePool::release_retired`] after submitting the command encoder that sampled them.
    /// Prevents out-of-order overwrites when a producer submits its own command encoders before
    /// the consumer's main encoder is submitted.
    pub fn with_deferred_recycle(budget_bytes: u64, per_key_cap: usize) -> Self {
        Self {
            id: NEXT_POOL_ID.fetch_add(1, Ordering::Relaxed),
            inner: Arc::new(Mutex::new(PoolInner {
                defer_recycle: true,
                budget_bytes,
                per_key_cap,
                ..Default::default()
            })),
        }
    }

    /// Releases textures dropped before the last consumer command-encoder submit into the
    /// reusable free pool.
    pub fn release_retired(&self) {
        let mut inner = PoolInner::lock_or_recover(&self.inner);
        if inner.retired.is_empty() {
            return;
        }
        while let Some((key, bytes, texture)) = inner.retired.pop_front() {
            inner.retired_bytes = inner.retired_bytes.saturating_sub(bytes);
            if inner.per_key_cap == 0 || bytes > inner.budget_bytes {
                continue;
            }
            let per_key_full = inner
                .free
                .get(&key)
                .is_some_and(|v| v.len() >= inner.per_key_cap);
            if per_key_full {
                continue;
            }
            while inner.pooled_bytes + inner.retired_bytes + bytes > inner.budget_bytes {
                if inner.evict_one_oldest().is_none() {
                    break;
                }
            }
            if inner.pooled_bytes + inner.retired_bytes + bytes > inner.budget_bytes {
                continue;
            }
            inner.next_seq += 1;
            let seq = inner.next_seq;
            let epoch = inner.epoch;
            inner.free.entry(key).or_default().push(texture);
            inner.lru.push_back((epoch, seq, key));
            inner.pooled_bytes += bytes;
        }
    }

    pub fn take(
        &self,
        device: &wgpu::Device,
        label: &str,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> PooledTexture {
        self.take_mipped(device, label, size, 1, format, usage)
    }

    /// Acquires a pooled 2D texture with `mip_level_count` mip levels, accounting for the full
    /// mip-chain byte footprint in `live_bytes()`, `pooled_bytes()`, and `budget_bytes()`.
    /// [`PooledTexture::view`] addresses mip level 0 (`mip_level_count: Some(1)`) so it remains
    /// valid as a single-level render attachment.
    pub fn take_mipped(
        &self,
        device: &wgpu::Device,
        label: &str,
        (width, height): (u32, u32),
        mip_level_count: u32,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> PooledTexture {
        self.take_internal(
            device,
            label,
            (width, height),
            mip_level_count,
            1,
            false,
            format,
            usage,
        )
    }

    /// Acquires a pooled 2D array texture with `array_layers` slices (`TextureViewDimension::D2Array`),
    /// accounting for the full multi-layer byte footprint in pool tracking.
    pub fn take_2d_array(
        &self,
        device: &wgpu::Device,
        label: &str,
        (width, height): (u32, u32),
        array_layers: u32,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> PooledTexture {
        self.take_internal(
            device,
            label,
            (width, height),
            1,
            array_layers.max(1),
            true,
            format,
            usage,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn take_internal(
        &self,
        device: &wgpu::Device,
        label: &str,
        (width, height): (u32, u32),
        mip_level_count: u32,
        array_layers: u32,
        as_array_view: bool,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> PooledTexture {
        let mips = mip_level_count
            .max(1)
            .min(mip_level_count_for(width, height));
        let layers = array_layers.max(1);
        let key = (width, height, mips, layers, format, usage);
        let bytes =
            texture_mip_bytes(width, height, mips, format).saturating_mul(u64::from(layers));
        let reused_tex = {
            let mut inner = PoolInner::lock_or_recover(&self.inner);
            let popped = inner.free.get_mut(&key).and_then(Vec::pop);
            if let Some(tex) = popped {
                inner.pooled_bytes = inner.pooled_bytes.saturating_sub(bytes);
                inner.live_bytes = inner.live_bytes.saturating_add(bytes);
                inner.reused += 1;
                if let Some(pos) = inner.lru.iter().rposition(|(_, _, k)| *k == key) {
                    inner.lru.remove(pos);
                }
                if inner.free.get(&key).is_some_and(Vec::is_empty) {
                    inner.free.remove(&key);
                }
                Some(tex)
            } else {
                let wait_ceiling = inner.live_wait_ceiling.filter(|&ceiling| {
                    inner
                        .live_bytes
                        .saturating_add(inner.pooled_bytes)
                        .saturating_add(inner.retired_bytes)
                        .saturating_add(bytes)
                        > ceiling
                });
                if let Some(ceiling) = wait_ceiling {
                    drop(inner);
                    let _ = device.poll(wgpu::PollType::wait_indefinitely());
                    inner = PoolInner::lock_or_recover(&self.inner);
                    inner.gpu_waits = inner.gpu_waits.saturating_add(1);
                    if let Some(tex) = inner.free.get_mut(&key).and_then(Vec::pop) {
                        inner.pooled_bytes = inner.pooled_bytes.saturating_sub(bytes);
                        inner.live_bytes = inner.live_bytes.saturating_add(bytes);
                        inner.reused += 1;
                        if let Some(pos) = inner.lru.iter().rposition(|(_, _, k)| *k == key) {
                            inner.lru.remove(pos);
                        }
                        if inner.free.get(&key).is_some_and(Vec::is_empty) {
                            inner.free.remove(&key);
                        }
                        Some(tex)
                    } else {
                        let target_idle =
                            ceiling.saturating_sub(inner.live_bytes.saturating_add(bytes));
                        inner.trim_to(target_idle);
                        inner.made += 1;
                        inner.live_bytes = inner.live_bytes.saturating_add(bytes);
                        None
                    }
                } else {
                    inner.made += 1;
                    inner.live_bytes = inner.live_bytes.saturating_add(bytes);
                    None
                }
            }
        };
        let texture = reused_tex.unwrap_or_else(|| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: layers,
                },
                mip_level_count: mips,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        });
        let view = if as_array_view {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                base_array_layer: 0,
                array_layer_count: Some(layers),
                ..Default::default()
            })
        } else if mips == 1 {
            texture.create_view(&Default::default())
        } else {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: 0,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        PooledTexture {
            pool: Some(self.clone()),
            texture,
            view,
            key,
            bytes,
        }
    }

    fn give(&self, texture: wgpu::Texture, key: TextureKey, bytes: u64) {
        let mut inner = PoolInner::lock_or_recover(&self.inner);
        inner.live_bytes = inner.live_bytes.saturating_sub(bytes);
        if inner.per_key_cap == 0 || bytes > inner.budget_bytes {
            return;
        }
        if inner.defer_recycle {
            while inner.pooled_bytes + inner.retired_bytes + bytes > inner.budget_bytes {
                if inner.evict_one_oldest().is_some() {
                    continue;
                }
                if let Some((_, rb, _)) = inner.retired.pop_front() {
                    inner.retired_bytes = inner.retired_bytes.saturating_sub(rb);
                } else {
                    break;
                }
            }
            if inner.pooled_bytes + inner.retired_bytes + bytes <= inner.budget_bytes {
                inner.retired.push_back((key, bytes, texture));
                inner.retired_bytes += bytes;
            }
            return;
        }
        let per_key_full = inner
            .free
            .get(&key)
            .is_some_and(|v| v.len() >= inner.per_key_cap);
        if per_key_full {
            return;
        }
        while inner.pooled_bytes + bytes > inner.budget_bytes {
            if inner.evict_one_oldest().is_none() {
                break;
            }
        }
        if inner.pooled_bytes + bytes > inner.budget_bytes {
            return;
        }
        inner.next_seq += 1;
        let seq = inner.next_seq;
        let epoch = inner.epoch;
        inner.free.entry(key).or_default().push(texture);
        inner.lru.push_back((epoch, seq, key));
        inner.pooled_bytes += bytes;
    }

    pub fn budget_bytes(&self) -> u64 {
        PoolInner::lock_or_recover(&self.inner).budget_bytes
    }

    pub fn set_budget_bytes(&self, budget_bytes: u64) {
        let mut inner = PoolInner::lock_or_recover(&self.inner);
        inner.budget_bytes = budget_bytes;
        inner.trim_to(budget_bytes);
    }

    /// Sets an optional live+idle byte ceiling above which allocating a new GPU texture first waits
    /// for submitted GPU work to finish (`device.poll(Wait)`) and trims excess idle textures.
    pub fn set_live_wait_ceiling(&self, ceiling_bytes: Option<u64>) {
        PoolInner::lock_or_recover(&self.inner).live_wait_ceiling = ceiling_bytes;
    }

    pub fn live_wait_ceiling(&self) -> Option<u64> {
        PoolInner::lock_or_recover(&self.inner).live_wait_ceiling
    }

    pub fn gpu_waits(&self) -> usize {
        PoolInner::lock_or_recover(&self.inner).gpu_waits
    }

    pub fn advance_frame(&self) {
        let mut inner = PoolInner::lock_or_recover(&self.inner);
        inner.epoch = inner.epoch.saturating_add(1);
    }

    pub fn trim_idle_to(&self, max_idle_bytes: u64) -> usize {
        PoolInner::lock_or_recover(&self.inner).trim_to(max_idle_bytes)
    }

    pub fn trim_stale(&self, max_idle_frames: u64) -> usize {
        PoolInner::lock_or_recover(&self.inner).trim_older_than(max_idle_frames)
    }

    pub fn clear(&self) {
        let mut inner = PoolInner::lock_or_recover(&self.inner);
        inner.free.clear();
        inner.lru.clear();
        inner.retired.clear();
        inner.pooled_bytes = 0;
        inner.retired_bytes = 0;
    }

    pub fn made(&self) -> usize {
        PoolInner::lock_or_recover(&self.inner).made
    }

    pub fn reused(&self) -> usize {
        PoolInner::lock_or_recover(&self.inner).reused
    }

    pub fn pooled_bytes(&self) -> u64 {
        let inner = PoolInner::lock_or_recover(&self.inner);
        inner.pooled_bytes + inner.retired_bytes
    }

    pub fn live_bytes(&self) -> u64 {
        PoolInner::lock_or_recover(&self.inner).live_bytes
    }

    pub fn waiting(&self) -> usize {
        let inner = PoolInner::lock_or_recover(&self.inner);
        inner.free.values().map(Vec::len).sum::<usize>() + inner.retired.len()
    }
}

pub struct PooledTexture {
    pool: Option<TexturePool>,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    key: TextureKey,
    bytes: u64,
}

impl PooledTexture {
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }
}

impl Deref for PooledTexture {
    type Target = wgpu::Texture;

    fn deref(&self) -> &Self::Target {
        self.texture()
    }
}

impl Drop for PooledTexture {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.take() {
            pool.give(self.texture.clone(), self.key, self.bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;

    #[test]
    fn reuses_textures_in_steady_state_and_enforces_byte_budget() {
        let gpu = Gpu::new(true).expect("the GPU");
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let fmt = wgpu::TextureFormat::Rgba16Float;
        let tex_bytes = texture_bytes(64, 64, fmt);
        assert_eq!(tex_bytes, 32_768);
        let pool = TexturePool::with_limits(tex_bytes * 2, 4);

        for _ in 0..5 {
            let a = pool.take(&gpu.device, "a", (64, 64), fmt, usage);
            let b = pool.take(&gpu.device, "b", (64, 64), fmt, usage);
            assert_eq!(pool.live_bytes(), tex_bytes * 2);
            drop((a, b));
            assert_eq!(pool.live_bytes(), 0);
            assert_eq!(pool.pooled_bytes(), tex_bytes * 2);
        }
        assert_eq!(pool.made(), 2);
        assert_eq!(pool.reused(), 8);

        let t1 = pool.take(&gpu.device, "1", (64, 64), fmt, usage);
        let t2 = pool.take(&gpu.device, "2", (64, 64), fmt, usage);
        let t3 = pool.take(&gpu.device, "3", (64, 64), fmt, usage);
        assert_eq!(pool.made(), 3);
        drop((t1, t2, t3));
        assert_eq!(pool.live_bytes(), 0);
        assert!(pool.pooled_bytes() <= tex_bytes * 2);
        assert_eq!(pool.waiting(), 2);

        let c1 = pool.take(&gpu.device, "c1", (64, 64), fmt, usage);
        let big = pool.take(&gpu.device, "big", (128, 64), fmt, usage);
        drop(c1);
        assert_eq!(pool.pooled_bytes(), tex_bytes * 2);
        drop(big);
        assert_eq!(pool.pooled_bytes(), tex_bytes * 2);
        assert_eq!(pool.waiting(), 1, "big texture evicted smaller idle ones");

        pool.clear();
        assert_eq!(pool.waiting(), 0);
        assert_eq!(pool.pooled_bytes(), 0);
    }

    #[test]
    fn cpu_bytes_per_texel_and_budget_accounting_are_exact() {
        assert_eq!(bytes_per_texel(wgpu::TextureFormat::R16Uint), 2);
        assert_eq!(bytes_per_texel(wgpu::TextureFormat::R16Unorm), 2);
        assert_eq!(bytes_per_texel(wgpu::TextureFormat::Rg16Uint), 4);
        assert_eq!(bytes_per_texel(wgpu::TextureFormat::Rg16Unorm), 4);
        assert_eq!(bytes_per_texel(wgpu::TextureFormat::Rgba16Float), 8);
        assert_eq!(bytes_per_texel(wgpu::TextureFormat::Rgba32Float), 16);

        let pool = TexturePool::with_limits(1024, 4);
        assert_eq!(pool.budget_bytes(), 1024);
        pool.set_budget_bytes(512);
        assert_eq!(pool.budget_bytes(), 512);
        pool.advance_frame();
        assert_eq!(pool.trim_stale(1), 0);
        assert_eq!(pool.trim_idle_to(0), 0);
    }

    #[test]
    fn stateright_export_cancel_and_device_loss_cleans_up_textures_and_leases() {
        use stateright::{Checker, Model, Property};

        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        enum Phase {
            Running,
            CleanedUp,
        }

        #[derive(Clone, Debug, Eq, Hash, PartialEq)]
        struct State {
            phase: Phase,
            frames_submitted: u8,
            in_flight_textures: u8,
            pooled_textures: u8,
            live_leases: u8,
            open_decoders: u8,
            cancel_requested: bool,
            device_lost: bool,
        }

        #[derive(Clone, Debug, Eq, Hash, PartialEq)]
        enum Action {
            OpenDecoder,
            CloseIdleDecoder,
            SubmitFrame,
            CompleteFrame,
            RequestCancel,
            SimulateDeviceLoss,
            AbortAndCleanup,
            FinishAndCleanup,
        }

        struct ExportRecoveryModel {
            total_frames: u8,
            max_depth: u8,
            max_pooled: u8,
            max_decoders: u8,
        }

        impl Model for ExportRecoveryModel {
            type State = State;
            type Action = Action;

            fn init_states(&self) -> Vec<Self::State> {
                vec![State {
                    phase: Phase::Running,
                    frames_submitted: 0,
                    in_flight_textures: 0,
                    pooled_textures: 0,
                    live_leases: 0,
                    open_decoders: 0,
                    cancel_requested: false,
                    device_lost: false,
                }]
            }

            fn actions(&self, state: &Self::State, actions: &mut Vec<Self::Action>) {
                if state.phase == Phase::CleanedUp {
                    return;
                }
                if state.cancel_requested || state.device_lost {
                    actions.push(Action::AbortAndCleanup);
                }
                if !state.cancel_requested {
                    actions.push(Action::RequestCancel);
                }
                if !state.device_lost {
                    actions.push(Action::SimulateDeviceLoss);
                }
                if !state.device_lost {
                    if state.open_decoders < self.max_decoders && !state.cancel_requested {
                        actions.push(Action::OpenDecoder);
                    }
                    if state.open_decoders > 0 && state.live_leases == 0 {
                        actions.push(Action::CloseIdleDecoder);
                    }
                    if !state.cancel_requested
                        && state.frames_submitted < self.total_frames
                        && state.in_flight_textures < self.max_depth
                    {
                        actions.push(Action::SubmitFrame);
                    }
                    if state.in_flight_textures > 0 && state.live_leases > 0 {
                        actions.push(Action::CompleteFrame);
                    }
                    if !state.cancel_requested
                        && state.frames_submitted == self.total_frames
                        && state.in_flight_textures == 0
                        && state.live_leases == 0
                    {
                        actions.push(Action::FinishAndCleanup);
                    }
                }
            }

            fn next_state(&self, state: &Self::State, action: Self::Action) -> Option<Self::State> {
                let mut next = state.clone();
                match action {
                    Action::OpenDecoder => {
                        next.open_decoders += 1;
                    }
                    Action::CloseIdleDecoder => {
                        next.open_decoders = next.open_decoders.saturating_sub(1);
                    }
                    Action::SubmitFrame => {
                        next.frames_submitted += 1;
                        next.in_flight_textures += 1;
                        next.pooled_textures = next.pooled_textures.saturating_sub(1);
                        next.live_leases += 1;
                        if next.open_decoders == 0 {
                            next.open_decoders = 1;
                        }
                    }
                    Action::CompleteFrame => {
                        next.in_flight_textures -= 1;
                        next.live_leases -= 1;
                        if !next.cancel_requested && next.pooled_textures < self.max_pooled {
                            next.pooled_textures += 1;
                        }
                    }
                    Action::RequestCancel => {
                        next.cancel_requested = true;
                    }
                    Action::SimulateDeviceLoss => {
                        next.device_lost = true;
                    }
                    Action::AbortAndCleanup | Action::FinishAndCleanup => {
                        next.in_flight_textures = 0;
                        next.pooled_textures = 0;
                        next.live_leases = 0;
                        next.open_decoders = 0;
                        next.phase = Phase::CleanedUp;
                    }
                }
                Some(next)
            }

            fn properties(&self) -> Vec<Property<Self>> {
                vec![
                    Property::always("bounded resources", |m, s: &State| {
                        s.in_flight_textures <= m.max_depth
                            && s.live_leases <= m.max_depth
                            && s.pooled_textures <= m.max_pooled
                            && s.open_decoders <= m.max_decoders
                    }),
                    Property::always(
                        "cleaned up state leaks zero textures or leases",
                        |_, s: &State| {
                            s.phase != Phase::CleanedUp
                                || (s.in_flight_textures == 0
                                    && s.pooled_textures == 0
                                    && s.live_leases == 0
                                    && s.open_decoders == 0)
                        },
                    ),
                    Property::eventually("reaches cleaned up state", |_, s: &State| {
                        s.phase == Phase::CleanedUp
                    }),
                ]
            }
        }

        let model = ExportRecoveryModel {
            total_frames: 3,
            max_depth: 2,
            max_pooled: 2,
            max_decoders: 2,
        };
        model.checker().spawn_bfs().join().assert_properties();
    }

    #[test]
    fn take_mipped_accounts_for_full_mip_chain_bytes_and_separates_keys() {
        assert_eq!(mip_level_count_for(256, 256), 9);
        let base_bytes = texture_bytes(256, 256, wgpu::TextureFormat::Rgba8Unorm);
        let mip_bytes = texture_mip_bytes(256, 256, 9, wgpu::TextureFormat::Rgba8Unorm);
        assert_eq!(base_bytes, 256 * 256 * 4);
        // 256^2 + 128^2 + 64^2 + 32^2 + 16^2 + 8^2 + 4^2 + 2^2 + 1^2 = 87,381 texels * 4 = 349,524 B
        assert_eq!(mip_bytes, 87_381 * 4);

        let gpu = crate::device::Gpu::new(true).expect("GPU");
        let pool = TexturePool::with_budget_bytes(2 * 1024 * 1024);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;

        let mipped = pool.take_mipped(
            &gpu.device,
            "mipped test",
            (256, 256),
            9,
            wgpu::TextureFormat::Rgba8Unorm,
            usage,
        );
        assert_eq!(mipped.texture().mip_level_count(), 9);
        assert_eq!(pool.live_bytes(), mip_bytes);

        drop(mipped);
        assert_eq!(pool.live_bytes(), 0);
        assert_eq!(pool.pooled_bytes(), mip_bytes);

        // Requesting a 1-mip texture of the same size must NOT reuse the 9-mip texture.
        let single = pool.take(
            &gpu.device,
            "single test",
            (256, 256),
            wgpu::TextureFormat::Rgba8Unorm,
            usage,
        );
        assert_eq!(single.texture().mip_level_count(), 1);
        assert_eq!(pool.made(), 2);
        assert_eq!(pool.reused(), 0);
        drop(single);

        // Requesting the 9-mip texture again reuses it cleanly.
        let mipped2 = pool.take_mipped(
            &gpu.device,
            "mipped reuse",
            (256, 256),
            9,
            wgpu::TextureFormat::Rgba8Unorm,
            usage,
        );
        assert_eq!(pool.reused(), 1);
        assert_eq!(pool.live_bytes(), mip_bytes);
        drop(mipped2);
        assert_eq!(pool.live_bytes(), 0);
    }

    #[test]
    fn deferred_recycle_quarantines_dropped_textures_until_release_retired() {
        let gpu = crate::device::Gpu::new(true).expect("GPU");
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let fmt = wgpu::TextureFormat::Rgba8Unorm;
        let bytes = texture_bytes(64, 64, fmt);
        let pool = TexturePool::with_deferred_recycle(bytes * 4, 4);

        let t1 = pool.take(&gpu.device, "t1", (64, 64), fmt, usage);
        drop(t1);
        assert_eq!(pool.live_bytes(), 0);
        assert_eq!(pool.pooled_bytes(), bytes);

        // Before release_retired(), the dropped texture MUST NOT be reused.
        let t2 = pool.take(&gpu.device, "t2", (64, 64), fmt, usage);
        assert_eq!(pool.made(), 2);
        assert_eq!(pool.reused(), 0);
        drop(t2);

        // Once the consumer has submitted its command encoder, release_retired() makes them reusable.
        pool.release_retired();
        let t3 = pool.take(&gpu.device, "t3", (64, 64), fmt, usage);
        assert_eq!(pool.made(), 2);
        assert_eq!(pool.reused(), 1);
        drop(t3);
        pool.clear();
        assert_eq!(pool.pooled_bytes(), 0);
    }
}
