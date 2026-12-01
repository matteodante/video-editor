//! The v2 engine's fonts (Gate C, text; `docs/v2/SLICES.md`): a WOFF file read into its OpenType tables ([`woff`]),
//! text shaped by `harfrust` and measured as Chrome's canvas measures it on the Mac (`measureText`'s widths exactly,
//! held to Inter's table and to every family of 0.1.11's catalogue: `v2/gates/c1-layer`, README "Text: the other
//! families"), the font's bounding-box metrics as Chrome rounds them, and each glyph's outline from `skrifa`,
//! unhinted, placed in canvas pixels for the rasterizer.
//!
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

/// One font face: its OpenType data and the numbers read from it.
pub struct Face {
    font: Font,
    data: Vec<u8>,
    index: u32,
    units_per_em: f64,
    ascender: f64,
    descender: f64,
    /// Each glyph's horizontal advance in font units (`hmtx`).
    advances: Vec<f64>,
    /// Whether Blink shapes text in this face whole rather than word by word ([`gpos_space`]).
    space_in_gpos: bool,
}

/// A shaped glyph in Chrome's 16.16 fixed point: its id, advance (kerning included) and offsets, and its cluster's
/// byte index in the text.
struct Fixed {
    id: u32,
    advance: i64,
    x_offset: i64,
    y_offset: i64,
    cluster: usize,
}

/// A glyph of a shaped line: its id and its origin from the line's start, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub id: u32,
    pub x: f64,
    pub y: f64,
}

/// Metadata probed from an OpenType face inside a `.ttf`, `.otf`, or `.ttc` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbedFace {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub index: u32,
}

/// Probe all font faces inside `path` (`.ttf`, `.otf`, `.ttc`), returning an empty list for
/// unreadable, unsupported, or corrupt files.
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
    /// A face from a WOFF (1.0) file.
    pub fn from_woff(bytes: &[u8]) -> Result<Face, String> {
        Face::from_sfnt(woff::decode(bytes)?)
    }

    /// A face from single OpenType data (`index = 0`).
    pub fn from_sfnt(data: Vec<u8>) -> Result<Face, String> {
        Face::from_sfnt_index(data, 0)
    }

    /// A face from OpenType or TrueType Collection data at face `index`.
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

    /// Whether Blink shapes text in this face whole: its GPOS touches the space glyph, so a space's kerning counts.
    pub fn shapes_whole(&self) -> bool {
        self.space_in_gpos
    }

    /// The text as Blink shapes it: whole, or word by word with each space (or tab) a word of its own, each piece with
    /// its byte index.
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

    /// A piece shaped, in 16.16 fixed point at `size` px: Skia's advance cut to fixed point, HarfBuzz's kerning and
    /// offsets at its scale.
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

    /// `fontBoundingBoxAscent` and `fontBoundingBoxDescent` at `size` px: the font's `hhea` ascender and descender
    /// scaled and rounded half up to whole pixels (measured for Inter from 12 to 96 px: `round(1984 / 2048 × size)`, and
    /// on every family of the catalogue).
    pub fn metrics(&self, size: f64) -> (f64, f64) {
        let round = |v: f64| (v + 0.5).floor();
        (
            round(self.ascender * size / self.units_per_em),
            round(self.descender * size / self.units_per_em),
        )
    }

    /// Whether `size` puts the ascent or the descent exactly half a pixel off while the font's ratio to its em is not
    /// exact in binary: Chrome then rounds it up or down depending on arithmetic not yet reproduced (measured on every
    /// family from 10 to 120 px: 218 such ties of 52 479 sizes went either way, while every tie of an exact ratio went
    /// up). v2 refuses these sizes.
    pub fn metrics_tie(&self, size: f64) -> bool {
        let upem = self.units_per_em as u64;
        [self.ascender, self.descender].iter().any(|&units| {
            let v = units * size / self.units_per_em;
            let tie = (v - v.floor() - 0.5).abs() < 1e-9;
            let (mut a, mut b) = (units.abs() as u64, upem);
            while b != 0 {
                (a, b) = (b, a % b);
            }
            let den = upem / a.max(1);
            tie && !den.is_power_of_two()
        })
    }

    /// Whether the face has a glyph for `ch` (Chrome takes a character it lacks from another face).
    pub fn covers(&self, ch: char) -> bool {
        skrifa::FontRef::from_index(&self.data, self.index)
            .ok()
            .and_then(|f| f.charmap().map(ch))
            .is_some_and(|g| g.to_u32() != 0)
    }

    /// `text` shaped at `size` px with `letter_spacing` after every character: each glyph's origin from the line's start,
    /// placed as Chrome places it (fixed point within a piece, the pieces' widths added as 32-bit floats).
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

    /// One piece's width: its advances and spacing summed in fixed point, then a 32-bit float.
    fn piece_width(&self, piece: &str, size: f64, letter_spacing: f64) -> f32 {
        let spacing = (letter_spacing * 65536.0).round() as i64;
        let advances: i64 = self
            .fixed(piece, size, letter_spacing)
            .iter()
            .map(|g| g.advance)
            .sum();
        (advances + spacing * piece.chars().count() as i64) as f32 / 65536.0
    }

    /// `measureText(text).width` at `size` px with `letter_spacing` (after every character, trailing included), as
    /// Chrome computes it on the Mac (the module's notes).
    pub fn measure(&self, text: &str, size: f64, letter_spacing: f64) -> f64 {
        let width = self.pieces(text).into_iter().fold(0f32, |w, (_, piece)| {
            w + self.piece_width(piece, size, letter_spacing)
        });
        f64::from(width)
    }

    /// The outline of `glyph` at `size` px with its origin at `(x, y)` in canvas pixels (y down), each point's offset from
    /// the origin in pixels (`u` right, `v` down) mapped by `shape`, `[a, b, c, d]` for `(a u + c v, b u + d v)`:
    /// `[1, 0, 0, 1]` upright; an italic made from the upright as Skia makes one is `[1, 0, -slant, 1]` (each point moved
    /// right by `slant` px for every px above the origin); a turned or flipped text's matrix comes first. Appended to
    /// `out`.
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

/// Font units to canvas pixels, y flipped, the offset from the origin mapped by `shape`.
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
