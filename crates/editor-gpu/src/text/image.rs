//! `TextShape::Image`: a bitmap glyph drawn through vello as an image paint, sampled bilinearly, from a texture cached
//! by the image's content hash so a playing title uploads each bitmap once.

use super::SceneCtx;
use crate::pool::{PooledTexture, TexturePool};
use editor_types::text::TextImage;
use vello_gpu::kurbo::{Affine, Rect};
use vello_gpu::peniko::{Extend, ImageQuality, ImageSampler};
use vello_gpu::{Image, ImageSource, TextureId, TextureRegion};

const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_IMAGES: usize = 512;

struct Entry {
    id: u64,
    size: (u32, u32),
    texture: PooledTexture,
    bytes: usize,
}

/// Uploaded bitmap glyphs, least recently used first, bounded to [`MAX_IMAGES`] and [`MAX_IMAGE_BYTES`].
pub(super) struct ImageCache {
    entries: Vec<Entry>,
    bytes: usize,
    /// Makes the textures and keeps none it gets back: an evicted bitmap's texture may still be bound to the scene
    /// being built, so it is never handed to another bitmap.
    textures: TexturePool,
    /// Textures uploaded since the painter was made
    pub(super) uploads: usize,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            bytes: 0,
            textures: TexturePool::with_limits(0, 0),
            uploads: 0,
        }
    }
}

impl ImageCache {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    /// The texture holding `image`, uploaded on first use; `None` for an image that cannot be a texture (empty, its
    /// pixels not `width * height * 4` bytes, or larger than the device allows).
    fn view(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: &TextImage,
    ) -> Option<wgpu::TextureView> {
        let size = (image.width, image.height);
        if let Some(pos) = self
            .entries
            .iter()
            .position(|e| e.id == image.id && e.size == size)
        {
            let entry = self.entries.remove(pos);
            let view = entry.texture.view().clone();
            self.entries.push(entry);
            return Some(view);
        }
        let limit = device
            .limits()
            .max_texture_dimension_2d
            .min(u32::from(u16::MAX));
        let bytes = (image.width as usize)
            .checked_mul(image.height as usize)?
            .checked_mul(4)?;
        if image.width == 0
            || image.height == 0
            || image.width > limit
            || image.height > limit
            || image.rgba.len() != bytes
        {
            return None;
        }
        let extent = wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        };
        let texture = self.textures.take(
            device,
            "text bitmap glyph",
            size,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: texture.texture(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            extent,
        );
        self.uploads += 1;
        if let Some(pos) = self.entries.iter().position(|e| e.id == image.id) {
            let stale = self.entries.remove(pos);
            self.bytes -= stale.bytes;
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= MAX_IMAGES || self.bytes + bytes > MAX_IMAGE_BYTES)
        {
            let evicted = self.entries.remove(0);
            self.bytes -= evicted.bytes;
        }
        let view = texture.view().clone();
        self.bytes += bytes;
        self.entries.push(Entry {
            id: image.id,
            size,
            texture,
            bytes,
        });
        Some(view)
    }
}

/// Draws `image` through `transform` (image pixels to canvas pixels) at `alpha` into `scene`, whose transform is
/// `base`. The scene's state is as it was afterwards.
pub(super) fn draw(
    scene: &mut vello_gpu::Scene,
    image: &TextImage,
    transform: &[f32; 6],
    alpha: f32,
    base: Affine,
    ctx: &mut SceneCtx<'_>,
) {
    if alpha.is_nan() || alpha <= 0.0 {
        return;
    }
    let Some(view) = ctx.images.view(ctx.device, ctx.queue, image) else {
        return;
    };
    let id = TextureId(image.id);
    ctx.bindings.insert(id, view);
    let state = scene.save_current_state();
    scene.set_transform(base * Affine::new(transform.map(f64::from)));
    scene.reset_paint_transform();
    scene.set_paint(Image {
        image: ImageSource::external_texture(id, TextureRegion::Full, true),
        sampler: ImageSampler {
            x_extend: Extend::Pad,
            y_extend: Extend::Pad,
            quality: ImageQuality::Medium,
            alpha: alpha.min(1.0),
        },
    });
    scene.fill_rect(&Rect::new(
        0.0,
        0.0,
        f64::from(image.width),
        f64::from(image.height),
    ));
    scene.restore_state(state);
}
