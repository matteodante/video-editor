use editor_types::AlphaMode;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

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

/// Writes an OpenEXR 16-bit half-float frame directly from raw `Rgba16Float` GPU readback bytes
/// without expanding to intermediate `f32` buffers.
pub(super) fn write_exr16_from_f16_bytes(
    path: &Path,
    width: u32,
    height: u32,
    raw: &[u8],
    row_bytes: usize,
    alpha_mode: AlphaMode,
) -> Result<u64, String> {
    let w = width as usize;
    let h = height as usize;
    let one = exr::prelude::f16::from_f32(1.0);
    exr::prelude::write_rgba_file(path, w, h, |x, y| {
        let off = y * row_bytes + x * 8;
        let r = exr::prelude::f16::from_bits(u16::from_le_bytes([raw[off], raw[off + 1]]));
        let g = exr::prelude::f16::from_bits(u16::from_le_bytes([raw[off + 2], raw[off + 3]]));
        let b = exr::prelude::f16::from_bits(u16::from_le_bytes([raw[off + 4], raw[off + 5]]));
        let a = exr::prelude::f16::from_bits(u16::from_le_bytes([raw[off + 6], raw[off + 7]]));
        match alpha_mode {
            AlphaMode::None => (r, g, b, one),
            AlphaMode::Straight => {
                let af = a.to_f32().clamp(0.0, 1.0);
                (r, g, b, exr::prelude::f16::from_f32(af))
            }
            AlphaMode::Premultiplied => {
                let af = a.to_f32().clamp(0.0, 1.0);
                (
                    exr::prelude::f16::from_f32(r.to_f32() * af),
                    exr::prelude::f16::from_f32(g.to_f32() * af),
                    exr::prelude::f16::from_f32(b.to_f32() * af),
                    exr::prelude::f16::from_f32(af),
                )
            }
        }
    })
    .map_err(|e| format!("write EXR 16f {}: {e}", path.display()))?;
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

/// Writes an 8-bit RGBA PNG directly from GPU-packed `Rgba8Unorm` bytes (alpha mode already applied).
pub(super) fn write_png8_rgba_bytes(
    path: &Path,
    width: u32,
    height: u32,
    rgba8: &[u8],
) -> Result<u64, String> {
    let file =
        std::fs::File::create(path).map_err(|e| format!("create PNG {}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(rgba8))
        .map_err(|e| format!("write PNG 8-bit {}: {e}", path.display()))?;
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

pub(super) fn write_png16_frame(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[f32],
    alpha_mode: AlphaMode,
) -> Result<u64, String> {
    let file =
        std::fs::File::create(path).map_err(|e| format!("create PNG {}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Sixteen);
    encoder.set_compression(png::Compression::Fast);
    let pixels = (width as usize) * (height as usize);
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
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

const MAX_WAV_DATA_BYTES: u64 = u32::MAX as u64 - 36;

/// Streams interleaved `f32` stereo audio chunks directly to a WAV sidecar file on disk without
/// buffering the entire timeline PCM in memory, patching RIFF/data sizes on [`Self::finish`].
pub(super) struct StreamingWavWriter {
    path: PathBuf,
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
    writer: Option<BufWriter<std::fs::File>>,
    pcm_scratch: Vec<u8>,
    data_bytes: u64,
    total_frames: i64,
    created: bool,
    finished: bool,
}

impl StreamingWavWriter {
    pub(super) fn new(
        path: PathBuf,
        sample_rate: u32,
        channels: u16,
        bits_per_sample: u16,
    ) -> Self {
        Self {
            path,
            sample_rate,
            channels,
            bits_per_sample,
            writer: None,
            pcm_scratch: Vec::with_capacity(16 * 1024),
            data_bytes: 0,
            total_frames: 0,
            created: false,
            finished: false,
        }
    }

    fn ensure_open(&mut self) -> Result<&mut BufWriter<std::fs::File>, String> {
        if self.writer.is_none() {
            let file = std::fs::File::create(&self.path)
                .map_err(|e| format!("create WAV {}: {e}", self.path.display()))?;
            self.created = true;
            let mut w = BufWriter::with_capacity(64 * 1024, file);
            let block_align = self.channels * (self.bits_per_sample / 8);
            let byte_rate = self.sample_rate * u32::from(block_align);
            let mut header = [0u8; 44];
            header[0..4].copy_from_slice(b"RIFF");
            header[4..8].copy_from_slice(&36u32.to_le_bytes());
            header[8..12].copy_from_slice(b"WAVE");
            header[12..16].copy_from_slice(b"fmt ");
            header[16..20].copy_from_slice(&16u32.to_le_bytes());
            header[20..22].copy_from_slice(&1u16.to_le_bytes());
            header[22..24].copy_from_slice(&self.channels.to_le_bytes());
            header[24..28].copy_from_slice(&self.sample_rate.to_le_bytes());
            header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
            header[32..34].copy_from_slice(&block_align.to_le_bytes());
            header[34..36].copy_from_slice(&self.bits_per_sample.to_le_bytes());
            header[36..40].copy_from_slice(b"data");
            header[40..44].copy_from_slice(&0u32.to_le_bytes());
            w.write_all(&header)
                .map_err(|e| format!("write WAV header: {e}"))?;
            self.writer = Some(w);
        }
        self.writer
            .as_mut()
            .ok_or_else(|| "WAV writer missing".to_string())
    }

    pub(super) fn write_chunk(&mut self, interleaved_f32: &[f32]) -> Result<(), String> {
        if interleaved_f32.is_empty() {
            return Ok(());
        }
        let channels = usize::from(self.channels.max(1));
        let bytes_per_sample = if self.bits_per_sample == 16 {
            2u64
        } else {
            3u64
        };
        let n_bytes = (interleaved_f32.len() as u64)
            .checked_mul(bytes_per_sample)
            .ok_or_else(|| {
                format!(
                    "WAV sidecar {} exceeds the 4 GiB RIFF WAV limit",
                    self.path.display()
                )
            })?;
        let next_data_bytes = self
            .data_bytes
            .checked_add(n_bytes)
            .filter(|&total| total <= MAX_WAV_DATA_BYTES)
            .ok_or_else(|| {
                format!(
                    "WAV sidecar {} exceeds the 4 GiB RIFF WAV limit ({MAX_WAV_DATA_BYTES} payload bytes)",
                    self.path.display()
                )
            })?;
        self.pcm_scratch.clear();
        if self.bits_per_sample == 16 {
            self.pcm_scratch.reserve(interleaved_f32.len() * 2);
            for &s in interleaved_f32 {
                let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                self.pcm_scratch.extend_from_slice(&v.to_le_bytes());
            }
        } else {
            self.pcm_scratch.reserve(interleaved_f32.len() * 3);
            for &s in interleaved_f32 {
                let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                let b = v.to_le_bytes();
                self.pcm_scratch.extend_from_slice(&b[..3]);
            }
        }
        let bytes = std::mem::take(&mut self.pcm_scratch);
        let res = self
            .ensure_open()?
            .write_all(&bytes)
            .map_err(|e| format!("write WAV: {e}"));
        self.pcm_scratch = bytes;
        res?;
        self.data_bytes = next_data_bytes;
        self.total_frames += (interleaved_f32.len() / channels) as i64;
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<(u64, i64), String> {
        let Some(mut w) = self.writer.take() else {
            self.finished = true;
            return Ok((0, 0));
        };
        w.flush().map_err(|e| format!("flush WAV: {e}"))?;
        let mut file = w
            .into_inner()
            .map_err(|e| format!("finalize WAV buffer: {}", e.error()))?;
        let data_u32 = u32::try_from(self.data_bytes)
            .ok()
            .filter(|&d| d <= u32::MAX - 36)
            .ok_or_else(|| {
                format!(
                    "WAV sidecar {} exceeds the 4 GiB RIFF WAV limit",
                    self.path.display()
                )
            })?;
        let riff_u32 = 36u32 + data_u32;
        file.seek(SeekFrom::Start(4))
            .and_then(|_| file.write_all(&riff_u32.to_le_bytes()))
            .and_then(|_| file.seek(SeekFrom::Start(40)))
            .and_then(|_| file.write_all(&data_u32.to_le_bytes()))
            .and_then(|_| file.flush())
            .map_err(|e| format!("patch WAV header {}: {e}", self.path.display()))?;
        drop(file);
        self.finished = true;
        let bytes = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        Ok((bytes, self.total_frames))
    }
}

impl Drop for StreamingWavWriter {
    fn drop(&mut self) {
        drop(self.writer.take());
        if self.created && !self.finished {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_wav_matches_single_shot_and_removes_partial_on_drop() {
        let dir = std::env::temp_dir().join(format!("perf3-wav-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let samples: Vec<f32> = (0..10_000)
            .map(|i| ((i as f32 * 0.017).sin() * 0.75).clamp(-1.0, 1.0))
            .collect();

        for bits in [16u16, 24u16] {
            let p_one = dir.join(format!("one_{bits}.wav"));
            let p_stream = dir.join(format!("stream_{bits}.wav"));
            let mut single = StreamingWavWriter::new(p_one.clone(), 48_000, 2, bits);
            single.write_chunk(&samples).expect("single wav");
            let (one_bytes, one_frames) = single.finish().expect("finish single");

            let mut sw = StreamingWavWriter::new(p_stream.clone(), 48_000, 2, bits);
            for chunk in samples.chunks(1024) {
                sw.write_chunk(chunk).expect("stream chunk");
            }
            let (bytes, frames) = sw.finish().expect("finish stream wav");
            let b_one = std::fs::read(&p_one).expect("read one");
            let b_stream = std::fs::read(&p_stream).expect("read stream");
            let expected_data = (samples.len() * usize::from(bits / 8)) as u32;
            assert_eq!(bytes, one_bytes);
            assert_eq!(frames, one_frames);
            assert_eq!(bytes as usize, 44 + expected_data as usize);
            assert_eq!(&b_stream[0..4], b"RIFF");
            assert_eq!(
                u32::from_le_bytes(b_stream[4..8].try_into().expect("riff")),
                36 + expected_data
            );
            assert_eq!(&b_stream[36..40], b"data");
            assert_eq!(
                u32::from_le_bytes(b_stream[40..44].try_into().expect("data")),
                expected_data
            );
            assert_eq!(b_one, b_stream, "WAV parity mismatch for {bits}-bit");
        }

        let p_aborted = dir.join("aborted.wav");
        {
            let mut sw = StreamingWavWriter::new(p_aborted.clone(), 48_000, 2, 16);
            sw.write_chunk(&samples[..512]).expect("write before drop");
            assert!(p_aborted.exists());
        }
        assert!(
            !p_aborted.exists(),
            "unfinished StreamingWavWriter must delete partial file on drop"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn streaming_wav_rejects_4gib_overflow_and_cleans_up_on_any_error() {
        let dir = std::env::temp_dir().join(format!("perf3-wav-err-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);

        // 1. 4 GiB RIFF payload limit: exact boundary allowed, +2 bytes rejected, partial cleaned up.
        let p_limit = dir.join("limit.wav");
        {
            let mut sw = StreamingWavWriter::new(p_limit.clone(), 48_000, 2, 16);
            sw.write_chunk(&[0.25, -0.25]).expect("open wav");
            assert!(p_limit.exists());
            sw.data_bytes = MAX_WAV_DATA_BYTES - 2;
            sw.write_chunk(&[0.5]).expect("exact 4 GiB RIFF boundary");
            assert_eq!(sw.data_bytes, MAX_WAV_DATA_BYTES);
            let err = sw
                .write_chunk(&[0.5])
                .expect_err("must reject exceeding 4 GiB RIFF limit");
            assert!(err.contains("4 GiB"), "unexpected error: {err}");
            sw.data_bytes = u64::MAX;
            assert!(sw.write_chunk(&[0.5]).is_err());
        }
        assert!(
            !p_limit.exists(),
            "4 GiB limit error without finish must remove partial WAV file"
        );

        // 2. Partial file created before `self.writer` is populated (e.g. header write error in
        //    `ensure_open`) must still be deleted on drop.
        let p_header_fail = dir.join("header-fail.wav");
        std::fs::write(&p_header_fail, b"RIFF").expect("seed file");
        {
            let mut sw = StreamingWavWriter::new(p_header_fail.clone(), 48_000, 2, 16);
            sw.created = true;
            assert!(sw.writer.is_none());
        }
        assert!(
            !p_header_fail.exists(),
            "Drop must delete created file even when writer was never stored"
        );

        // 3. Error during `finish()` header patch (simulated via read-only file handle) must NOT
        //    mark `finished = true` and must delete the unpatched file on drop.
        let p_finish_fail = dir.join("finish-fail.wav");
        std::fs::write(&p_finish_fail, [0u8; 44]).expect("seed unpatched wav");
        let ro = std::fs::File::open(&p_finish_fail).expect("open read-only");
        let mut sw = StreamingWavWriter::new(p_finish_fail.clone(), 48_000, 2, 16);
        sw.created = true;
        sw.writer = Some(BufWriter::new(ro));
        let err = sw
            .finish()
            .expect_err("finish on read-only handle must fail header patch");
        assert!(err.contains("patch WAV header"), "unexpected error: {err}");
        assert!(
            !p_finish_fail.exists(),
            "failed finish() must delete unpatched WAV file"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
