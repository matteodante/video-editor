use crate::decode::DecodeError as Error;
use editor_ffmpeg_sys as ff;
use editor_types::{AlphaMode, PixelFormat};

fn plain(op: &'static str, message: impl Into<String>) -> Error {
    Error {
        op,
        code: 0,
        message: message.into(),
    }
}

/// Optimal GPU readback layout accepted by a software / non-hardware-surface [`crate::encode::VideoEncoder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwInputFormat {
    /// Accepts GPU `LinearToYuv` 8-bit 4:2:0 (`R8Uint` luma + `Rg8Uint` interleaved chroma).
    Nv12,
    /// Accepts GPU `LinearToYuv` 10-bit 4:2:0 (`R16Uint` luma + `Rg16Uint` interleaved chroma, `<< 6`).
    P010,
    /// Accepts GPU `LinearToYuv` 10-bit 4:2:2 (`R16Uint` luma + `Rg16Uint` interleaved chroma, `<< 6`).
    P210,
    /// Accepts GPU packed `Bgra8Unorm` with [`AlphaMode`] already applied.
    Bgra8,
    /// Accepts GPU packed `Rgba8Unorm` with [`AlphaMode`] already applied (for 8-bit `YUVA420P`).
    Rgba8,
    /// Accepts packed IEEE-754 `f16` RGBA (`Rgba16Float`, 8 bytes/pixel) for 10-bit 4:4:4 codecs.
    RgbaF16,
    /// Generic float32 RGBA fallback.
    RgbaF32,
}

/// CPU frame payload ready to copy/pack into a software `AVFrame` with minimal CPU work.
pub enum SwVideoFrame {
    YuvPlanes {
        format: PixelFormat,
        y: Vec<u8>,
        y_stride: usize,
        uv: Vec<u8>,
        uv_stride: usize,
    },
    Bgra8 {
        data: Vec<u8>,
        stride: usize,
    },
    Rgba8 {
        data: Vec<u8>,
        stride: usize,
    },
    RgbaF16 {
        data: Vec<u8>,
        stride: usize,
        alpha_mode: AlphaMode,
    },
    RgbaF32 {
        data: Vec<f32>,
        alpha_mode: AlphaMode,
    },
}

pub(crate) fn sw_input_format_for(pix_fmt: ff::AVPixelFormat::Type) -> SwInputFormat {
    use ff::AVPixelFormat as F;
    match pix_fmt {
        F::AV_PIX_FMT_NV12 | F::AV_PIX_FMT_YUV420P => SwInputFormat::Nv12,
        F::AV_PIX_FMT_P010LE => SwInputFormat::P010,
        F::AV_PIX_FMT_YUV422P | F::AV_PIX_FMT_YUV422P10LE => SwInputFormat::P210,
        F::AV_PIX_FMT_BGRA => SwInputFormat::Bgra8,
        F::AV_PIX_FMT_YUVA420P => SwInputFormat::Rgba8,
        F::AV_PIX_FMT_YUVA444P10LE | F::AV_PIX_FMT_YUV444P10LE => SwInputFormat::RgbaF16,
        _ => SwInputFormat::RgbaF32,
    }
}

#[inline]
fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1f);
    let mant = u32::from(bits & 0x03ff);
    let out = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut m = mant;
            let mut e = 127 - 14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03ff;
            sign | (e << 23) | (m << 13)
        }
    } else if exp == 31 {
        sign | (0xff << 23) | (mant << 13)
    } else {
        sign | ((exp + (127 - 15)) << 23) | (mant << 13)
    };
    f32::from_bits(out)
}

#[inline]
fn luma_chroma_coeffs(colorspace: ff::AVColorSpace::Type) -> (f32, f32, f32) {
    match colorspace {
        ff::AVColorSpace::AVCOL_SPC_BT2020_NCL => (0.2627, 0.6780, 0.0593),
        ff::AVColorSpace::AVCOL_SPC_SMPTE170M | ff::AVColorSpace::AVCOL_SPC_BT470BG => {
            (0.299, 0.587, 0.114)
        }
        _ => (0.2126, 0.7152, 0.0722),
    }
}

#[inline]
fn rgb_to_ycbcr(r: f32, g: f32, b: f32, kr: f32, kg: f32, kb: f32) -> (f32, f32, f32) {
    let y = kr * r + kg * g + kb * b;
    let cb = (b - y) / (2.0 * (1.0 - kb));
    let cr = (r - y) / (2.0 * (1.0 - kr));
    (y, cb, cr)
}

#[inline]
fn quant_y8(y: f32, full: bool) -> u8 {
    if full {
        (255.0 * y).round().clamp(0.0, 255.0) as u8
    } else {
        (16.0 + 219.0 * y).round().clamp(16.0, 235.0) as u8
    }
}

#[inline]
fn quant_c8(c: f32, full: bool) -> u8 {
    if full {
        (128.0 + 255.0 * c).round().clamp(0.0, 255.0) as u8
    } else {
        (128.0 + 224.0 * c).round().clamp(16.0, 240.0) as u8
    }
}

#[inline]
fn quant_y10(y: f32, full: bool) -> u16 {
    if full {
        (1023.0 * y).round().clamp(0.0, 1023.0) as u16
    } else {
        (64.0 + 876.0 * y).round().clamp(64.0, 940.0) as u16
    }
}

#[inline]
fn quant_c10(c: f32, full: bool) -> u16 {
    if full {
        (512.0 + 1023.0 * c).round().clamp(0.0, 1023.0) as u16
    } else {
        (512.0 + 896.0 * c).round().clamp(64.0, 960.0) as u16
    }
}

/// Copies or packs a GPU-converted [`SwVideoFrame`] into an allocated software `AVFrame`.
///
/// # Safety
/// `frame` must be writable and allocated for `pix_fmt` at `width x height`.
pub(crate) unsafe fn pack_sw_frame_into_avframe(
    frame: *mut ff::AVFrame,
    pix_fmt: ff::AVPixelFormat::Type,
    sw_frame: &SwVideoFrame,
    width: usize,
    height: usize,
) -> Result<(), Error> {
    use ff::AVPixelFormat as F;
    // SAFETY: caller verified `frame` has writable planes for `pix_fmt` at `width x height`.
    unsafe {
        match (pix_fmt, sw_frame) {
            (
                F::AV_PIX_FMT_NV12,
                SwVideoFrame::YuvPlanes {
                    format: PixelFormat::Nv12,
                    y,
                    y_stride,
                    uv,
                    uv_stride,
                },
            ) => {
                let dst_y_stride = (*frame).linesize[0] as usize;
                let dst_uv_stride = (*frame).linesize[1] as usize;
                let cw = width.div_ceil(2);
                let ch = height.div_ceil(2);
                if y.len() < height * *y_stride
                    || uv.len() < ch * *uv_stride
                    || *y_stride < width
                    || *uv_stride < cw * 2
                {
                    return Err(plain("send_sw_frame", "truncated NV12 plane buffer"));
                }
                for row in 0..height {
                    let dst = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * dst_y_stride),
                        width,
                    );
                    let src = &y[row * *y_stride..row * *y_stride + width];
                    dst.copy_from_slice(src);
                }
                for cy in 0..ch {
                    let dst = std::slice::from_raw_parts_mut(
                        (*frame).data[1].add(cy * dst_uv_stride),
                        cw * 2,
                    );
                    let src = &uv[cy * *uv_stride..cy * *uv_stride + cw * 2];
                    dst.copy_from_slice(src);
                }
                Ok(())
            }
            (
                F::AV_PIX_FMT_YUV420P,
                SwVideoFrame::YuvPlanes {
                    format: PixelFormat::Nv12,
                    y,
                    y_stride,
                    uv,
                    uv_stride,
                },
            ) => {
                let dst_y_stride = (*frame).linesize[0] as usize;
                let dst_u_stride = (*frame).linesize[1] as usize;
                let dst_v_stride = (*frame).linesize[2] as usize;
                let cw = width.div_ceil(2);
                let ch = height.div_ceil(2);
                if y.len() < height * *y_stride
                    || uv.len() < ch * *uv_stride
                    || *y_stride < width
                    || *uv_stride < cw * 2
                {
                    return Err(plain("send_sw_frame", "truncated NV12->YUV420P buffer"));
                }
                for row in 0..height {
                    let dst = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * dst_y_stride),
                        width,
                    );
                    dst.copy_from_slice(&y[row * *y_stride..row * *y_stride + width]);
                }
                for cy in 0..ch {
                    let u_row =
                        std::slice::from_raw_parts_mut((*frame).data[1].add(cy * dst_u_stride), cw);
                    let v_row =
                        std::slice::from_raw_parts_mut((*frame).data[2].add(cy * dst_v_stride), cw);
                    let src = &uv[cy * *uv_stride..cy * *uv_stride + cw * 2];
                    for (cx, pair) in src.as_chunks::<2>().0.iter().enumerate() {
                        u_row[cx] = pair[0];
                        v_row[cx] = pair[1];
                    }
                }
                Ok(())
            }
            (
                F::AV_PIX_FMT_P010LE,
                SwVideoFrame::YuvPlanes {
                    format: PixelFormat::P010,
                    y,
                    y_stride,
                    uv,
                    uv_stride,
                },
            ) => {
                let dst_y_stride = (*frame).linesize[0] as usize;
                let dst_uv_stride = (*frame).linesize[1] as usize;
                let cw = width.div_ceil(2);
                let ch = height.div_ceil(2);
                let y_row_bytes = width * 2;
                let uv_row_bytes = cw * 4;
                if y.len() < height * *y_stride
                    || uv.len() < ch * *uv_stride
                    || *y_stride < y_row_bytes
                    || *uv_stride < uv_row_bytes
                {
                    return Err(plain("send_sw_frame", "truncated P010 plane buffer"));
                }
                for row in 0..height {
                    let dst = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * dst_y_stride),
                        y_row_bytes,
                    );
                    dst.copy_from_slice(&y[row * *y_stride..row * *y_stride + y_row_bytes]);
                }
                for cy in 0..ch {
                    let dst = std::slice::from_raw_parts_mut(
                        (*frame).data[1].add(cy * dst_uv_stride),
                        uv_row_bytes,
                    );
                    dst.copy_from_slice(&uv[cy * *uv_stride..cy * *uv_stride + uv_row_bytes]);
                }
                Ok(())
            }
            (
                F::AV_PIX_FMT_YUV422P,
                SwVideoFrame::YuvPlanes {
                    format: PixelFormat::P210,
                    y,
                    y_stride,
                    uv,
                    uv_stride,
                },
            ) => {
                let dst_y_stride = (*frame).linesize[0] as usize;
                let dst_u_stride = (*frame).linesize[1] as usize;
                let dst_v_stride = (*frame).linesize[2] as usize;
                let cw = width.div_ceil(2);
                if y.len() < height * *y_stride
                    || uv.len() < height * *uv_stride
                    || *y_stride < width * 2
                    || *uv_stride < cw * 4
                {
                    return Err(plain("send_sw_frame", "truncated P210->YUV422P buffer"));
                }
                for row in 0..height {
                    let y_dst = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * dst_y_stride),
                        width,
                    );
                    let y_src = &y[row * *y_stride..row * *y_stride + width * 2];
                    for (dst, word) in y_dst.iter_mut().zip(y_src.as_chunks::<2>().0) {
                        let v10 = u16::from_le_bytes(*word) >> 6;
                        *dst = ((v10 + 2) >> 2).min(255) as u8;
                    }
                    let u_dst = std::slice::from_raw_parts_mut(
                        (*frame).data[1].add(row * dst_u_stride),
                        cw,
                    );
                    let v_dst = std::slice::from_raw_parts_mut(
                        (*frame).data[2].add(row * dst_v_stride),
                        cw,
                    );
                    let uv_src = &uv[row * *uv_stride..row * *uv_stride + cw * 4];
                    for (cx, pair) in uv_src.as_chunks::<4>().0.iter().enumerate() {
                        let u10 = u16::from_le_bytes([pair[0], pair[1]]) >> 6;
                        let v10 = u16::from_le_bytes([pair[2], pair[3]]) >> 6;
                        u_dst[cx] = ((u10 + 2) >> 2).min(255) as u8;
                        v_dst[cx] = ((v10 + 2) >> 2).min(255) as u8;
                    }
                }
                Ok(())
            }
            (
                F::AV_PIX_FMT_YUV422P10LE,
                SwVideoFrame::YuvPlanes {
                    format: PixelFormat::P210,
                    y,
                    y_stride,
                    uv,
                    uv_stride,
                },
            ) => {
                let dst_y_stride = (*frame).linesize[0] as usize;
                let dst_u_stride = (*frame).linesize[1] as usize;
                let dst_v_stride = (*frame).linesize[2] as usize;
                let cw = width.div_ceil(2);
                if y.len() < height * *y_stride
                    || uv.len() < height * *uv_stride
                    || *y_stride < width * 2
                    || *uv_stride < cw * 4
                {
                    return Err(plain("send_sw_frame", "truncated P210->YUV422P10LE buffer"));
                }
                for row in 0..height {
                    let y_dst = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * dst_y_stride) as *mut u16,
                        width,
                    );
                    let y_src = &y[row * *y_stride..row * *y_stride + width * 2];
                    for (dst, word) in y_dst.iter_mut().zip(y_src.as_chunks::<2>().0) {
                        *dst = u16::from_le_bytes(*word) >> 6;
                    }
                    let u_dst = std::slice::from_raw_parts_mut(
                        (*frame).data[1].add(row * dst_u_stride) as *mut u16,
                        cw,
                    );
                    let v_dst = std::slice::from_raw_parts_mut(
                        (*frame).data[2].add(row * dst_v_stride) as *mut u16,
                        cw,
                    );
                    let uv_src = &uv[row * *uv_stride..row * *uv_stride + cw * 4];
                    for (cx, pair) in uv_src.as_chunks::<4>().0.iter().enumerate() {
                        u_dst[cx] = u16::from_le_bytes([pair[0], pair[1]]) >> 6;
                        v_dst[cx] = u16::from_le_bytes([pair[2], pair[3]]) >> 6;
                    }
                }
                Ok(())
            }
            (F::AV_PIX_FMT_BGRA, SwVideoFrame::Bgra8 { data, stride }) => {
                let dst_stride = (*frame).linesize[0] as usize;
                let row_bytes = width * 4;
                if data.len() < height * *stride || *stride < row_bytes {
                    return Err(plain("send_sw_frame", "truncated BGRA8 buffer"));
                }
                for row in 0..height {
                    let dst = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * dst_stride),
                        row_bytes,
                    );
                    dst.copy_from_slice(&data[row * *stride..row * *stride + row_bytes]);
                }
                Ok(())
            }
            (F::AV_PIX_FMT_YUVA420P, SwVideoFrame::Rgba8 { data, stride }) => {
                let row_bytes = width * 4;
                if data.len() < height * *stride || *stride < row_bytes {
                    return Err(plain("send_sw_frame", "truncated RGBA8 buffer"));
                }
                let (kr, kg, kb) = luma_chroma_coeffs((*frame).colorspace);
                let full = (*frame).color_range == ff::AVColorRange::AVCOL_RANGE_JPEG;
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let a_stride = (*frame).linesize[3] as usize;
                let has_alpha = !(*frame).data[3].is_null();
                const INV255: f32 = 1.0 / 255.0;
                for row in 0..height {
                    let src_row = &data[row * *stride..row * *stride + row_bytes];
                    let y_row =
                        std::slice::from_raw_parts_mut((*frame).data[0].add(row * y_stride), width);
                    for (col, px) in src_row.as_chunks::<4>().0.iter().enumerate() {
                        let r = f32::from(px[0]) * INV255;
                        let g = f32::from(px[1]) * INV255;
                        let b = f32::from(px[2]) * INV255;
                        let (y, _, _) = rgb_to_ycbcr(r, g, b, kr, kg, kb);
                        y_row[col] = quant_y8(y, full);
                        if has_alpha {
                            *(*frame).data[3].add(row * a_stride + col) = px[3];
                        }
                    }
                }
                let cw = width.div_ceil(2);
                let ch = height.div_ceil(2);
                for cy in 0..ch {
                    let u_row =
                        std::slice::from_raw_parts_mut((*frame).data[1].add(cy * u_stride), cw);
                    let v_row =
                        std::slice::from_raw_parts_mut((*frame).data[2].add(cy * v_stride), cw);
                    let py0 = cy * 2;
                    let py1 = (py0 + 1).min(height - 1);
                    let r0 = &data[py0 * *stride..py0 * *stride + row_bytes];
                    let r1 = &data[py1 * *stride..py1 * *stride + row_bytes];
                    for cx in 0..cw {
                        let px0 = cx * 2;
                        let px1 = (px0 + 1).min(width - 1);
                        let samples = [
                            &r0[px0 * 4..px0 * 4 + 4],
                            &r0[px1 * 4..px1 * 4 + 4],
                            &r1[px0 * 4..px0 * 4 + 4],
                            &r1[px1 * 4..px1 * 4 + 4],
                        ];
                        let mut sum_cb = 0.0f32;
                        let mut sum_cr = 0.0f32;
                        let mut sum_w = 0.0f32;
                        for s in samples {
                            let a = f32::from(s[3]) * INV255;
                            if a > 1.0e-5 {
                                let (_, cb, cr) = rgb_to_ycbcr(
                                    f32::from(s[0]) * INV255,
                                    f32::from(s[1]) * INV255,
                                    f32::from(s[2]) * INV255,
                                    kr,
                                    kg,
                                    kb,
                                );
                                sum_cb += cb * a;
                                sum_cr += cr * a;
                                sum_w += a;
                            }
                        }
                        let (cb, cr) = if sum_w > 1.0e-5 {
                            (sum_cb / sum_w, sum_cr / sum_w)
                        } else {
                            (0.0, 0.0)
                        };
                        u_row[cx] = quant_c8(cb, full);
                        v_row[cx] = quant_c8(cr, full);
                    }
                }
                Ok(())
            }
            (
                F::AV_PIX_FMT_YUVA444P10LE | F::AV_PIX_FMT_YUV444P10LE,
                SwVideoFrame::RgbaF16 {
                    data,
                    stride,
                    alpha_mode,
                },
            ) => {
                let row_bytes = width * 8;
                if data.len() < height * *stride || *stride < row_bytes {
                    return Err(plain("send_sw_frame", "truncated RGBAF16 buffer"));
                }
                let has_alpha =
                    pix_fmt == F::AV_PIX_FMT_YUVA444P10LE && !(*frame).data[3].is_null();
                let (kr, kg, kb) = luma_chroma_coeffs((*frame).colorspace);
                let full = (*frame).color_range == ff::AVColorRange::AVCOL_RANGE_JPEG;
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let a_stride = (*frame).linesize[3] as usize;
                for row in 0..height {
                    let src_row = &data[row * *stride..row * *stride + row_bytes];
                    let y_row = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * y_stride) as *mut u16,
                        width,
                    );
                    let u_row = std::slice::from_raw_parts_mut(
                        (*frame).data[1].add(row * u_stride) as *mut u16,
                        width,
                    );
                    let v_row = std::slice::from_raw_parts_mut(
                        (*frame).data[2].add(row * v_stride) as *mut u16,
                        width,
                    );
                    for (col, px) in src_row.as_chunks::<8>().0.iter().enumerate() {
                        let r0 =
                            f16_bits_to_f32(u16::from_le_bytes([px[0], px[1]])).clamp(0.0, 1.0);
                        let g0 =
                            f16_bits_to_f32(u16::from_le_bytes([px[2], px[3]])).clamp(0.0, 1.0);
                        let b0 =
                            f16_bits_to_f32(u16::from_le_bytes([px[4], px[5]])).clamp(0.0, 1.0);
                        let a0 =
                            f16_bits_to_f32(u16::from_le_bytes([px[6], px[7]])).clamp(0.0, 1.0);
                        let (r, g, b, a) = match alpha_mode {
                            AlphaMode::None => (r0, g0, b0, 1.0),
                            AlphaMode::Straight => (r0, g0, b0, a0),
                            AlphaMode::Premultiplied => (r0 * a0, g0 * a0, b0 * a0, a0),
                        };
                        let (y, cb, cr) = rgb_to_ycbcr(r, g, b, kr, kg, kb);
                        y_row[col] = quant_y10(y, full);
                        u_row[col] = quant_c10(cb, full);
                        v_row[col] = quant_c10(cr, full);
                        if has_alpha {
                            let a_ptr = (*frame).data[3].add(row * a_stride) as *mut u16;
                            *a_ptr.add(col) = (a * 1023.0).round().clamp(0.0, 1023.0) as u16;
                        }
                    }
                }
                Ok(())
            }
            (_, SwVideoFrame::RgbaF32 { data, alpha_mode }) => {
                pack_rgba_f32_into_frame(frame, pix_fmt, data, width, height, *alpha_mode)
            }
            _ => Err(plain(
                "send_sw_frame",
                format!("mismatched software frame payload for pixel format {pix_fmt}"),
            )),
        }
    }
}

#[inline]
fn rgba_at(rgba: &[f32], width: usize, x: usize, y: usize, alpha_mode: AlphaMode) -> [f32; 4] {
    let idx = (y * width + x) * 4;
    let r = rgba[idx].clamp(0.0, 1.0);
    let g = rgba[idx + 1].clamp(0.0, 1.0);
    let b = rgba[idx + 2].clamp(0.0, 1.0);
    let a = rgba[idx + 3].clamp(0.0, 1.0);
    match alpha_mode {
        AlphaMode::None => [r, g, b, 1.0],
        AlphaMode::Straight => [r, g, b, a],
        AlphaMode::Premultiplied => [r * a, g * a, b * a, a],
    }
}

/// Packs float RGBA into an allocated software `AVFrame` respecting its colorspace and range.
/// For subsampled alpha formats (`YUVA420P`), chroma averaging weights samples by alpha so transparent
/// pixels never bleed black chroma into semi-transparent edges.
///
/// # Safety
/// `frame` must have allocated writable planes matching `pix_fmt` and `width x height`.
pub(crate) unsafe fn pack_rgba_f32_into_frame(
    frame: *mut ff::AVFrame,
    pix_fmt: ff::AVPixelFormat::Type,
    rgba: &[f32],
    width: usize,
    height: usize,
    alpha_mode: AlphaMode,
) -> Result<(), Error> {
    use ff::AVPixelFormat as F;
    // SAFETY: caller verified `frame` has allocated planes matching `pix_fmt` and `width x height`.
    unsafe {
        let (kr, kg, kb) = luma_chroma_coeffs((*frame).colorspace);
        let full = (*frame).color_range == ff::AVColorRange::AVCOL_RANGE_JPEG;
        match pix_fmt {
            F::AV_PIX_FMT_YUVA444P10LE | F::AV_PIX_FMT_YUV444P10LE => {
                let has_alpha = pix_fmt == F::AV_PIX_FMT_YUVA444P10LE;
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let a_stride = (*frame).linesize[3] as usize;
                for row in 0..height {
                    let y_row = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * y_stride) as *mut u16,
                        width,
                    );
                    let u_row = std::slice::from_raw_parts_mut(
                        (*frame).data[1].add(row * u_stride) as *mut u16,
                        width,
                    );
                    let v_row = std::slice::from_raw_parts_mut(
                        (*frame).data[2].add(row * v_stride) as *mut u16,
                        width,
                    );
                    for col in 0..width {
                        let [r, g, b, a] = rgba_at(rgba, width, col, row, alpha_mode);
                        let (y, cb, cr) = rgb_to_ycbcr(r, g, b, kr, kg, kb);
                        y_row[col] = quant_y10(y, full);
                        u_row[col] = quant_c10(cb, full);
                        v_row[col] = quant_c10(cr, full);
                        if has_alpha && !(*frame).data[3].is_null() {
                            let a_ptr = (*frame).data[3].add(row * a_stride) as *mut u16;
                            *a_ptr.add(col) = (a * 1023.0).round().clamp(0.0, 1023.0) as u16;
                        }
                    }
                }
            }
            F::AV_PIX_FMT_YUVA420P | F::AV_PIX_FMT_YUV420P => {
                let has_alpha = pix_fmt == F::AV_PIX_FMT_YUVA420P;
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let a_stride = (*frame).linesize[3] as usize;
                for row in 0..height {
                    let y_row =
                        std::slice::from_raw_parts_mut((*frame).data[0].add(row * y_stride), width);
                    for (col, y_out) in y_row.iter_mut().enumerate() {
                        let [r, g, b, a] = rgba_at(rgba, width, col, row, alpha_mode);
                        let (y, _, _) = rgb_to_ycbcr(r, g, b, kr, kg, kb);
                        *y_out = quant_y8(y, full);
                        if has_alpha && !(*frame).data[3].is_null() {
                            let a_ptr = (*frame).data[3].add(row * a_stride);
                            *a_ptr.add(col) = (a * 255.0).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
                let cw = width.div_ceil(2);
                let ch = height.div_ceil(2);
                for cy in 0..ch {
                    let u_row =
                        std::slice::from_raw_parts_mut((*frame).data[1].add(cy * u_stride), cw);
                    let v_row =
                        std::slice::from_raw_parts_mut((*frame).data[2].add(cy * v_stride), cw);
                    for cx in 0..cw {
                        let mut sum_cb = 0.0f32;
                        let mut sum_cr = 0.0f32;
                        let mut sum_w = 0.0f32;
                        let mut plain_cb = 0.0f32;
                        let mut plain_cr = 0.0f32;
                        let mut count = 0.0f32;
                        for dy in 0..2 {
                            let py = (cy * 2 + dy).min(height - 1);
                            for dx in 0..2 {
                                let px = (cx * 2 + dx).min(width - 1);
                                let [r, g, b, a] = rgba_at(rgba, width, px, py, alpha_mode);
                                let (_, cb, cr) = rgb_to_ycbcr(r, g, b, kr, kg, kb);
                                plain_cb += cb;
                                plain_cr += cr;
                                count += 1.0;
                                if has_alpha && a > 1.0e-5 {
                                    sum_cb += cb * a;
                                    sum_cr += cr * a;
                                    sum_w += a;
                                }
                            }
                        }
                        let (cb, cr) = if has_alpha {
                            if sum_w > 1.0e-5 {
                                (sum_cb / sum_w, sum_cr / sum_w)
                            } else {
                                (0.0, 0.0)
                            }
                        } else {
                            (plain_cb / count.max(1.0), plain_cr / count.max(1.0))
                        };
                        u_row[cx] = quant_c8(cb, full);
                        v_row[cx] = quant_c8(cr, full);
                    }
                }
            }
            F::AV_PIX_FMT_YUV422P => {
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let cw = width.div_ceil(2);
                for row in 0..height {
                    let y_row =
                        std::slice::from_raw_parts_mut((*frame).data[0].add(row * y_stride), width);
                    let u_row =
                        std::slice::from_raw_parts_mut((*frame).data[1].add(row * u_stride), cw);
                    let v_row =
                        std::slice::from_raw_parts_mut((*frame).data[2].add(row * v_stride), cw);
                    for (col, y_out) in y_row.iter_mut().enumerate() {
                        let [r, g, b, _] = rgba_at(rgba, width, col, row, alpha_mode);
                        let (y, _, _) = rgb_to_ycbcr(r, g, b, kr, kg, kb);
                        *y_out = quant_y8(y, full);
                    }
                    for cx in 0..cw {
                        let x0 = cx * 2;
                        let x1 = (x0 + 1).min(width - 1);
                        let [r0, g0, b0, _] = rgba_at(rgba, width, x0, row, alpha_mode);
                        let [r1, g1, b1, _] = rgba_at(rgba, width, x1, row, alpha_mode);
                        let (_, cb0, cr0) = rgb_to_ycbcr(r0, g0, b0, kr, kg, kb);
                        let (_, cb1, cr1) = rgb_to_ycbcr(r1, g1, b1, kr, kg, kb);
                        u_row[cx] = quant_c8(0.5 * (cb0 + cb1), full);
                        v_row[cx] = quant_c8(0.5 * (cr0 + cr1), full);
                    }
                }
            }
            F::AV_PIX_FMT_YUV422P10LE => {
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let cw = width.div_ceil(2);
                for row in 0..height {
                    let y_row = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * y_stride) as *mut u16,
                        width,
                    );
                    let u_row = std::slice::from_raw_parts_mut(
                        (*frame).data[1].add(row * u_stride) as *mut u16,
                        cw,
                    );
                    let v_row = std::slice::from_raw_parts_mut(
                        (*frame).data[2].add(row * v_stride) as *mut u16,
                        cw,
                    );
                    for (col, y_out) in y_row.iter_mut().enumerate() {
                        let [r, g, b, _] = rgba_at(rgba, width, col, row, alpha_mode);
                        let (y, _, _) = rgb_to_ycbcr(r, g, b, kr, kg, kb);
                        *y_out = quant_y10(y, full);
                    }
                    for cx in 0..cw {
                        let x0 = cx * 2;
                        let x1 = (x0 + 1).min(width - 1);
                        let [r0, g0, b0, _] = rgba_at(rgba, width, x0, row, alpha_mode);
                        let [r1, g1, b1, _] = rgba_at(rgba, width, x1, row, alpha_mode);
                        let (_, cb0, cr0) = rgb_to_ycbcr(r0, g0, b0, kr, kg, kb);
                        let (_, cb1, cr1) = rgb_to_ycbcr(r1, g1, b1, kr, kg, kb);
                        u_row[cx] = quant_c10(0.5 * (cb0 + cb1), full);
                        v_row[cx] = quant_c10(0.5 * (cr0 + cr1), full);
                    }
                }
            }
            F::AV_PIX_FMT_NV12 => {
                super::plan::pack_nv12_into_avframe(frame, rgba, width, height, alpha_mode);
            }
            F::AV_PIX_FMT_BGRA => {
                let stride = (*frame).linesize[0] as usize;
                for row in 0..height {
                    let dst = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * stride),
                        width * 4,
                    );
                    for col in 0..width {
                        let [r, g, b, a] = rgba_at(rgba, width, col, row, alpha_mode);
                        dst[col * 4] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
                        dst[col * 4 + 1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
                        dst[col * 4 + 2] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
                        dst[col * 4 + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
            other => {
                return Err(plain(
                    "pack_rgba_f32_into_frame",
                    format!("unsupported software pixel format {other}"),
                ));
            }
        }
    }
    Ok(())
}
