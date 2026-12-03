//! Chrome's arithmetic, measured: each glyph's advance is Skia's (the font's own, `units × size / upem` as a 32-bit
//! float) cut to 16.16 fixed point, its kerning HarfBuzz's at a scale of `size × 65536` (rounded per glyph); a run's
//! advances add up in fixed point and become a 32-bit float once; the text is shaped word by word, each space a word of
//! its own and the words' widths added as 32-bit floats, unless the face's GPOS touches its space (Blink then shapes the
//! whole text, so a space's kerning counts); letter-spacing goes after every character, in fixed point.

mod gpos_space;
pub mod woff;

use editor_types::text::PathVerb;
use harfrust::{Buffer, Feature, Font, ShapeOptions, ShaperFont, Tag, shape};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::tables::head::MacStyle;
use skrifa::raw::tables::os2::SelectionFlags;
use skrifa::raw::{FileRef, TableProvider};
use skrifa::string::StringId;
use skrifa::{MetadataProvider, instance::LocationRef, instance::Size};

/// `text` shaped as Chrome shapes it: with letter-spacing, the optional ligatures and contextual alternates off (Blink
/// turns `liga`, `clig`, `dlig`, `hlig` and `calt` off then, as CSS asks; measured: Inter's "->" is one glyph at spacing
/// 0 and two otherwise).
fn shaped(font: &Font, text: &str, letter_spacing: f64) -> Option<Buffer> {
    let shaper = ShaperFont::new(font);
    let mut buffer = Buffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let off: Vec<Feature> = if letter_spacing == 0.0 {
        Vec::new()
    } else {
        [b"liga", b"clig", b"dlig", b"hlig", b"calt"]
            .iter()
            .map(|t| Feature::new(Tag::new(t), 0, ..))
            .collect()
    };
    shape(&shaper, &mut buffer, ShapeOptions::new().features(&off)).ok()?;
    Some(buffer)
}

pub struct Face {
    font: Font,
    data: Vec<u8>,
    index: u32,
    units_per_em: f64,
    ascender: f64,
    descender: f64,
    advances: Vec<f64>,
    space_in_gpos: bool,
}

struct Fixed {
    id: u32,
    advance: i64,
    x_offset: i64,
    y_offset: i64,
    cluster: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub id: u32,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbedFace {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub index: u32,
}

pub fn probe_font_file(path: &std::path::Path) -> Vec<ProbedFace> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    if !matches!(ext.as_deref(), Some("ttf" | "otf" | "ttc")) {
        return Vec::new();
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let Ok(file) = FileRef::new(&bytes) else {
        return Vec::new();
    };
    let probe_one = |index: u32, font_ref: skrifa::FontRef<'_>| -> Option<ProbedFace> {
        let raw_name = font_ref
            .localized_strings(StringId::TYPOGRAPHIC_FAMILY_NAME)
            .english_or_first()
            .or_else(|| {
                font_ref
                    .localized_strings(StringId::FAMILY_NAME)
                    .english_or_first()
            })?;
        let family = raw_name.chars().collect::<String>().trim().to_owned();
        if family.is_empty() || family.starts_with('.') {
            return None;
        }
        let os2 = font_ref.os2().ok();
        let weight = os2
            .as_ref()
            .map_or(400, |t| t.us_weight_class())
            .clamp(100, 900);
        let italic = os2.as_ref().is_some_and(|t| {
            let sel = t.fs_selection();
            sel.contains(SelectionFlags::ITALIC) || sel.contains(SelectionFlags::OBLIQUE)
        }) || font_ref
            .head()
            .is_ok_and(|h| h.mac_style().contains(MacStyle::ITALIC));
        Some(ProbedFace {
            family,
            weight,
            italic,
            index,
        })
    };
    match file {
        FileRef::Font(font_ref) => probe_one(0, font_ref).into_iter().collect(),
        FileRef::Collection(ttc) => (0..ttc.len())
            .filter_map(|i| ttc.get(i).ok().and_then(|f| probe_one(i, f)))
            .collect(),
    }
}

impl Face {
    pub fn from_woff(bytes: &[u8]) -> Result<Face, String> {
        Face::from_sfnt(woff::decode(bytes)?)
    }

    pub fn from_sfnt(data: Vec<u8>) -> Result<Face, String> {
        Face::from_sfnt_index(data, 0)
    }

    pub fn from_sfnt_index(data: Vec<u8>, index: u32) -> Result<Face, String> {
        let font = Font::new(data.clone(), index).ok_or("not an OpenType font")?;
        let reference = skrifa::FontRef::from_index(&data, index)
            .map_err(|e| format!("not an OpenType font: {e}"))?;
        let metrics = reference.metrics(Size::unscaled(), LocationRef::default());
        // Chrome takes the ascent and descent from `hhea` (CoreText), whatever `USE_TYPO_METRICS` says: Nanum Gothic's
        // typo ascender would put its 24 px ascent at 21 where Chrome measures 20
        let hhea = reference
            .hhea()
            .map_err(|e| format!("no hhea table: {e}"))?;
        let glyph_metrics = reference.glyph_metrics(Size::unscaled(), LocationRef::default());
        let advances = (0..glyph_metrics.glyph_count())
            .map(|g| {
                f64::from(
                    glyph_metrics
                        .advance_width(skrifa::GlyphId::new(g))
                        .unwrap_or(0.0),
                )
            })
            .collect();
        let space_in_gpos = reference
            .charmap()
            .map(' ')
            .is_some_and(|space| gpos_space::space_in_gpos(&reference, space.to_u32()));
        Ok(Face {
            units_per_em: f64::from(metrics.units_per_em),
            ascender: f64::from(hhea.ascender().to_i16()),
            descender: -f64::from(hhea.descender().to_i16()),
            advances,
            space_in_gpos,
            font,
            data,
            index,
        })
    }

    pub fn shapes_whole(&self) -> bool {
        self.space_in_gpos
    }

    fn pieces<'t>(&self, text: &'t str) -> Vec<(usize, &'t str)> {
        if self.space_in_gpos {
            return vec![(0, text)];
        }
        let mut out = Vec::new();
        let mut start = 0;
        for (i, ch) in text.char_indices() {
            if ch == ' ' || ch == '\t' {
                if start < i {
                    out.push((start, &text[start..i]));
                }
                out.push((i, &text[i..i + ch.len_utf8()]));
                start = i + ch.len_utf8();
            }
        }
        if start < text.len() {
            out.push((start, &text[start..]));
        }
        out
    }

    fn fixed(&self, piece: &str, size: f64, letter_spacing: f64) -> Vec<Fixed> {
        let Some(buffer) = shaped(&self.font, piece, letter_spacing) else {
            return Vec::new();
        };
        // HarfBuzz's scale (`SkiaScalarToHarfBuzzPosition(size)`) and its multiplier for font units
        let x_scale = (size as f32 * 65536.0) as i64;
        let mult = (x_scale << 16) / self.units_per_em as i64;
        let em = |v: i32| (i64::from(v) * mult + 32768) >> 16;
        buffer
            .glyph_infos()
            .iter()
            .zip(buffer.glyph_positions())
            .map(|(info, pos)| {
                let own = self
                    .advances
                    .get(info.glyph_id as usize)
                    .copied()
                    .unwrap_or(0.0);
                let skia = ((own * size / self.units_per_em) as f32 * 65536.0) as i64;
                Fixed {
                    id: info.glyph_id,
                    advance: skia + em(pos.x_advance - own as i32),
                    x_offset: em(pos.x_offset),
                    y_offset: em(pos.y_offset),
                    cluster: info.cluster as usize,
                }
            })
            .collect()
    }

    pub fn metrics(&self, size: f64) -> (f64, f64) {
        let round = |v: f64| (v + 0.5).floor();
        (
            round(self.ascender * size / self.units_per_em),
            round(self.descender * size / self.units_per_em),
        )
    }

    pub fn covers(&self, ch: char) -> bool {
        skrifa::FontRef::from_index(&self.data, self.index)
            .ok()
            .and_then(|f| f.charmap().map(ch))
            .is_some_and(|g| g.to_u32() != 0)
    }

    pub fn glyphs(&self, text: &str, size: f64, letter_spacing: f64) -> Vec<Glyph> {
        let spacing = (letter_spacing * 65536.0).round() as i64;
        let mut out = Vec::new();
        let mut piece_start = 0f32;
        for (at, piece) in self.pieces(text) {
            let starts: Vec<usize> = piece.char_indices().map(|(i, _)| i).collect();
            let mut pen = 0i64;
            for g in self.fixed(piece, size, letter_spacing) {
                let chars_before = starts.partition_point(|&b| b < g.cluster) as i64;
                let x = pen + g.x_offset + spacing * chars_before;
                out.push(Glyph {
                    id: g.id,
                    x: f64::from(piece_start + x as f32 / 65536.0),
                    y: -(g.y_offset as f64) / 65536.0,
                });
                pen += g.advance;
            }
            let _ = at;
            piece_start += self.piece_width(piece, size, letter_spacing);
        }
        out
    }

    fn piece_width(&self, piece: &str, size: f64, letter_spacing: f64) -> f32 {
        let spacing = (letter_spacing * 65536.0).round() as i64;
        let advances: i64 = self
            .fixed(piece, size, letter_spacing)
            .iter()
            .map(|g| g.advance)
            .sum();
        (advances + spacing * piece.chars().count() as i64) as f32 / 65536.0
    }

    pub fn measure(&self, text: &str, size: f64, letter_spacing: f64) -> f64 {
        let width = self.pieces(text).into_iter().fold(0f32, |w, (_, piece)| {
            w + self.piece_width(piece, size, letter_spacing)
        });
        f64::from(width)
    }

    pub fn outline(
        &self,
        glyph: u32,
        size: f64,
        (x, y): (f64, f64),
        shape: [f64; 4],
        out: &mut Vec<PathVerb>,
    ) {
        let Ok(font) = skrifa::FontRef::from_index(&self.data, self.index) else {
            return;
        };
        let Some(outline) = font.outline_glyphs().get(skrifa::GlyphId::new(glyph)) else {
            return;
        };
        let scale = size / self.units_per_em;
        let mut pen = Pen {
            out,
            scale,
            x,
            y,
            shape,
        };
        let _ = outline.draw(
            DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
            &mut pen,
        );
    }
}

struct Pen<'a> {
    out: &'a mut Vec<PathVerb>,
    scale: f64,
    x: f64,
    y: f64,
    shape: [f64; 4],
}

impl Pen<'_> {
    fn at(&self, px: f32, py: f32) -> [f32; 2] {
        let (u, v) = (f64::from(px) * self.scale, -f64::from(py) * self.scale);
        let [a, b, c, d] = self.shape;
        [
            (self.x + (a * u + c * v)) as f32,
            (self.y + (b * u + d * v)) as f32,
        ]
    }
}

impl OutlinePen for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.out.push(PathVerb::Move(p));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.at(x, y);
        self.out.push(PathVerb::Line(p));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, p) = (self.at(cx, cy), self.at(x, y));
        self.out.push(PathVerb::Quad(c, p));
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (a, b, p) = (self.at(ax, ay), self.at(bx, by), self.at(x, y));
        self.out.push(PathVerb::Cubic(a, b, p));
    }
    fn close(&mut self) {
        self.out.push(PathVerb::Close);
    }
}
