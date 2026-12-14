use editor_types::AlphaMode;
use std::path::Path;

#[inline]
fn apply_alpha_mode_pixel(rgba: &[f32], idx: usize, alpha_mode: AlphaMode) -> (f32, f32, f32, f32) {
    let r = rgba[idx];
    let g = rgba[idx + 1];
    let b = rgba[idx + 2];
    let a = rgba[idx + 3].clamp(0.0, 1.0);
    match alpha_mode {
        AlphaMode::None => (r, g, b, 1.0),
        AlphaMode::Straight => (r, g, b, a),
        AlphaMode::Premultiplied => (r * a, g * a, b * a, a),
    }
}

pub(super) fn write_exr_frame(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[f32],
    alpha_mode: AlphaMode,
    float32: bool,
) -> Result<u64, String> {
    let w = width as usize;
    let h = height as usize;
    if float32 {
        exr::prelude::write_rgba_file(path, w, h, |x, y| {
            let idx = (y * w + x) * 4;
            apply_alpha_mode_pixel(rgba, idx, alpha_mode)
        })
        .map_err(|e| format!("write EXR 32f {}: {e}", path.display()))?;
    } else {
        exr::prelude::write_rgba_file(path, w, h, |x, y| {
            let idx = (y * w + x) * 4;
            let (r, g, b, a) = apply_alpha_mode_pixel(rgba, idx, alpha_mode);
            (
                exr::prelude::f16::from_f32(r),
                exr::prelude::f16::from_f32(g),
                exr::prelude::f16::from_f32(b),
                exr::prelude::f16::from_f32(a),
            )
        })
        .map_err(|e| format!("write EXR 16f {}: {e}", path.display()))?;
    }
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

pub(super) fn write_png_frame(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[f32],
    alpha_mode: AlphaMode,
    bit16: bool,
) -> Result<u64, String> {
    let file =
        std::fs::File::create(path).map_err(|e| format!("create PNG {}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    let pixels = (width as usize) * (height as usize);
    if bit16 {
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut data = Vec::with_capacity(pixels * 8);
        for p in 0..pixels {
            let (r, g, b, a) = apply_alpha_mode_pixel(rgba, p * 4, alpha_mode);
            for ch in [r, g, b, a] {
                let v = (ch.clamp(0.0, 1.0) * 65535.0).round() as u16;
                data.extend_from_slice(&v.to_be_bytes());
            }
        }
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(&data))
            .map_err(|e| format!("write PNG 16-bit {}: {e}", path.display()))?;
    } else {
        encoder.set_depth(png::BitDepth::Eight);
        let mut data = Vec::with_capacity(pixels * 4);
        for p in 0..pixels {
            let (r, g, b, a) = apply_alpha_mode_pixel(rgba, p * 4, alpha_mode);
            for ch in [r, g, b, a] {
                data.push((ch.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(&data))
            .map_err(|e| format!("write PNG 8-bit {}: {e}", path.display()))?;
    }
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

pub(super) fn write_wav_sidecar(
    path: &Path,
    interleaved_f32: &[f32],
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
) -> Result<u64, String> {
    use std::io::Write;
    let bytes_per_sample = u32::from(bits_per_sample / 8);
    let data_bytes = (interleaved_f32.len() as u32).saturating_mul(bytes_per_sample);
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(block_align);
    let file =
        std::fs::File::create(path).map_err(|e| format!("create WAV {}: {e}", path.display()))?;
    let mut w = std::io::BufWriter::new(file);
    let mut write_all = |b: &[u8]| w.write_all(b).map_err(|e| format!("write WAV: {e}"));
    write_all(b"RIFF")?;
    write_all(&36u32.saturating_add(data_bytes).to_le_bytes())?;
    write_all(b"WAVE")?;
    write_all(b"fmt ")?;
    write_all(&16u32.to_le_bytes())?;
    write_all(&1u16.to_le_bytes())?;
    write_all(&channels.to_le_bytes())?;
    write_all(&sample_rate.to_le_bytes())?;
    write_all(&byte_rate.to_le_bytes())?;
    write_all(&block_align.to_le_bytes())?;
    write_all(&bits_per_sample.to_le_bytes())?;
    write_all(b"data")?;
    write_all(&data_bytes.to_le_bytes())?;
    if bits_per_sample == 16 {
        for &s in interleaved_f32 {
            let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            write_all(&v.to_le_bytes())?;
        }
    } else {
        for &s in interleaved_f32 {
            let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
            let bytes = v.to_le_bytes();
            write_all(&bytes[..3])?;
        }
    }
    w.flush().map_err(|e| format!("flush WAV: {e}"))?;
    drop(w);
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}
