//! Shared helpers for `editor-gpu/tests/*.rs` integration tests.
#![allow(
    dead_code,
    unused_imports,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

use editor_gpu::compositing::{Compositor, LayerPlacement, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::pool::TexturePool;
use editor_gpu::wgpu_util;
use editor_gpu::working::WorkingFormat;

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
    sign | ((unb as u16) << 10) | ((mant + 0x1000) >> 13) as u16
}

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

pub fn encode_float_pixels(format: wgpu::TextureFormat, pixels: &[[f32; 4]]) -> (u32, Vec<u8>) {
    let bpp = if format == wgpu::TextureFormat::Rgba32Float {
        16
    } else {
        8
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

pub fn upload_float_texture(
    gpu: &Gpu,
    label: &str,
    (w, h): (u32, u32),
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
    pixels: &[[f32; 4]],
) -> wgpu::Texture {
    let (bpp, raw) = encode_float_pixels(format, pixels);
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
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
        "test pooled float pic",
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

pub fn readback_rgba_f32(gpu: &Gpu, tex: &wgpu::Texture) -> Vec<[f32; 4]> {
    let (w, h) = (tex.width(), tex.height());
    let bpp = tex
        .format()
        .block_copy_size(None)
        .unwrap_or_else(|| panic!("unsupported format {:?}", tex.format()));
    let row = (w * bpp).next_multiple_of(256);
    let buf = wgpu_util::readback_buffer(&gpu.device, "test readback", u64::from(row * h));
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        tex.size(),
    );
    gpu.queue.submit([enc.finish()]);
    let mapped = wgpu_util::read_buffer_blocking(&gpu.device, &buf).expect("readback");
    let bgra = matches!(
        tex.format(),
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
    );
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut px = [0.0f32; 4];
            for (c, slot) in px.iter_mut().enumerate() {
                *slot = match bpp {
                    16 => {
                        let off = (y * row + x * 16 + c as u32 * 4) as usize;
                        f32::from_le_bytes(mapped[off..off + 4].try_into().unwrap())
                    }
                    8 => {
                        let off = (y * row + x * 8 + c as u32 * 2) as usize;
                        f16_to_f32(u16::from_le_bytes([mapped[off], mapped[off + 1]]))
                    }
                    _ => {
                        let ch = if bgra { [2, 1, 0, 3][c] } else { c };
                        f32::from(mapped[(y * row + x * 4 + ch as u32) as usize]) / 255.0
                    }
                };
            }
            out.push(px);
        }
    }
    out
}

pub fn readback_picture_f32(
    gpu: &Gpu,
    pic: &Picture,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    working: WorkingFormat,
) -> Vec<[f32; 4]> {
    let comp = Compositor::new(&gpu.device, format, working);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("test readback target"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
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
