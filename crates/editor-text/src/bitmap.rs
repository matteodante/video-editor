//! Bitmap glyphs (`sbix`, `CBDT`): the strike nearest at or above the size, its PNG or BGRA pixels as premultiplied
//! RGBA8, placed by the bitmap's bearings, decoded once per glyph and strike.

use crate::{Face, compose, glyph_to_canvas};
use editor_types::text::{Affine, TextImage};
use skrifa::raw::model::glyph::bitmap::{Origin, Pixels};
use skrifa::raw::types::GlyphId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A glyph's decoded bitmap at one strike; `None` where it cannot be drawn.
type Decoded = Option<Arc<TextImage>>;

/// Decoded bitmaps by glyph and strike size.
#[derive(Default)]
pub(crate) struct Cache(Mutex<HashMap<(u32, u16), Decoded>>);

fn fnv1a(width: u32, height: u32, rgba: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in width
        .to_le_bytes()
        .iter()
        .chain(&height.to_le_bytes())
        .chain(rgba)
    {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn premultiply(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
    let m = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
    [m(r), m(g), m(b), a]
}

/// A PNG as premultiplied RGBA8.
fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let pixels = (info.width as usize).checked_mul(info.height as usize)?;
    let mut rgba = Vec::with_capacity(pixels * 4);
    match info.color_type {
        png::ColorType::Rgba => {
            for p in buf.as_chunks::<4>().0 {
                rgba.extend(premultiply(p[0], p[1], p[2], p[3]));
            }
        }
        png::ColorType::Rgb => {
            for p in buf.as_chunks::<3>().0 {
                rgba.extend([p[0], p[1], p[2], 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for p in buf.as_chunks::<2>().0 {
                rgba.extend(premultiply(p[0], p[0], p[0], p[1]));
            }
        }
        png::ColorType::Grayscale => {
            for &v in &buf {
                rgba.extend([v, v, v, 255]);
            }
        }
        png::ColorType::Indexed => return None,
    }
    (rgba.len() == pixels * 4).then_some((info.width, info.height, rgba))
}

impl Face {
    /// Whether the face has bitmap glyphs (`sbix`, `CBDT` or `EBDT`).
    pub fn has_bitmaps(&self) -> bool {
        !self.font.bitmap_strikes().is_empty()
    }

    /// The colour bitmap of `glyph` for `size` px from the strike nearest at or above it (else the largest), with the
    /// map from its pixels (origin at the image's top-left corner) to the canvas, the glyph placed as
    /// [`Face::outline`] places an outline. `None` where the face has no colour bitmap for the glyph (a mask bitmap
    /// counts as none).
    pub fn bitmap_glyph(
        &self,
        glyph: u32,
        size: f64,
        origin: (f64, f64),
        shape: [f64; 4],
    ) -> Option<(Arc<TextImage>, Affine)> {
        let strikes = self.font.bitmap_strikes();
        if strikes.is_empty() {
            return None;
        }
        let bitmap = strikes.select_bitmap(GlyphId::new(glyph), Some(size as f32))?;
        let key = (glyph, bitmap.ppem());
        let image = {
            let mut cache = self.bitmaps.0.lock().ok()?;
            cache
                .entry(key)
                .or_insert_with(|| {
                    let (width, height, rgba) = match bitmap.pixels() {
                        Pixels::Png(bytes) => decode_png(bytes)?,
                        Pixels::Bgra(bgra) => {
                            let (w, h) = (bgra.width(), bgra.height());
                            let rgba = bgra
                                .data()
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .flat_map(|p| [p[2], p[1], p[0], p[3]])
                                .collect();
                            (w, h, rgba)
                        }
                        Pixels::Mask(_) => return None,
                    };
                    Some(Arc::new(TextImage {
                        id: fnv1a(width, height, &rgba),
                        width,
                        height,
                        rgba,
                    }))
                })
                .clone()?
        };
        // the image's top-left corner in font units (y up) from the glyph origin: the outer bearings in font units,
        // the inner ones in strike pixels
        let upem = self.units_per_em;
        let (kx, ky) = (
            upem / f64::from(bitmap.ppem_x()),
            upem / f64::from(bitmap.ppem_y()),
        );
        let left = f64::from(bitmap.x_bearing()) + f64::from(bitmap.inner_x_bearing()) * kx;
        let top = f64::from(bitmap.y_bearing())
            + match bitmap.origin() {
                Origin::TopLeft => f64::from(bitmap.inner_y_bearing()) * ky,
                Origin::BottomLeft => {
                    (f64::from(bitmap.inner_y_bearing()) + f64::from(bitmap.height())) * ky
                }
            };
        // image pixels to font units, then font units to the canvas
        let pixels_to_units = [kx, 0.0, 0.0, -ky, left, top];
        let m = compose(glyph_to_canvas(upem, size, origin, shape), pixels_to_units);
        Some((image, m.map(|v| v as f32)))
    }
}
