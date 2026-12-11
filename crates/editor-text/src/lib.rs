//! Chrome's arithmetic, measured: each glyph's advance is Skia's (the font's own, `units × size / upem` as a 32-bit
//! float) cut to 16.16 fixed point, its kerning HarfBuzz's at a scale of `size × 65536` (rounded per glyph); a run's
//! advances add up in fixed point and become a 32-bit float once; the text is shaped word by word, each space a word of
//! its own and the words' widths added as 32-bit floats, unless the face's GPOS touches its space (Blink then shapes the
//! whole text, so a space's kerning counts); letter-spacing goes after every character, in fixed point.
//!
//! A line of mixed scripts and directions goes through [`shape_line`]: Unicode BiDi, a face per grapheme cluster from a
//! [`FaceChain`], then each run shaped, the left-to-right ones by the same word-by-word arithmetic.

mod bitmap;
mod cluster;
mod color;
mod gpos_space;
mod line;
pub mod woff;

pub use cluster::{cluster_covered, cluster_script, is_default_ignorable, is_emoji_cluster};
pub use harfrust::{Script, Tag};
pub use line::{
    ClusterGlyph, FaceChain, LineCluster, LineRun, RunCluster, ShapedLine, shape_line,
    shape_line_slice, shape_line_with_level,
};

use editor_types::text::PathVerb;
use harfrust::{Buffer, Direction, Feature, Font, ShapeOptions, ShaperFont, shape};
use skrifa::instance::NormalizedCoord;
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::tables::head::MacStyle;
use skrifa::raw::tables::os2::SelectionFlags;
use skrifa::raw::{FileRef, TableProvider};
use skrifa::string::StringId;
use skrifa::{MetadataProvider, instance::LocationRef, instance::Size};
use std::sync::Arc;

/// How a piece of text is shaped: its direction and script guessed (as Blink shapes a word), left to right with its
/// script guessed, or right to left as one run of `script` with the text on either side as context.
#[derive(Clone, Copy)]
enum Props<'a> {
    Guess,
    LeftToRight,
    RightToLeft {
        script: Script,
        before: &'a str,
        after: &'a str,
    },
}

/// `text` shaped as Chrome shapes it: with letter-spacing, the optional ligatures and contextual alternates off (Blink
/// turns `liga`, `clig`, `dlig`, `hlig` and `calt` off then, as CSS asks; measured: Inter's "->" is one glyph at spacing
/// 0 and two otherwise).
fn shaped(font: &Font, text: &str, letter_spacing: f64, props: Props<'_>) -> Option<Buffer> {
    let shaper = ShaperFont::new(font);
    let mut buffer = Buffer::new();
    buffer.push_str(text);
    match props {
        Props::Guess => {}
        Props::LeftToRight => buffer.set_direction(Direction::LeftToRight),
        Props::RightToLeft {
            script,
            before,
            after,
        } => {
            buffer.set_direction(Direction::RightToLeft);
            buffer.set_script(Some(script));
            buffer.set_pre_context(before);
            buffer.set_post_context(after);
        }
    }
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

/// A face: one font of a file, at one location of its design space. Clones and instances share the file's bytes.
#[derive(Clone)]
pub struct Face {
    font: Font,
    data: Arc<Vec<u8>>,
    index: u32,
    units_per_em: f64,
    ascender: f64,
    descender: f64,
    advances: Arc<[f64]>,
    space_in_gpos: bool,
    coords: Arc<[NormalizedCoord]>,
    color: bool,
    bitmaps: Arc<bitmap::Cache>,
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

/// A glyph of a shaped run: `x` from the run's start, added up in 32-bit floats, `cluster` the byte offset of its
/// shaper cluster in the run's text, `left..right` the run-relative span of its advance.
struct Placed {
    id: u32,
    x: f32,
    y: f64,
    cluster: usize,
    left: f64,
    right: f64,
}

struct RunShape {
    glyphs: Vec<Placed>,
    width: f32,
}

/// A variation axis of a face, in user units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub tag: Tag,
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbedFace {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub index: u32,
    /// The `wght` axis range of a variable face, rounded to whole weights.
    pub weight_axis: Option<(u16, u16)>,
    /// Whether the face draws colour glyphs (`COLR`, `sbix` or `CBDT`).
    pub color: bool,
    /// The characters the face maps to a glyph, as inclusive ranges in ascending order.
    pub coverage: Vec<(u32, u32)>,
}

fn coverage_ranges(font_ref: &skrifa::FontRef<'_>) -> Vec<(u32, u32)> {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for (c, glyph) in font_ref.charmap().mappings() {
        if glyph.to_u32() == 0 {
            continue;
        }
        match ranges.last_mut() {
            Some((_, end)) if c == *end + 1 => *end = c,
            Some((_, end)) if c <= *end => {}
            _ => ranges.push((c, c)),
        }
    }
    ranges.sort_unstable();
    ranges
}

pub fn probe_font_bytes(bytes: &[u8]) -> Vec<ProbedFace> {
    let Ok(file) = FileRef::new(bytes) else {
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
        let weight_axis = font_ref
            .axes()
            .iter()
            .find(|a| a.tag() == Tag::new(b"wght"))
            .map(|a| {
                let w = |v: f32| v.round().clamp(1.0, 1000.0) as u16;
                (w(a.min_value()), w(a.max_value()))
            })
            .filter(|(lo, hi)| lo < hi);
        let color = font_ref.colr().is_ok() || font_ref.sbix().is_ok() || font_ref.cbdt().is_ok();
        Some(ProbedFace {
            family,
            weight,
            italic,
            index,
            weight_axis,
            color,
            coverage: coverage_ranges(&font_ref),
        })
    };
    match file {
        FileRef::Font(font_ref) => probe_one(0, font_ref).into_iter().collect(),
        FileRef::Collection(ttc) => (0..ttc.len())
            .filter_map(|i| ttc.get(i).ok().and_then(|f| probe_one(i, f)))
            .collect(),
    }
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
    probe_font_bytes(&bytes)
}

fn advances_at(reference: &skrifa::FontRef<'_>, coords: &[NormalizedCoord]) -> Arc<[f64]> {
    let glyph_metrics = reference.glyph_metrics(Size::unscaled(), LocationRef::new(coords));
    (0..glyph_metrics.glyph_count())
        .map(|g| {
            f64::from(
                glyph_metrics
                    .advance_width(skrifa::GlyphId::new(g))
                    .unwrap_or(0.0),
            )
        })
        .collect()
}

impl Face {
    pub fn from_woff(bytes: &[u8]) -> Result<Face, String> {
        Face::from_sfnt(woff::decode(bytes)?)
    }

    pub fn from_sfnt(data: Vec<u8>) -> Result<Face, String> {
        Face::from_sfnt_index(data, 0)
    }

    pub fn from_sfnt_index(data: Vec<u8>, index: u32) -> Result<Face, String> {
        Face::from_shared(Arc::new(data), index)
    }

    /// The font at `index` of a file whose bytes other faces may share.
    pub fn from_shared(data: Arc<Vec<u8>>, index: u32) -> Result<Face, String> {
        let source: Arc<dyn AsRef<[u8]> + Send + Sync> = data.clone();
        let font = Font::new(source, index).ok_or("not an OpenType font")?;
        let reference = skrifa::FontRef::from_index(&data, index)
            .map_err(|e| format!("not an OpenType font: {e}"))?;
        let metrics = reference.metrics(Size::unscaled(), LocationRef::default());
        // Chrome takes the ascent and descent from `hhea` (CoreText), whatever `USE_TYPO_METRICS` says: Nanum Gothic's
        // typo ascender would put its 24 px ascent at 21 where Chrome measures 20
        let hhea = reference
            .hhea()
            .map_err(|e| format!("no hhea table: {e}"))?;
        let advances = advances_at(&reference, &[]);
        let color =
            reference.colr().is_ok() || reference.sbix().is_ok() || reference.cbdt().is_ok();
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
            coords: Arc::from(Vec::new()),
            color,
            bitmaps: Arc::new(bitmap::Cache::default()),
        })
    }

    fn reference(&self) -> Option<skrifa::FontRef<'_>> {
        skrifa::FontRef::from_index(&self.data, self.index).ok()
    }

    fn location(&self) -> LocationRef<'_> {
        LocationRef::new(&self.coords)
    }

    /// The face's variation axes (none for a static face).
    pub fn axes(&self) -> Vec<Axis> {
        self.reference().map_or_else(Vec::new, |f| {
            f.axes()
                .iter()
                .map(|a| Axis {
                    tag: a.tag(),
                    min: a.min_value(),
                    default: a.default_value(),
                    max: a.max_value(),
                })
                .collect()
        })
    }

    /// This face at another location of its design space, in user units (`wght` 700, ...); axes not named take their
    /// defaults, values are clamped to each axis's range. Shaping, advances, outlines and colour glyphs follow the
    /// location; the ascent and descent stay the default instance's. The default location is this file's default face.
    pub fn instance(&self, variations: &[(Tag, f32)]) -> Face {
        let font = self
            .font
            .instance_builder()
            .variations(variations.iter())
            .build();
        let coords: Vec<NormalizedCoord> = font.normalized_coords().to_vec();
        let default = coords.iter().all(|c| *c == NormalizedCoord::ZERO);
        let (font, coords) = if default {
            (self.font.default_instance(), Vec::new())
        } else {
            (font, coords)
        };
        let advances = match self.reference() {
            Some(reference) => advances_at(&reference, &coords),
            None => Arc::clone(&self.advances),
        };
        Face {
            font,
            coords: Arc::from(coords),
            advances,
            data: Arc::clone(&self.data),
            bitmaps: Arc::clone(&self.bitmaps),
            ..*self
        }
    }

    /// Whether the face has colour glyphs (`COLR`, `sbix` or `CBDT`).
    pub fn has_color_glyphs(&self) -> bool {
        self.color
    }

    pub fn shapes_whole(&self) -> bool {
        self.space_in_gpos
    }

    pub fn units_per_em(&self) -> f64 {
        self.units_per_em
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

    fn fixed(&self, piece: &str, size: f64, letter_spacing: f64, props: Props<'_>) -> Vec<Fixed> {
        let Some(buffer) = shaped(&self.font, piece, letter_spacing, props) else {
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
                // the shaper's advance at a varied location is the rounded one; at the default location the font's
                // advances are whole units, so rounding changes nothing there
                Fixed {
                    id: info.glyph_id,
                    advance: skia + em(pos.x_advance - own.round() as i32),
                    x_offset: em(pos.x_offset),
                    y_offset: em(pos.y_offset),
                    cluster: info.cluster as usize,
                }
            })
            .collect()
    }

    /// A left-to-right run, word by word.
    fn shape_ltr(&self, text: &str, size: f64, letter_spacing: f64, props: Props<'_>) -> RunShape {
        let spacing = (letter_spacing * 65536.0).round() as i64;
        let mut glyphs = Vec::new();
        let mut piece_start = 0f32;
        for (at, piece) in self.pieces(text) {
            let starts: Vec<usize> = piece.char_indices().map(|(i, _)| i).collect();
            let fixed = self.fixed(piece, size, letter_spacing, props);
            let mut pen = 0i64;
            for g in &fixed {
                let before = spacing * starts.partition_point(|&b| b < g.cluster) as i64;
                let x = pen + g.x_offset + before;
                let left = f64::from(piece_start) + (pen + before) as f64 / 65536.0;
                glyphs.push(Placed {
                    id: g.id,
                    x: piece_start + x as f32 / 65536.0,
                    y: -(g.y_offset as f64) / 65536.0,
                    cluster: at + g.cluster,
                    left,
                    right: left + g.advance as f64 / 65536.0,
                });
                pen += g.advance;
            }
            let advances: i64 = fixed.iter().map(|g| g.advance).sum();
            piece_start += (advances + spacing * piece.chars().count() as i64) as f32 / 65536.0;
        }
        RunShape {
            glyphs,
            width: piece_start,
        }
    }

    /// A right-to-left run, shaped whole; letter-spacing goes after each cluster in visual order (to its right).
    fn shape_rtl(
        &self,
        text: &str,
        size: f64,
        letter_spacing: f64,
        (script, before, after): (Script, &str, &str),
    ) -> RunShape {
        let spacing = (letter_spacing * 65536.0).round() as i64;
        let fixed = self.fixed(
            text,
            size,
            letter_spacing,
            Props::RightToLeft {
                script,
                before,
                after,
            },
        );
        let mut starts: Vec<usize> = fixed.iter().map(|g| g.cluster).collect();
        starts.sort_unstable();
        starts.dedup();
        let chars_in = |cluster: usize| -> i64 {
            let i = starts.partition_point(|&s| s < cluster);
            let end = starts
                .get(i + 1)
                .copied()
                .unwrap_or(text.len())
                .min(text.len());
            text.get(cluster..end)
                .map_or(0, |s| s.chars().count() as i64)
        };
        let mut glyphs = Vec::with_capacity(fixed.len());
        let (mut pen, mut spaced) = (0i64, 0i64);
        for (i, g) in fixed.iter().enumerate() {
            let x = pen + g.x_offset + spaced;
            let left = (pen + spaced) as f64 / 65536.0;
            glyphs.push(Placed {
                id: g.id,
                x: x as f32 / 65536.0,
                y: -(g.y_offset as f64) / 65536.0,
                cluster: g.cluster,
                left,
                right: left + g.advance as f64 / 65536.0,
            });
            pen += g.advance;
            if fixed.get(i + 1).is_none_or(|n| n.cluster != g.cluster) {
                spaced += spacing * chars_in(g.cluster);
            }
        }
        RunShape {
            glyphs,
            width: (pen + spacing * text.chars().count() as i64) as f32 / 65536.0,
        }
    }

    pub fn metrics(&self, size: f64) -> (f64, f64) {
        let round = |v: f64| (v + 0.5).floor();
        (
            round(self.ascender * size / self.units_per_em),
            round(self.descender * size / self.units_per_em),
        )
    }

    pub fn covers(&self, ch: char) -> bool {
        self.font.charmap().map_unicode(ch).is_some()
    }

    /// The glyph `ch` maps to, if any.
    pub fn glyph_id(&self, ch: char) -> Option<u32> {
        self.font.charmap().map_unicode(ch).map(|g| g.to_u32())
    }

    /// Whether the face draws the whole grapheme `cluster` without `.notdef`: every character but the default
    /// ignorables maps to a glyph (as written, composed or decomposed; a variation sequence through the `cmap`'s
    /// format 14 subtable where the face has one).
    pub fn covers_cluster(&self, cluster: &str) -> bool {
        let charmap = self.font.charmap();
        cluster::cluster_covered(
            cluster,
            &|c| charmap.map_unicode(c).is_some(),
            &|c, selector| charmap.map_unicode_variant(c, selector).is_some(),
        )
    }

    pub fn glyphs(&self, text: &str, size: f64, letter_spacing: f64) -> Vec<Glyph> {
        self.shape_ltr(text, size, letter_spacing, Props::Guess)
            .glyphs
            .iter()
            .map(|g| Glyph {
                id: g.id,
                x: f64::from(g.x),
                y: g.y,
            })
            .collect()
    }

    pub fn measure(&self, text: &str, size: f64, letter_spacing: f64) -> f64 {
        f64::from(
            self.shape_ltr(text, size, letter_spacing, Props::Guess)
                .width,
        )
    }

    pub fn outline(
        &self,
        glyph: u32,
        size: f64,
        (x, y): (f64, f64),
        shape: [f64; 4],
        out: &mut Vec<PathVerb>,
    ) {
        let Some(font) = self.reference() else {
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
            DrawSettings::unhinted(Size::unscaled(), self.location()),
            &mut pen,
        );
    }

    /// The outline of `glyph` in font units mapped to the canvas through `m` (`x' = a·x + c·y + e`,
    /// `y' = b·x + d·y + f`).
    fn outline_mapped(&self, glyph: u32, m: [f64; 6], out: &mut Vec<PathVerb>) {
        let Some(font) = self.reference() else {
            return;
        };
        let Some(outline) = font.outline_glyphs().get(skrifa::GlyphId::new(glyph)) else {
            return;
        };
        let mut pen = MappedPen { out, m };
        let _ = outline.draw(
            DrawSettings::unhinted(Size::unscaled(), self.location()),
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

struct MappedPen<'a> {
    out: &'a mut Vec<PathVerb>,
    m: [f64; 6],
}

impl MappedPen<'_> {
    fn at(&self, px: f32, py: f32) -> [f32; 2] {
        let [a, b, c, d, e, f] = self.m;
        let (x, y) = (f64::from(px), f64::from(py));
        [(a * x + c * y + e) as f32, (b * x + d * y + f) as f32]
    }
}

impl OutlinePen for MappedPen<'_> {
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

/// The map from a glyph's font units (y up) to the canvas that [`Face::outline`] draws through: scaled to `size`,
/// flipped, through `shape` (`[a, b, c, d]`) and moved to `origin`.
fn glyph_to_canvas(
    units_per_em: f64,
    size: f64,
    (x, y): (f64, f64),
    [a, b, c, d]: [f64; 4],
) -> [f64; 6] {
    let s = size / units_per_em;
    [a * s, b * s, -c * s, -d * s, x, y]
}

/// `p ∘ q`: `q` first, then `p`.
fn compose(p: [f64; 6], q: [f64; 6]) -> [f64; 6] {
    [
        p[0] * q[0] + p[2] * q[1],
        p[1] * q[0] + p[3] * q[1],
        p[0] * q[2] + p[2] * q[3],
        p[1] * q[2] + p[3] * q[3],
        p[0] * q[4] + p[2] * q[5] + p[4],
        p[1] * q[4] + p[3] * q[5] + p[5],
    ]
}
