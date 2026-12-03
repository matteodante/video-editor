use editor_gpu::device::Gpu;
use std::collections::HashMap;
use std::rc::Rc;

type Key = (u32, u32, wgpu::TextureFormat, wgpu::TextureUsages);

pub struct TexturePool {
    free: HashMap<Key, Vec<wgpu::Texture>>,
    cap: usize,
    pub made: usize,
    pub reused: usize,
}

impl TexturePool {
    pub fn new(cap: usize) -> Self {
        Self {
            free: HashMap::new(),
            cap,
            made: 0,
            reused: 0,
        }
    }

    pub fn take(
        &mut self,
        gpu: &Gpu,
        (w, h): (u32, u32),
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        if let Some(t) = self
            .free
            .get_mut(&(w, h, format, usage))
            .and_then(|free| free.pop())
        {
            self.reused += 1;
            return t;
        }
        self.made += 1;
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("engine picture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    }

    pub fn give(&mut self, texture: wgpu::Texture) {
        let key = (
            texture.width(),
            texture.height(),
            texture.format(),
            texture.usage(),
        );
        let free = self.free.entry(key).or_default();
        if free.len() < self.cap {
            free.push(texture);
        }
    }

    pub fn give_shared(&mut self, texture: Rc<wgpu::Texture>) {
        if let Ok(texture) = Rc::try_unwrap(texture) {
            self.give(texture);
        }
    }

    pub fn waiting(&self) -> usize {
        self.free.values().map(Vec::len).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_texture_given_back_is_taken_again_only_for_its_own_kind_and_only_when_unshared() {
        let gpu = Gpu::new(false).expect("the GPU");
        let mut pool = TexturePool::new(2);
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let format = wgpu::TextureFormat::Rgba16Float;
        let a = pool.take(&gpu, (64, 32), format, usage);
        assert_eq!((pool.made, pool.reused), (1, 0));
        pool.give(a);
        let other = pool.take(&gpu, (32, 64), format, usage);
        assert_eq!(
            (pool.made, pool.reused),
            (2, 0),
            "another size is another kind"
        );
        let again = pool.take(&gpu, (64, 32), format, usage);
        assert_eq!((pool.made, pool.reused), (2, 1));
        let shared = Rc::new(again);
        let held = shared.clone();
        pool.give_shared(shared);
        assert_eq!(pool.waiting(), 0);
        pool.give_shared(held);
        assert_eq!(pool.waiting(), 1, "the last handle given back");
        pool.give(other);
        for _ in 0..3 {
            let t = pool.take(&gpu, (16, 16), format, usage);
            pool.give(t);
        }
        let extra: Vec<_> = (0..3)
            .map(|_| pool.take(&gpu, (16, 16), format, usage))
            .collect();
        for t in extra {
            pool.give(t);
        }
        assert_eq!(
            pool.waiting(),
            4,
            "two kinds of one each and one kind at its cap of two"
        );
    }
}
