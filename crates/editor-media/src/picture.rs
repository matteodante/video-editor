use std::fs::File;
use std::io::Read;
use std::path::Path;

pub fn is_svg(file: &Path) -> bool {
    file.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

pub fn is_picture(file: &Path) -> bool {
    file.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" | "tga" | "svg"
        )
    })
}

pub fn read_picture(file: &Path) -> Result<(Vec<u8>, (u32, u32)), String> {
    read_picture_for_target(file, None)
}

pub fn read_picture_for_target(
    file: &Path,
    target: Option<(u32, u32)>,
) -> Result<(Vec<u8>, (u32, u32)), String> {
    if is_svg(file) {
        return match target {
            Some((tw, th)) => crate::svg::read_svg_for_target(file, tw, th),
            None => crate::svg::read_svg(file),
        };
    }
    if file
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        return read_png(file);
    }
    let decoded = crate::encode::decode_video_frame_rgba(file, 0)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let rgba = decoded
        .rgba
        .into_iter()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect();
    Ok((rgba, (decoded.width, decoded.height)))
}

pub(crate) fn image_dimensions_from_header(path: &Path) -> Option<(u32, u32)> {
    let mut file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.by_ref().take(65536).read_to_end(&mut buf).ok()?;
    if buf.starts_with(b"\x89PNG\r\n\x1a\n") {
        let decoder = png::Decoder::new(std::io::Cursor::new(&buf));
        if let Ok(reader) = decoder.read_info() {
            let info = reader.info();
            return Some((info.width, info.height));
        }
    }
    if (buf.starts_with(b"GIF87a") || buf.starts_with(b"GIF89a")) && buf.len() >= 10 {
        let w = u16::from_le_bytes([buf[6], buf[7]]) as u32;
        let h = u16::from_le_bytes([buf[8], buf[9]]) as u32;
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    if buf.starts_with(b"RIFF") && buf.get(8..12) == Some(b"WEBP") {
        if buf.get(12..16) == Some(b"VP8 ") && buf.len() >= 30 {
            let w = (u16::from_le_bytes([buf[26], buf[27]]) & 0x3fff) as u32;
            let h = (u16::from_le_bytes([buf[28], buf[29]]) & 0x3fff) as u32;
            return Some((w, h));
        }
        if buf.get(12..16) == Some(b"VP8X") && buf.len() >= 30 {
            let w = 1 + (buf[24] as u32 | ((buf[25] as u32) << 8) | ((buf[26] as u32) << 16));
            let h = 1 + (buf[27] as u32 | ((buf[28] as u32) << 8) | ((buf[29] as u32) << 16));
            return Some((w, h));
        }
    }
    if buf.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        while i + 9 < buf.len() {
            if buf[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = buf[i + 1];
            if marker == 0xd9 || marker == 0xda {
                break;
            }
            let len = u16::from_be_bytes([buf[i + 2], buf[i + 3]]) as usize;
            if len < 2 || i + 2 + len > buf.len() {
                break;
            }
            if matches!(
                marker,
                0xc0 | 0xc1
                    | 0xc2
                    | 0xc3
                    | 0xc5
                    | 0xc6
                    | 0xc7
                    | 0xc9
                    | 0xca
                    | 0xcb
                    | 0xcd
                    | 0xce
                    | 0xcf
            ) && len >= 7
            {
                let h = u16::from_be_bytes([buf[i + 5], buf[i + 6]]) as u32;
                let w = u16::from_be_bytes([buf[i + 7], buf[i + 8]]) as u32;
                if w > 0 && h > 0 {
                    return Some((w, h));
                }
            }
            i += 2 + len;
        }
    }
    None
}

pub fn read_png(file: &Path) -> Result<(Vec<u8>, (u32, u32)), String> {
    let what = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let f = std::fs::File::open(file).map_err(|e| what(&e))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(f));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| what(&e))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| what(&"too large"))?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| what(&e))?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        other => return Err(what(&format!("a {other:?} PNG"))),
    };
    Ok((rgba, (info.width, info.height)))
}

pub fn write_rgba8_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "PNG dimensions overflow".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA buffer length {} does not match {width}x{height} ({expected} bytes)",
            rgba.len()
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .and_then(|mut w| w.write_image_data(rgba))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_picture_recognizes_common_still_formats_and_excludes_video() {
        for name in [
            "a.png", "a.PNG", "b.jpg", "b.JPEG", "c.webp", "d.bmp", "e.tif", "f.tiff", "g.tga",
            "h.svg", "h.SVG",
        ] {
            assert!(is_picture(Path::new(name)), "expected picture for {name}");
        }
        for name in ["clip.mp4", "clip.mov", "anim.gif", "sound.wav", "noext"] {
            assert!(
                !is_picture(Path::new(name)),
                "unexpected picture for {name}"
            );
        }
    }

    #[test]
    fn read_picture_decodes_non_png_bmp_still_to_rgba8() {
        // Minimal 2x2 24-bit bottom-up BMP: bottom row = (red, green), top row = (blue, white).
        let mut bmp = Vec::new();
        // BITMAPFILEHEADER (14 bytes)
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&70u32.to_le_bytes()); // file size: 14 + 40 + 16
        bmp.extend_from_slice(&0u32.to_le_bytes()); // reserved
        bmp.extend_from_slice(&54u32.to_le_bytes()); // pixel offset
        // BITMAPINFOHEADER (40 bytes)
        bmp.extend_from_slice(&40u32.to_le_bytes()); // header size
        bmp.extend_from_slice(&2i32.to_le_bytes()); // width
        bmp.extend_from_slice(&2i32.to_le_bytes()); // height (positive = bottom-up)
        bmp.extend_from_slice(&1u16.to_le_bytes()); // planes
        bmp.extend_from_slice(&24u16.to_le_bytes()); // bpp
        bmp.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        bmp.extend_from_slice(&16u32.to_le_bytes()); // image size
        bmp.extend_from_slice(&[0u8; 16]); // dpi + colors
        // Bottom row (y=1): BGR(0,0,255)=red, BGR(0,255,0)=green + 2 pad bytes
        bmp.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
        // Top row (y=0): BGR(255,0,0)=blue, BGR(255,255,255)=white + 2 pad bytes
        bmp.extend_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]);

        let dir = std::env::temp_dir().join(format!("editor-media-pic-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let bmp_path = dir.join("still.bmp");
        std::fs::write(&bmp_path, &bmp).expect("write bmp");

        let (rgba, dim) = read_picture(&bmp_path).expect("decode bmp via read_picture");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(dim, (2, 2));
        assert_eq!(
            rgba,
            vec![
                0, 0, 255, 255, // top-left: blue
                255, 255, 255, 255, // top-right: white
                255, 0, 0, 255, // bottom-left: red
                0, 255, 0, 255, // bottom-right: green
            ]
        );
    }

    #[test]
    fn read_picture_decodes_32bit_bgr0_bmp_with_opaque_alpha() {
        // Minimal 2x1 32-bit BI_RGB BMP (FFmpeg decodes as AV_PIX_FMT_BGR0 with pad byte 0).
        let mut bmp = Vec::new();
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&62u32.to_le_bytes()); // 14 + 40 + 8
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&2i32.to_le_bytes());
        bmp.extend_from_slice(&1i32.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&8u32.to_le_bytes());
        bmp.extend_from_slice(&[0u8; 16]);
        // BGR0(0,0,255,0)=red, BGR0(0,255,0,0)=green
        bmp.extend_from_slice(&[0, 0, 255, 0, 0, 255, 0, 0]);

        let dir = std::env::temp_dir().join(format!("editor-media-bgr0-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("still32.bmp");
        std::fs::write(&path, &bmp).expect("write 32-bit bmp");

        let (rgba, dim) = read_picture(&path).expect("decode 32-bit bgr0 bmp");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(dim, (2, 1));
        assert_eq!(rgba, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn read_picture_decodes_jfif_jpeg_using_bt601_full_range() {
        // 8x8 pure green (0, 255, 0) baseline JFIF JPEG; BT.709 would shift green down to ~216.
        const GREEN_JPG: &[u8] = &[
            255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 0, 0, 72, 0, 72, 0, 0, 255, 192, 0,
            17, 8, 0, 8, 0, 8, 3, 1, 17, 0, 2, 17, 1, 3, 17, 1, 255, 196, 0, 31, 0, 0, 1, 5, 1, 1,
            1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0,
            181, 16, 0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125, 1, 2, 3, 0, 4, 17, 5, 18,
            33, 49, 65, 6, 19, 81, 97, 7, 34, 113, 20, 50, 129, 145, 161, 8, 35, 66, 177, 193, 21,
            82, 209, 240, 36, 51, 98, 114, 130, 9, 10, 22, 23, 24, 25, 26, 37, 38, 39, 40, 41, 42,
            52, 53, 54, 55, 56, 57, 58, 67, 68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89,
            90, 99, 100, 101, 102, 103, 104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 131,
            132, 133, 134, 135, 136, 137, 138, 146, 147, 148, 149, 150, 151, 152, 153, 154, 162,
            163, 164, 165, 166, 167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186,
            194, 195, 196, 197, 198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217,
            218, 225, 226, 227, 228, 229, 230, 231, 232, 233, 234, 241, 242, 243, 244, 245, 246,
            247, 248, 249, 250, 255, 196, 0, 31, 1, 0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0,
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 255, 196, 0, 181, 17, 0, 2, 1, 2, 4, 4, 3, 4, 7,
            5, 4, 4, 0, 1, 2, 119, 0, 1, 2, 3, 17, 4, 5, 33, 49, 6, 18, 65, 81, 7, 97, 113, 19, 34,
            50, 129, 8, 20, 66, 145, 161, 177, 193, 9, 35, 51, 82, 240, 21, 98, 114, 209, 10, 22,
            36, 52, 225, 37, 241, 23, 24, 25, 26, 38, 39, 40, 41, 42, 53, 54, 55, 56, 57, 58, 67,
            68, 69, 70, 71, 72, 73, 74, 83, 84, 85, 86, 87, 88, 89, 90, 99, 100, 101, 102, 103,
            104, 105, 106, 115, 116, 117, 118, 119, 120, 121, 122, 130, 131, 132, 133, 134, 135,
            136, 137, 138, 146, 147, 148, 149, 150, 151, 152, 153, 154, 162, 163, 164, 165, 166,
            167, 168, 169, 170, 178, 179, 180, 181, 182, 183, 184, 185, 186, 194, 195, 196, 197,
            198, 199, 200, 201, 202, 210, 211, 212, 213, 214, 215, 216, 217, 218, 226, 227, 228,
            229, 230, 231, 232, 233, 234, 242, 243, 244, 245, 246, 247, 248, 249, 250, 255, 219, 0,
            67, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 255, 219, 0, 67, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 255, 221, 0, 4, 0, 1, 255,
            218, 0, 12, 3, 1, 0, 2, 17, 3, 17, 0, 63, 0, 250, 194, 191, 229, 124, 255, 0, 138, 115,
            255, 217,
        ];
        let dir = std::env::temp_dir().join(format!("editor-media-jpg-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("green.jpg");
        std::fs::write(&path, GREEN_JPG).expect("write jpg");

        let (rgba, dim) = read_picture(&path).expect("decode jpeg via read_picture");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(dim, (8, 8));
        assert!(rgba[0] <= 10, "expected near-zero red, got {}", rgba[0]);
        assert!(
            rgba[1] >= 248,
            "expected near-255 green (BT.601), got {}",
            rgba[1]
        );
        assert!(rgba[2] <= 10, "expected near-zero blue, got {}", rgba[2]);
        assert_eq!(rgba[3], 255);
    }
}
