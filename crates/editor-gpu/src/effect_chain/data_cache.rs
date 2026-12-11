use super::{ChainDataTexture, DataBinding};
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const DATA_CACHE_CAPACITY: usize = 32;

struct CachedDataTexture {
    key: String,
    dimension: DataBinding,
    extent: (u32, u32, u32),
    content_hash: u64,
    _texture: wgpu::Texture,
    view: Arc<wgpu::TextureView>,
}

fn hash_rgba16f(words: &[u16]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    words.hash(&mut hasher);
    hasher.finish()
}

pub(super) struct DataTextureCache {
    entries: VecDeque<CachedDataTexture>,
}

impl DataTextureCache {
    pub(super) fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(DATA_CACHE_CAPACITY),
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    pub(super) fn get_or_upload(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        data: &ChainDataTexture<'_>,
    ) -> Result<Arc<wgpu::TextureView>, String> {
        let extent = (data.width.max(1), data.height.max(1), data.depth.max(1));
        let content_hash = hash_rgba16f(data.rgba16f);
        if let Some(pos) = self.entries.iter().position(|e| {
            e.key == data.key
                && e.dimension == data.dimension
                && e.extent == extent
                && e.content_hash == content_hash
        }) && let Some(entry) = self.entries.remove(pos)
        {
            let view = Arc::clone(&entry.view);
            self.entries.push_back(entry);
            return Ok(view);
        }

        let expected = extent.0 as usize * extent.1 as usize * extent.2 as usize * 4;
        if data.rgba16f.len() != expected {
            return Err(format!(
                "data texture `{}` expects {expected} f16 words ({:?} {:?}), got {}",
                data.key,
                data.dimension,
                extent,
                data.rgba16f.len()
            ));
        }

        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(data.key),
            size: wgpu::Extent3d {
                width: extent.0,
                height: extent.1,
                depth_or_array_layers: extent.2,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: match data.dimension {
                DataBinding::D2 | DataBinding::Layer => wgpu::TextureDimension::D2,
                DataBinding::D3 => wgpu::TextureDimension::D3,
            },
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });

        let row_bytes = extent.0 as usize * 8;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
        let padded_row_bytes = row_bytes.div_ceil(align) * align;
        let total_rows = extent.1 as usize * extent.2 as usize;
        let buffer_size = (padded_row_bytes * total_rows) as u64;
        let mut raw = vec![0u8; buffer_size as usize];
        let words_per_row = extent.0 as usize * 4;
        for r in 0..total_rows {
            let dst = &mut raw[r * padded_row_bytes..r * padded_row_bytes + row_bytes];
            let src = &data.rgba16f[r * words_per_row..(r + 1) * words_per_row];
            for (i, &w) in src.iter().enumerate() {
                dst[i * 2..i * 2 + 2].copy_from_slice(&w.to_le_bytes());
            }
        }
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("effect data staging"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        });
        if let Ok(mut mapped) = staging.slice(..).get_mapped_range_mut() {
            mapped.copy_from_slice(&raw);
        }
        staging.unmap();

        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row_bytes as u32),
                    rows_per_image: Some(extent.1),
                },
            },
            tex.as_image_copy(),
            wgpu::Extent3d {
                width: extent.0,
                height: extent.1,
                depth_or_array_layers: extent.2,
            },
        );

        let view = Arc::new(tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(match data.dimension {
                DataBinding::D2 | DataBinding::Layer => wgpu::TextureViewDimension::D2,
                DataBinding::D3 => wgpu::TextureViewDimension::D3,
            }),
            ..Default::default()
        }));

        if self.entries.len() >= DATA_CACHE_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(CachedDataTexture {
            key: data.key.to_owned(),
            dimension: data.dimension,
            extent,
            content_hash,
            _texture: tex,
            view: Arc::clone(&view),
        });
        Ok(view)
    }
}
