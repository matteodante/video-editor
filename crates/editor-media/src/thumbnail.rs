use crate::cpu_decoder::CpuDecoder;
use crate::decode::{DecodeError, plain_error};
use crate::probe::probe_media;
use editor_types::{FrameInfo, PixelFormat};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct EncodedImage {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct FilmstripTile {
    pub index: usize,
    pub timestamp: f64,
    pub width: u32,
    pub height: u32,
    pub path: Option<PathBuf>,
    pub png: Vec<u8>,
}

fn fit_bounds(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 || max_w == 0 || max_h == 0 {
        return (1, 1);
    }
    let scale = (max_w as f64 / src_w as f64)
        .min(max_h as f64 / src_h as f64)
        .min(1.0);
    let w = ((src_w as f64 * scale).round() as u32).max(1);
    let h = ((src_h as f64 * scale).round() as u32).max(1);
    (w, h)
}

#[inline]
fn ycbcr_to_rgb8(y: f32, cb: f32, cr: f32, full_range: bool) -> [u8; 3] {
    let (yn, cbn, crn) = if full_range {
        (y, cb - 0.5, cr - 0.5)
    } else {
        (
            (y - 16.0 / 255.0) * (255.0 / 219.0),
            (cb - 128.0 / 255.0) * (255.0 / 224.0),
            (cr - 128.0 / 255.0) * (255.0 / 224.0),
        )
    };
    let r = yn + 1.5748 * crn;
    let g = yn - 0.187324 * cbn - 0.468124 * crn;
    let b = yn + 1.8556 * cbn;
    let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    [to_u8(r), to_u8(g), to_u8(b)]
}

fn yuv_planes_to_resized_rgb24(
    info: &FrameInfo,
    planes: &[Vec<u8>; 2],
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
    let sw = info.width as usize;
    let sh = info.height as usize;
    let cw = sw.div_ceil(2);
    let ch = info.format.chroma_height(info.height) as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let wide = info.format.bytes_per_sample() == 2;
    let p210 = info.format == PixelFormat::P210;
    let full_range = info.color.range == editor_types::Range::Full;
    let y_plane = &planes[0];
    let uv_plane = &planes[1];

    let sample_y = |x: usize, y: usize| -> f32 {
        let idx = y * sw + x;
        if wide {
            let b = idx * 2;
            let raw = u16::from_le_bytes([y_plane[b], y_plane[b + 1]]) >> 6;
            raw as f32 / 1023.0
        } else {
            y_plane[idx] as f32 / 255.0
        }
    };
    let sample_uv = |x: usize, y: usize| -> (f32, f32) {
        let cx = (x / 2).min(cw - 1);
        let cy = (if p210 { y } else { y / 2 }).min(ch - 1);
        let idx = (cy * cw + cx) * 2;
        if wide {
            let b = idx * 2;
            let u = (u16::from_le_bytes([uv_plane[b], uv_plane[b + 1]]) >> 6) as f32 / 1023.0;
            let v = (u16::from_le_bytes([uv_plane[b + 2], uv_plane[b + 3]]) >> 6) as f32 / 1023.0;
            (u, v)
        } else {
            (
                uv_plane[idx] as f32 / 255.0,
                uv_plane[idx + 1] as f32 / 255.0,
            )
        }
    };

    let mut rgb = vec![0u8; dw * dh * 3];
    for dy in 0..dh {
        let sy_f = if dh > 1 {
            (dy as f32 + 0.5) * (sh as f32 / dh as f32) - 0.5
        } else {
            0.0
        };
        let sy0 = (sy_f.floor().max(0.0) as usize).min(sh - 1);
        let sy1 = (sy0 + 1).min(sh - 1);
        let fy = (sy_f - sy0 as f32).clamp(0.0, 1.0);

        for dx in 0..dw {
            let sx_f = if dw > 1 {
                (dx as f32 + 0.5) * (sw as f32 / dw as f32) - 0.5
            } else {
                0.0
            };
            let sx0 = (sx_f.floor().max(0.0) as usize).min(sw - 1);
            let sx1 = (sx0 + 1).min(sw - 1);
            let fx = (sx_f - sx0 as f32).clamp(0.0, 1.0);

            let y00 = sample_y(sx0, sy0);
            let y10 = sample_y(sx1, sy0);
            let y01 = sample_y(sx0, sy1);
            let y11 = sample_y(sx1, sy1);
            let y_val =
                (y00 * (1.0 - fx) + y10 * fx) * (1.0 - fy) + (y01 * (1.0 - fx) + y11 * fx) * fy;

            let (u00, v00) = sample_uv(sx0, sy0);
            let (u10, v10) = sample_uv(sx1, sy0);
            let (u01, v01) = sample_uv(sx0, sy1);
            let (u11, v11) = sample_uv(sx1, sy1);
            let u_val =
                (u00 * (1.0 - fx) + u10 * fx) * (1.0 - fy) + (u01 * (1.0 - fx) + u11 * fx) * fy;
            let v_val =
                (v00 * (1.0 - fx) + v10 * fx) * (1.0 - fy) + (v01 * (1.0 - fx) + v11 * fx) * fy;

            let px = ycbcr_to_rgb8(y_val, u_val, v_val, full_range);
            let out = (dy * dw + dx) * 3;
            rgb[out] = px[0];
            rgb[out + 1] = px[1];
            rgb[out + 2] = px[2];
        }
    }
    rgb
}

fn encode_rgba8_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder
            .write_header()
            .map_err(|e| plain_error("png", e.to_string()))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| plain_error("png", e.to_string()))?;
    }
    Ok(out)
}

fn encode_rgb24_png(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder
            .write_header()
            .map_err(|e| plain_error("png", e.to_string()))?;
        writer
            .write_image_data(rgb)
            .map_err(|e| plain_error("png", e.to_string()))?;
    }
    Ok(out)
}

fn unique_temp_path(path: &Path) -> PathBuf {
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut os = path.as_os_str().to_os_string();
    os.push(format!(".tmp.{}.{seq}", std::process::id()));
    PathBuf::from(os)
}

fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> Result<(), DecodeError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| plain_error("thumbnail", format!("mkdir: {e}")))?;
    }
    let tmp = unique_temp_path(path);
    if let Err(e) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(plain_error(
            "thumbnail",
            format!("write {}: {e}", tmp.display()),
        ));
    }
    let mut last_err = None;
    for attempt in 0..8 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < 7 => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(5 * (attempt + 1)));
            }
            Err(e) => {
                last_err = Some(e);
                break;
            }
        }
    }
    if let Some(e) = last_err {
        let _ = std::fs::remove_file(&tmp);
        return Err(plain_error(
            "thumbnail",
            format!("rename {}: {e}", path.display()),
        ));
    }
    Ok(())
}

/// What `read` makes of the file at `path`: read again in software when the hardware opens the stream and then refuses
/// its pictures, as VideoToolbox does after a jump into an H.264 open GOP.
fn read_with_fallback<T>(
    path: &Path,
    read: impl Fn(CpuDecoder) -> Result<T, DecodeError>,
) -> Result<T, DecodeError> {
    let decoder = CpuDecoder::open(path)?;
    let hardware = decoder.is_hardware();
    match read(decoder) {
        Err(_) if hardware => read(CpuDecoder::open_software(path)?),
        done => done,
    }
}

fn resize_rgba8(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Result<Vec<u8>, DecodeError> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return Err(plain_error(
            "thumbnail",
            format!("invalid image dimensions {src_w}x{src_h} -> {dst_w}x{dst_h}"),
        ));
    }
    let expected_len = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| plain_error("thumbnail", "image dimensions overflow"))?;
    if src.len() != expected_len {
        return Err(plain_error(
            "thumbnail",
            format!(
                "truncated RGBA buffer: expected {expected_len} bytes for {src_w}x{src_h}, got {}",
                src.len()
            ),
        ));
    }
    if src_w == dst_w && src_h == dst_h {
        return Ok(src.to_vec());
    }
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let mut out = vec![0u8; dw * dh * 4];
    for dy in 0..dh {
        let sy_f = if dh > 1 {
            (dy as f32 + 0.5) * (sh as f32 / dh as f32) - 0.5
        } else {
            0.0
        };
        let sy0 = (sy_f.floor().max(0.0) as usize).min(sh.saturating_sub(1));
        let sy1 = (sy0 + 1).min(sh.saturating_sub(1));
        let fy = (sy_f - sy0 as f32).clamp(0.0, 1.0);
        for dx in 0..dw {
            let sx_f = if dw > 1 {
                (dx as f32 + 0.5) * (sw as f32 / dw as f32) - 0.5
            } else {
                0.0
            };
            let sx0 = (sx_f.floor().max(0.0) as usize).min(sw.saturating_sub(1));
            let sx1 = (sx0 + 1).min(sw.saturating_sub(1));
            let fx = (sx_f - sx0 as f32).clamp(0.0, 1.0);
            let sample = |x: usize, y: usize| -> [f32; 4] {
                let i = (y * sw + x) * 4;
                let a = src[i + 3] as f32 / 255.0;
                [
                    (src[i] as f32 / 255.0) * a,
                    (src[i + 1] as f32 / 255.0) * a,
                    (src[i + 2] as f32 / 255.0) * a,
                    a,
                ]
            };
            let p00 = sample(sx0, sy0);
            let p10 = sample(sx1, sy0);
            let p01 = sample(sx0, sy1);
            let p11 = sample(sx1, sy1);
            let w00 = (1.0 - fx) * (1.0 - fy);
            let w10 = fx * (1.0 - fy);
            let w01 = (1.0 - fx) * fy;
            let w11 = fx * fy;
            let pr = p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11;
            let pg = p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11;
            let pb = p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11;
            let pa = (p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11).clamp(0.0, 1.0);
            let (r, g, b) = if pa > 1e-6 {
                (
                    (pr / pa).clamp(0.0, 1.0),
                    (pg / pa).clamp(0.0, 1.0),
                    (pb / pa).clamp(0.0, 1.0),
                )
            } else {
                (0.0, 0.0, 0.0)
            };
            let dst = (dy * dw + dx) * 4;
            out[dst] = (r * 255.0 + 0.5) as u8;
            out[dst + 1] = (g * 255.0 + 0.5) as u8;
            out[dst + 2] = (b * 255.0 + 0.5) as u8;
            out[dst + 3] = (pa * 255.0 + 0.5) as u8;
        }
    }
    Ok(out)
}

pub fn extract_thumbnail(
    path: &Path,
    at_seconds: f64,
    max_width: u32,
    max_height: u32,
) -> Result<EncodedImage, DecodeError> {
    if crate::picture::is_svg(path) {
        let (rgba, (width, height)) = crate::svg::read_svg_fitted(path, max_width, max_height)
            .map_err(|e| plain_error("thumbnail", e))?;
        let png = encode_rgba8_png(width, height, &rgba)?;
        return Ok(EncodedImage { width, height, png });
    }
    if crate::picture::is_picture(path) {
        let (rgba, (src_w, src_h)) =
            crate::picture::read_picture_for_target(path, Some((max_width, max_height)))
                .map_err(|e| plain_error("thumbnail", e))?;
        if src_w == 0 || src_h == 0 {
            return Err(plain_error(
                "thumbnail",
                "decoded image has zero dimensions",
            ));
        }
        let (width, height) = fit_bounds(src_w, src_h, max_width, max_height);
        let resized = resize_rgba8(&rgba, src_w, src_h, width, height)?;
        let png = encode_rgba8_png(width, height, &resized)?;
        return Ok(EncodedImage { width, height, png });
    }
    read_with_fallback(path, |dec| {
        thumbnail(dec, at_seconds, max_width, max_height)
    })
}

fn thumbnail(
    mut dec: CpuDecoder,
    at_seconds: f64,
    max_width: u32,
    max_height: u32,
) -> Result<EncodedImage, DecodeError> {
    let clamped = at_seconds.max(0.0);
    let Some(frame) = dec.sample_at(clamped)? else {
        return Err(plain_error("thumbnail", "no decoded video frame found"));
    };
    let (info, planes) = frame.into_planes()?;
    let (w, h) = fit_bounds(info.width, info.height, max_width, max_height);
    let rgb = yuv_planes_to_resized_rgb24(&info, &planes, w, h);
    let png = encode_rgb24_png(w, h, &rgb)?;
    Ok(EncodedImage {
        width: w,
        height: h,
        png,
    })
}

pub fn extract_filmstrip(
    path: &Path,
    timestamps: &[f64],
    tile_width: u32,
    tile_height: u32,
    out_dir: Option<&Path>,
) -> Result<Vec<FilmstripTile>, DecodeError> {
    extract_filmstrip_with_gop(path, timestamps, tile_width, tile_height, out_dir, None)
}

/// Extracts filmstrip tiles at `timestamps`, using `gop_interval` when the caller has already
/// probed the media (or reading it directly from the open decoder's container index without
/// rescanning `mdat`).
pub fn extract_filmstrip_with_gop(
    path: &Path,
    timestamps: &[f64],
    tile_width: u32,
    tile_height: u32,
    out_dir: Option<&Path>,
    gop_interval: Option<f64>,
) -> Result<Vec<FilmstripTile>, DecodeError> {
    if timestamps.is_empty() {
        return Ok(Vec::new());
    }
    let mut indexed: Vec<(usize, f64)> = timestamps
        .iter()
        .enumerate()
        .map(|(i, &t)| (i, t.max(0.0)))
        .collect();
    indexed.sort_by(|a, b| a.1.total_cmp(&b.1));

    let min_gap = indexed
        .windows(2)
        .map(|w| (w[1].1 - w[0].1).max(0.0))
        .fold(f64::INFINITY, f64::min);

    read_with_fallback(path, |mut dec| {
        let gop = if indexed.len() < 2 {
            0.0
        } else if let Some(g) = gop_interval {
            g
        } else if let Some(g) = dec.gop_interval_seconds() {
            g
        } else {
            probe_media(path).map(|p| p.gop_interval).unwrap_or(0.0)
        };
        let keyframes_only = indexed.len() >= 2 && gop > 0.0 && min_gap >= gop * 1.5;
        // Always decode the first requested tile accurately (single-tile exact start
        // requests and the first tile of a trimmed strip must not snap back to a prior
        // keyframe in a black leader or previous shot). Sparse multi-tile strips can
        // skip non-keyframes for subsequent tiles.
        dec.set_skip_nonkey(false);
        tiles(
            dec,
            &indexed,
            tile_width,
            tile_height,
            out_dir,
            keyframes_only,
        )
    })
}

fn tiles(
    mut dec: CpuDecoder,
    ascending: &[(usize, f64)],
    tile_width: u32,
    tile_height: u32,
    out_dir: Option<&Path>,
    keyframes_only_after_first: bool,
) -> Result<Vec<FilmstripTile>, DecodeError> {
    let mut tiles = Vec::with_capacity(ascending.len());
    for (step, &(orig_idx, ts)) in ascending.iter().enumerate() {
        if step == 1 && keyframes_only_after_first {
            dec.set_skip_nonkey(true);
        }
        let Some(frame) = dec.sample_at(ts)? else {
            continue;
        };
        let (info, planes) = frame.into_planes()?;
        let (w, h) = fit_bounds(info.width, info.height, tile_width, tile_height);
        let rgb = yuv_planes_to_resized_rgb24(&info, &planes, w, h);
        let png = encode_rgb24_png(w, h, &rgb)?;
        let out_path = if let Some(dir) = out_dir {
            let ms = (ts * 1000.0).round().max(0.0) as u64;
            let file_path = dir.join(format!("frame_{ms}_{w}x{h}.png"));
            write_atomic_bytes(&file_path, &png)?;
            Some(file_path)
        } else {
            None
        };
        tiles.push(FilmstripTile {
            index: orig_idx,
            timestamp: ts,
            width: w,
            height: h,
            path: out_path,
            png,
        });
    }
    tiles.sort_by_key(|t| t.index);
    Ok(tiles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_rgba8_rejects_zero_dimensions_and_truncated_buffers() {
        assert!(resize_rgba8(&[], 0, 0, 1, 1).is_err());
        assert!(resize_rgba8(&[255; 8], 2, 2, 1, 1).is_err());
        assert!(resize_rgba8(&[255; 16], 2, 2, 0, 2).is_err());
        let dir =
            std::env::temp_dir().join(format!("editor-media-corrupt-png-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let corrupt = dir.join("corrupt.png");
        std::fs::write(&corrupt, b"\x89PNG\r\n\x1a\ntruncated").expect("write");
        assert!(extract_thumbnail(&corrupt, 0.0, 320, 320).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_tile_filmstrip_decodes_exact_nonkey_frame() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4");
        let at_zero = extract_thumbnail(&fixture, 0.0, 160, 90).expect("extract_thumbnail 0.0");
        let at_mid = extract_thumbnail(&fixture, 0.3, 160, 90).expect("extract_thumbnail 0.3");
        assert_ne!(at_zero.png, at_mid.png);
        let tiles = extract_filmstrip(&fixture, &[0.3], 160, 90, None).expect("extract_filmstrip");
        assert_eq!(tiles.len(), 1);
        assert_eq!(
            tiles[0].png, at_mid.png,
            "single-tile filmstrip must decode exact non-keyframe instead of prior keyframe"
        );
    }

    #[test]
    fn a_stream_the_hardware_refuses_after_a_jump_still_gets_its_pictures() {
        let open_gops = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures/testsrc2-256x144-30fps-bframes.mp4");
        let at_one = extract_thumbnail(&open_gops, 1.0, 160, 90).expect("extract_thumbnail");
        let tiles = extract_filmstrip(&open_gops, &[0.0, 0.5, 1.0, 1.5], 160, 90, None)
            .expect("extract_filmstrip");
        assert_eq!(tiles.len(), 4);
        assert_eq!(tiles[2].png, at_one.png);
        assert_ne!(tiles[1].png, at_one.png);
    }

    #[test]
    fn extracts_thumbnail_and_filmstrip_from_fixture() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4");
        let thumb = extract_thumbnail(&fixture, 0.5, 160, 90).expect("extract_thumbnail");
        assert!(thumb.width <= 160 && thumb.height <= 90 && thumb.width > 0);
        assert!(thumb.png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let strip_dir =
            std::env::temp_dir().join(format!("editor-media-strip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&strip_dir);
        let tiles = extract_filmstrip(&fixture, &[0.0, 0.5, 1.0], 128, 72, Some(&strip_dir))
            .expect("extract_filmstrip");
        assert_eq!(tiles.len(), 3);
        let mid_tile = &tiles[1];
        assert_eq!(
            mid_tile.path.as_deref(),
            Some(
                strip_dir
                    .join(format!(
                        "frame_500_{}x{}.png",
                        mid_tile.width, mid_tile.height
                    ))
                    .as_path()
            )
        );
        assert!(
            strip_dir
                .join(format!(
                    "frame_500_{}x{}.png",
                    mid_tile.width, mid_tile.height
                ))
                .exists()
        );

        let extra_tiles = extract_filmstrip(&fixture, &[0.25, 0.75], 128, 72, Some(&strip_dir))
            .expect("extract_filmstrip extra");
        assert_eq!(extra_tiles.len(), 2);
        assert!(
            strip_dir
                .join(format!(
                    "frame_500_{}x{}.png",
                    mid_tile.width, mid_tile.height
                ))
                .exists()
        );
        assert!(
            strip_dir
                .join(format!(
                    "frame_250_{}x{}.png",
                    extra_tiles[0].width, extra_tiles[0].height
                ))
                .exists()
        );
        let _ = std::fs::remove_dir_all(&strip_dir);
    }

    #[test]
    fn write_atomic_bytes_concurrent_calls_do_not_collide() {
        let dir =
            std::env::temp_dir().join(format!("editor-media-atomic-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target = dir.join("thumb.png");
        std::thread::scope(|s| {
            for t in 0..8 {
                let p = &target;
                s.spawn(move || {
                    for i in 0..10 {
                        let payload = vec![(t * 10 + i) as u8; 256];
                        write_atomic_bytes(p, &payload).expect("atomic write");
                    }
                });
            }
        });
        assert!(target.exists());
        let left_over_tmps: Vec<_> = std::fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(
            left_over_tmps.is_empty(),
            "leftover tmp files: {left_over_tmps:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extracts_image_thumbnails_preserving_alpha_and_aspect() {
        let dir =
            std::env::temp_dir().join(format!("editor-media-img-thumb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");

        // 400x200 PNG: left half opaque red, right half fully transparent.
        let mut rgba = vec![0u8; 400 * 200 * 4];
        for y in 0..200 {
            for x in 0..200 {
                let i = (y * 400 + x) * 4;
                rgba[i] = 240;
                rgba[i + 1] = 40;
                rgba[i + 2] = 20;
                rgba[i + 3] = 255;
            }
        }
        let png_path = dir.join("overlay.png");
        crate::picture::write_rgba8_png(&png_path, 400, 200, &rgba).expect("write png");

        let thumb = extract_thumbnail(&png_path, 0.0, 160, 160).expect("extract png thumbnail");
        assert_eq!((thumb.width, thumb.height), (160, 80));
        assert!(thumb.png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let out_path = dir.join("decoded.png");
        std::fs::write(&out_path, &thumb.png).expect("write thumb");
        let (decoded, dim) = crate::picture::read_png(&out_path).expect("read thumb png");
        assert_eq!(dim, (160, 80));
        // Left side pixel is opaque red
        let left_px = (40 * 160 + 20) * 4;
        assert!(decoded[left_px] > 220 && decoded[left_px + 3] == 255);
        // Right side pixel remains transparent
        let right_px = (40 * 160 + 140) * 4;
        assert_eq!(decoded[right_px + 3], 0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
