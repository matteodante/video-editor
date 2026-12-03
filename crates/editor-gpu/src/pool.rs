use std::collections::{HashMap, VecDeque};
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static NEXT_POOL_ID: AtomicU64 = AtomicU64::new(1);

pub const DEFAULT_BUDGET_BYTES: u64 = 512 * 1024 * 1024;
pub const DEFAULT_PER_KEY_CAP: usize = 8;

pub type TextureKey = (u32, u32, wgpu::TextureFormat, wgpu::TextureUsages);

pub fn bytes_per_texel(format: wgpu::TextureFormat) -> u64 {
    match format {
        wgpu::TextureFormat::R8Unorm
        | wgpu::TextureFormat::R8Snorm
        | wgpu::TextureFormat::R8Uint => 1,
        wgpu::TextureFormat::R16Float
        | wgpu::TextureFormat::R16Unorm
        | wgpu::TextureFormat::Rg8Unorm
        | wgpu::TextureFormat::Rg8Uint => 2,
        wgpu::TextureFormat::Rgba8Unorm
        | wgpu::TextureFormat::Rgba8UnormSrgb
        | wgpu::TextureFormat::Bgra8Unorm
        | wgpu::TextureFormat::Bgra8UnormSrgb
        | wgpu::TextureFormat::R32Float
        | wgpu::TextureFormat::Rg16Float
        | wgpu::TextureFormat::Rg16Unorm => 4,
        wgpu::TextureFormat::Rgba16Float | wgpu::TextureFormat::Rg32Float => 8,
        wgpu::TextureFormat::Rgba32Float => 16,
        _ => 4,
    }
}

pub fn texture_bytes(width: u32, height: u32, format: wgpu::TextureFormat) -> u64 {
    u64::from(width.max(1)) * u64::from(height.max(1)) * bytes_per_texel(format)
}

#[derive(Default)]
struct PoolInner {
    free: HashMap<TextureKey, Vec<wgpu::Texture>>,
    lru: VecDeque<(u64, TextureKey)>,
    next_seq: u64,
    budget_bytes: u64,
    per_key_cap: usize,
    pooled_bytes: u64,
    live_bytes: u64,
    made: usize,
    reused: usize,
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

    pub fn take(
        &self,
        device: &wgpu::Device,
        label: &str,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> PooledTexture {
        let key = (width, height, format, usage);
        let bytes = texture_bytes(width, height, format);
        let reused_tex = {
            let mut inner = self.inner.lock().unwrap();
            let popped = inner.free.get_mut(&key).and_then(Vec::pop);
            if let Some(tex) = popped {
                inner.pooled_bytes = inner.pooled_bytes.saturating_sub(bytes);
                inner.live_bytes = inner.live_bytes.saturating_add(bytes);
                inner.reused += 1;
                if let Some(pos) = inner.lru.iter().rposition(|(_, k)| *k == key) {
                    inner.lru.remove(pos);
                }
                if inner.free.get(&key).is_some_and(Vec::is_empty) {
                    inner.free.remove(&key);
                }
                Some(tex)
            } else {
                inner.made += 1;
                inner.live_bytes = inner.live_bytes.saturating_add(bytes);
                None
            }
        };
        let texture = reused_tex.unwrap_or_else(|| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        });
        let view = texture.create_view(&Default::default());
        PooledTexture {
            pool: Some(self.clone()),
            texture: Some(texture),
            view,
            key,
            bytes,
        }
    }

    fn give(&self, texture: wgpu::Texture, key: TextureKey, bytes: u64) {
        let mut inner = self.inner.lock().unwrap();
        inner.live_bytes = inner.live_bytes.saturating_sub(bytes);
        if inner.per_key_cap == 0 || bytes > inner.budget_bytes {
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
            let Some((_, oldest_key)) = inner.lru.pop_front() else {
                break;
            };
            let evicted_bytes = {
                let Some(vec) = inner.free.get_mut(&oldest_key) else {
                    continue;
                };
                let Some(evicted) = vec.pop() else {
                    inner.free.remove(&oldest_key);
                    continue;
                };
                let eb = texture_bytes(evicted.width(), evicted.height(), evicted.format());
                if vec.is_empty() {
                    inner.free.remove(&oldest_key);
                }
                eb
            };
            inner.pooled_bytes = inner.pooled_bytes.saturating_sub(evicted_bytes);
        }
        if inner.pooled_bytes + bytes > inner.budget_bytes {
            return;
        }
        inner.next_seq += 1;
        let seq = inner.next_seq;
        inner.free.entry(key).or_default().push(texture);
        inner.lru.push_back((seq, key));
        inner.pooled_bytes += bytes;
    }

    pub fn clear(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.free.clear();
        inner.lru.clear();
        inner.pooled_bytes = 0;
    }

    pub fn made(&self) -> usize {
        self.inner.lock().unwrap().made
    }

    pub fn reused(&self) -> usize {
        self.inner.lock().unwrap().reused
    }

    pub fn pooled_bytes(&self) -> u64 {
        self.inner.lock().unwrap().pooled_bytes
    }

    pub fn live_bytes(&self) -> u64 {
        self.inner.lock().unwrap().live_bytes
    }

    pub fn waiting(&self) -> usize {
        self.inner.lock().unwrap().free.values().map(Vec::len).sum()
    }
}

pub struct PooledTexture {
    pool: Option<TexturePool>,
    texture: Option<wgpu::Texture>,
    view: wgpu::TextureView,
    key: TextureKey,
    bytes: u64,
}

impl PooledTexture {
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn texture(&self) -> &wgpu::Texture {
        self.texture.as_ref().expect("pooled texture active")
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
        if let (Some(pool), Some(texture)) = (self.pool.take(), self.texture.take()) {
            pool.give(texture, self.key, self.bytes);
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
}
