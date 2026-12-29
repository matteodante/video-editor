//! Shared GPU test fixtures, half-float conversion, upload/readback helpers, and in-memory
//! `FramePresenter` implementations enabled under `#[cfg(test)]` or feature `test-support`.

use crate::compositing::{Compositor, LayerPlacement, Picture};
use crate::device::Gpu;
use crate::pool::TexturePool;
use crate::viewport::{FramePresenter, PresentError, Ring, Target};
use crate::wgpu_util;
use crate::working::WorkingFormat;

/// Encodes an IEEE-754 `f32` into half-precision (`f16`) bits (round-to-nearest).
pub fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;
    if exp == 255 {
        return sign | 0x7c00 | if mant != 0 { 0x0200 } else { 0 };
    }
    let unb = exp - 127 + 15;
    if unb >= 31 {
        return sign | 0x7c00;
    }
    if unb <= 0 {
        if unb < -10 {
            return sign;
        }
        let m = (mant | 0x0080_0000) >> (1 - unb);
        return sign | ((m + 0x1000) >> 13) as u16;
    }
    let rounded = ((unb as u16) << 10) + ((mant + 0x1000) >> 13) as u16;
    sign | rounded.min(0x7c00)
}

/// Decodes IEEE-754 half-precision (`f16`) bits to `f32` (preserving subnormals, Inf, and NaN).
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let frac = f32::from(h & 0x3ff);
    if exp == 31 {
        return if frac == 0.0 {
            sign * f32::INFINITY
        } else {
            f32::NAN
        };
    }
    sign * match exp {
        0 => frac * 2f32.powi(-24),
        _ => (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

/// Convenience wrapper decoding two little-endian `f16` bytes to `f32`.
pub fn f16_bytes_to_f32(lo: u8, hi: u8) -> f32 {
    f16_to_f32(u16::from_le_bytes([lo, hi]))
}

/// Allocates a standalone 2D texture for tests without pooling.
pub fn make_texture(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    TexturePool::with_budget_bytes(0)
        .take(device, label, size, format, usage)
        .texture()
        .clone()
}

/// Allocates a `RENDER_ATTACHMENT | COPY_SRC` 2D render target texture for tests.
pub fn make_render_target(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    make_texture(
        device,
        label,
        size,
        format,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    )
}

/// Encodes `RGBA` `f32` pixels into tightly-packed bytes for `Rgba16Float` or `Rgba32Float`.
pub fn encode_float_pixels(format: wgpu::TextureFormat, pixels: &[[f32; 4]]) -> (u32, Vec<u8>) {
    let bpp = match format {
        wgpu::TextureFormat::Rgba32Float => 16u32,
        wgpu::TextureFormat::Rgba16Float => 8u32,
        other => panic!("unsupported float pixel format {other:?}"),
    };
    let mut raw = Vec::with_capacity(pixels.len() * bpp as usize);
    for px in pixels {
        for &c in px {
            if bpp == 16 {
                raw.extend_from_slice(&c.to_le_bytes());
            } else {
                raw.extend_from_slice(&f32_to_f16(c).to_le_bytes());
            }
        }
    }
    (bpp, raw)
}

/// Uploads `RGBA` `f32` pixels into a new `Rgba16Float` or `Rgba32Float` texture.
pub fn upload_float_texture(
    gpu: &Gpu,
    label: &str,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
    pixels: &[[f32; 4]],
) -> wgpu::Texture {
    let (bpp, raw) = encode_float_pixels(format, pixels);
    let tex = make_texture(
        &gpu.device,
        label,
        (w, h),
        format,
        usage | wgpu::TextureUsages::COPY_DST,
    );
    gpu.queue.write_texture(
        tex.as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * bpp),
            rows_per_image: Some(h),
        },
        tex.size(),
    );
    tex
}

/// Uploads `RGBA` `f32` pixels into a texture and wraps its view in a [`Picture`].
pub fn upload_float_picture(
    gpu: &Gpu,
    label: &str,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    pixels: &[[f32; 4]],
) -> (wgpu::Texture, Picture) {
    let tex = upload_float_texture(
        gpu,
        label,
        size,
        format,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        pixels,
    );
    let pic = Picture::from_view(tex.create_view(&Default::default()));
    (tex, pic)
}

/// Uploads `RGBA` `f32` pixels into a pooled [`Picture`] from `pool`.
pub fn upload_pooled_float_picture(
    gpu: &Gpu,
    pool: &TexturePool,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
    pixels: &[[f32; 4]],
    has_alpha: bool,
) -> Picture {
    let (bpp, raw) = encode_float_pixels(format, pixels);
    let pooled = pool.take(
        &gpu.device,
        "test pooled float picture",
        (w, h),
        format,
        wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
    );
    gpu.queue.write_texture(
        pooled.texture().as_image_copy(),
        &raw,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * bpp),
            rows_per_image: Some(h),
        },
        pooled.texture().size(),
    );
    Picture::from_pooled(pooled).with_has_alpha(has_alpha)
}

/// Uploads tightly-packed `Rgba8Unorm` bytes without generating hardware mipmaps.
pub fn upload_unmipped_rgba8(gpu: &Gpu, rgba: &[u8], (w, h): (u32, u32)) -> Picture {
    let tex = make_texture(
        &gpu.device,
        "test unmipped rgba8",
        (w, h),
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    gpu.queue.write_texture(
        tex.as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 4),
            rows_per_image: Some(h),
        },
        tex.size(),
    );
    Picture::from_view(tex.create_view(&Default::default()))
        .with_has_alpha(crate::compositing::rgba8_has_alpha(rgba))
}

/// Uploads a uniform solid-colour RGBA8 [`Picture`].
pub fn solid_picture(gpu: &Gpu, rgba: [u8; 4], size: (u32, u32)) -> Picture {
    let pixels: Vec<u8> = (0..(size.0 * size.1)).flat_map(|_| rgba).collect();
    Picture::upload(&gpu.device, &gpu.queue, &pixels, size)
}

/// Identity full-frame [`LayerPlacement`] covering `size`.
pub fn identity_placement(size: (u32, u32)) -> LayerPlacement {
    LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, size.0 as f32, size.1 as f32],
        viewport: [0.0, 0.0, size.0 as f32, size.1 as f32],
        opacity: 1.0,
        blend_mode: 0,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    }
}

/// Copies `texture` into a staging buffer and returns `(width, height, padded_row_bytes, bytes)`.
pub fn readback_bytes(gpu: &Gpu, texture: &wgpu::Texture) -> (u32, u32, u32, Vec<u8>) {
    let (w, h) = (texture.width(), texture.height());
    let bpp = texture
        .format()
        .block_copy_size(None)
        .unwrap_or_else(|| panic!("unsupported readback format {:?}", texture.format()));
    let padded = (w * bpp).next_multiple_of(256);
    let buf = wgpu_util::readback_buffer(&gpu.device, "test readback", u64::from(padded * h));
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        texture.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let bytes = wgpu_util::read_buffer_blocking(&gpu.device, &buf).expect("readback buffer");
    (w, h, padded, bytes)
}

/// Reads back `Rgba32Float`, `Rgba16Float`, `Rgba8Unorm`, `Rgba8UnormSrgb`, or `Bgra8Unorm`
/// textures as `Vec<[f32; 4]>`.
pub fn readback_rgba_f32(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    let format = texture.format();
    let (w, h, padded, data) = readback_bytes(gpu, texture);
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let px = match format {
                wgpu::TextureFormat::Rgba32Float => {
                    let off = y * padded as usize + x * 16;
                    [0, 4, 8, 12]
                        .map(|c| f32::from_le_bytes(data[off + c..off + c + 4].try_into().unwrap()))
                }
                wgpu::TextureFormat::Rgba16Float => {
                    let off = y * padded as usize + x * 8;
                    [0, 2, 4, 6].map(|c| f16_bytes_to_f32(data[off + c], data[off + c + 1]))
                }
                wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => {
                    let off = y * padded as usize + x * 4;
                    [0, 1, 2, 3].map(|c| f32::from(data[off + c]) / 255.0)
                }
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => {
                    let off = y * padded as usize + x * 4;
                    [2, 1, 0, 3].map(|c| f32::from(data[off + c]) / 255.0)
                }
                other => panic!("unsupported float readback format {other:?}"),
            };
            out.push(px);
        }
    }
    out
}

/// Reads back `Rgba8Unorm`, `Rgba8UnormSrgb`, `Rgba16Float`, or `Rgba32Float` textures as
/// tightly-packed 8-bit `RGBA` bytes (clamping float channels to `[0, 1]`).
pub fn readback_rgba8(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<u8> {
    let format = texture.format();
    let (w, h, padded, data) = readback_bytes(gpu, texture);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => {
            let row = (w * 4) as usize;
            for y in 0..h as usize {
                let off = y * padded as usize;
                rgba.extend_from_slice(&data[off..off + row]);
            }
        }
        wgpu::TextureFormat::Rgba16Float => {
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let off = y * padded as usize + x * 8;
                    for c in 0..4 {
                        let f = f16_bytes_to_f32(data[off + c * 2], data[off + c * 2 + 1])
                            .clamp(0.0, 1.0);
                        rgba.push((f * 255.0).round() as u8);
                    }
                }
            }
        }
        wgpu::TextureFormat::Rgba32Float => {
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let off = y * padded as usize + x * 16;
                    for c in 0..4 {
                        let f = f32::from_le_bytes(
                            data[off + c * 4..off + c * 4 + 4].try_into().unwrap(),
                        )
                        .clamp(0.0, 1.0);
                        rgba.push((f * 255.0).round() as u8);
                    }
                }
            }
        }
        other => panic!("unsupported rgba8 readback format {other:?}"),
    }
    rgba
}

/// Composites `pic` at 1:1 into a render target of `(size, format)` and reads back `Vec<[f32; 4]>`.
pub fn readback_picture_f32(
    gpu: &Gpu,
    pic: &Picture,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    working: WorkingFormat,
) -> Vec<[f32; 4]> {
    let comp = Compositor::new(&gpu.device, format, working);
    let target = make_render_target(&gpu.device, "test readback picture target", size, format);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    comp.encode_picture(
        &gpu.device,
        &mut enc,
        &target,
        &[(identity_placement(size), pic)],
    );
    gpu.queue.submit([enc.finish()]);
    readback_rgba_f32(gpu, &target)
}

/// Composites `pic` at 1:1 into a render target of `(size, format)` and reads back RGBA8 bytes.
pub fn readback_picture_rgba8(
    gpu: &Gpu,
    pic: &Picture,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    working: WorkingFormat,
) -> Vec<u8> {
    let comp = Compositor::new(&gpu.device, format, working);
    let target = make_render_target(&gpu.device, "test readback picture rgba8", size, format);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    comp.encode_picture(
        &gpu.device,
        &mut enc,
        &target,
        &[(identity_placement(size), pic)],
    );
    gpu.queue.submit([enc.finish()]);
    readback_rgba8(gpu, &target)
}

/// Delivered frame from [`ReadbackPresenter`] containing tightly-packed `RGBA` bytes
/// (or raw unpadded rows in the presenter's texture format).
#[derive(Clone, Debug)]
pub struct ReadbackDelivery {
    pub slot: usize,
    pub generation: u64,
    pub pixels: Vec<u8>,
}

/// In-memory ring-buffered [`FramePresenter`] that reads every delivered slot back to CPU bytes.
pub struct ReadbackPresenter {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    textures: Vec<wgpu::Texture>,
    ring: Ring,
    queue: wgpu::Queue,
}

impl ReadbackPresenter {
    pub fn new(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat, slots: usize) -> Self {
        let textures = (0..slots)
            .map(|_| make_render_target(&gpu.device, "test readback presenter slot", size, format))
            .collect();
        Self {
            size,
            format,
            textures,
            ring: Ring::new(slots),
            queue: gpu.queue.clone(),
        }
    }
}

impl FramePresenter for ReadbackPresenter {
    type Delivery = ReadbackDelivery;

    fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn acquire(&mut self) -> Option<Target> {
        let (slot, generation) = self.ring.acquire()?;
        Some(Target {
            slot,
            generation,
            texture: self.textures[slot].clone(),
        })
    }

    fn deliver(
        &mut self,
        device: &wgpu::Device,
        slot: usize,
        _after: wgpu::SubmissionIndex,
    ) -> Result<ReadbackDelivery, PresentError> {
        let texture = &self.textures[slot];
        let bpp = self
            .format
            .block_copy_size(None)
            .ok_or_else(|| PresentError(format!("unsupported format {:?}", self.format)))?;
        let unpadded = (self.size.0 * bpp) as usize;
        let padded = (self.size.0 * bpp).next_multiple_of(256);
        let buf = wgpu_util::readback_buffer(
            device,
            "test presenter readback",
            u64::from(padded * self.size.1),
        );
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(self.size.1),
                },
            },
            texture.size(),
        );
        self.queue.submit([enc.finish()]);
        let raw = wgpu_util::read_buffer_blocking(device, &buf).map_err(PresentError)?;
        let mut pixels = Vec::with_capacity(unpadded * self.size.1 as usize);
        for y in 0..self.size.1 as usize {
            let off = y * padded as usize;
            pixels.extend_from_slice(&raw[off..off + unpadded]);
        }
        self.ring.deliver(slot)?;
        Ok(ReadbackDelivery {
            slot,
            generation: self.ring.generation(slot),
            pixels,
        })
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        self.ring.release(slot, generation)
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.ring.cancel(slot)
    }

    fn held(&self) -> usize {
        self.ring.held()
    }
}

/// Zero-readback ring-buffered [`FramePresenter`] returning `(slot, generation)` for playback,
/// lifecycle, and stress tests.
pub struct SlotPresenter {
    size: (u32, u32),
    format: wgpu::TextureFormat,
    textures: Vec<wgpu::Texture>,
    ring: Ring,
}

impl SlotPresenter {
    pub fn new(gpu: &Gpu, size: (u32, u32), format: wgpu::TextureFormat, slots: usize) -> Self {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let textures = (0..slots)
            .map(|_| make_texture(&gpu.device, "test slot presenter", size, format, usage))
            .collect();
        Self {
            size,
            format,
            textures,
            ring: Ring::new(slots),
        }
    }
}

impl FramePresenter for SlotPresenter {
    type Delivery = (usize, u64);

    fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn acquire(&mut self) -> Option<Target> {
        let (slot, generation) = self.ring.acquire()?;
        Some(Target {
            slot,
            generation,
            texture: self.textures[slot].clone(),
        })
    }

    fn deliver(
        &mut self,
        _device: &wgpu::Device,
        slot: usize,
        _after: wgpu::SubmissionIndex,
    ) -> Result<(usize, u64), PresentError> {
        self.ring.deliver(slot)?;
        Ok((slot, self.ring.generation(slot)))
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        self.ring.release(slot, generation)
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.ring.cancel(slot)
    }

    fn held(&self) -> usize {
        self.ring.held()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f32_to_f16_carries_mantissa_overflow_into_exponent() {
        assert_eq!(f32_to_f16(0.999_999_94), 0x3c00);
        assert_eq!(f32_to_f16(1.999_999_9), 0x4000);
        assert_eq!(f32_to_f16(65_520.0), 0x7c00);
        assert_eq!(f32_to_f16(-0.999_999_94), 0xbc00);
    }
}
