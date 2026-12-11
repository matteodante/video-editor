//! A line of text in any mix of scripts and directions: Unicode BiDi (UAX #9) over the line as one paragraph, a face
//! for each grapheme cluster, runs where the face, the embedding level or a right-to-left run's script changes,
//! reordered for display (rule L2), each shaped on its own.

use crate::cluster::cluster_script;
use crate::{Face, Props, RunShape, Script};
use std::ops::Range;
use unicode_bidi::{BidiInfo, Level, ParagraphBidiInfo};
use unicode_segmentation::UnicodeSegmentation;

/// The faces a line may draw with: index 0 is the text's own face.
pub trait FaceChain {
    fn face(&self, index: usize) -> &Face;
    /// A face (loaded if need be) covering the whole grapheme `cluster`, or `None` (the text's own face then draws it).
    /// `script` is the cluster's, a Common cluster (punctuation, digits, emoji) taking the script of the text around
    /// it.
    fn fallback(&mut self, cluster: &str, script: Script) -> Option<usize>;
}

/// A shaped glyph. `x` is from the line's start, `y` the baseline offset (down), `cluster` the byte offset of the start
/// of the grapheme cluster the glyph belongs to (a ligature over several clusters belongs to the first).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClusterGlyph {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub cluster: usize,
}

/// A grapheme cluster's span in a run: `start..end` its bytes in the line, `x0..x1` the line-relative extent of its
/// advances and the letter-spacing after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunCluster {
    pub start: usize,
    pub end: usize,
    pub x0: f64,
    pub x1: f64,
}

/// A run of one face, embedding level and (right to left) script. `range` is its bytes in the line, `x` its left edge
/// and `glyphs` left to right.
#[derive(Clone, Debug, PartialEq)]
pub struct LineRun {
    pub face: usize,
    pub range: Range<usize>,
    pub rtl: bool,
    pub x: f64,
    pub width: f64,
    pub glyphs: Vec<ClusterGlyph>,
    /// The run's grapheme clusters, left to right.
    pub clusters: Vec<RunCluster>,
}

/// A shaped line: its runs in visual order, left to right.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ShapedLine {
    pub runs: Vec<LineRun>,
    pub width: f64,
}

/// A grapheme cluster of a shaped line in reading order: its bytes, its visual extent and its glyphs as
/// `(run, glyph)` indices. A cluster a ligature took in has no glyphs and an empty extent at the ligature's trailing
/// edge.
#[derive(Clone, Debug, PartialEq)]
pub struct LineCluster {
    pub range: Range<usize>,
    pub run: usize,
    pub x0: f64,
    pub x1: f64,
    pub glyphs: Vec<(usize, usize)>,
}

impl ShapedLine {
    /// The line's grapheme clusters in reading order.
    pub fn clusters(&self) -> Vec<LineCluster> {
        let mut out: Vec<LineCluster> = Vec::new();
        for (ri, run) in self.runs.iter().enumerate() {
            let base = out.len();
            let mut by_start: Vec<(usize, usize)> = Vec::with_capacity(run.clusters.len());
            for (i, c) in run.clusters.iter().enumerate() {
                by_start.push((c.start, base + i));
                out.push(LineCluster {
                    range: c.start..c.end,
                    run: ri,
                    x0: c.x0,
                    x1: c.x1,
                    glyphs: Vec::new(),
                });
            }
            by_start.sort_unstable();
            for (gi, g) in run.glyphs.iter().enumerate() {
                if let Ok(k) = by_start.binary_search_by_key(&g.cluster, |&(start, _)| start) {
                    out[by_start[k].1].glyphs.push((ri, gi));
                }
            }
        }
        out.sort_by_key(|c| c.range.start);
        out
    }
}

/// Whether `text` has a character that can open a right-to-left run (strong R or AL, an Arabic number, or an
/// explicit right-to-left mark, embedding, override or isolate). Text without one is all at level 0 when
/// the paragraph base direction is left-to-right.
fn may_have_rtl(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            u32::from(c),
            0x0590..=0x08FF
                | 0x200F
                | 0x202B
                | 0x202E
                | 0x2066..=0x2069
                | 0xFB1D..=0xFDFF
                | 0xFE70..=0xFEFF
                | 0x10800..=0x10FFF
                | 0x1E800..=0x1EFFF
        )
    })
}

/// Each grapheme's embedding level within `line_range` of `paragraph` after UAX #9 rules L1
/// (trailing whitespace back to the paragraph's level), inheriting `default_rtl` when supplied or
/// detecting the paragraph's direction from `paragraph`'s first strong character.
fn levels(
    paragraph: &str,
    line_range: Range<usize>,
    starts: &[usize],
    default_rtl: Option<bool>,
) -> Vec<u8> {
    if default_rtl != Some(true) && !may_have_rtl(paragraph) {
        return vec![0; starts.len()];
    }
    let default_level = default_rtl.map(|rtl| if rtl { Level::rtl() } else { Level::ltr() });
    let info = ParagraphBidiInfo::new(paragraph, default_level);
    let per_byte = info.reordered_levels(line_range);
    starts
        .iter()
        .map(|&s| per_byte.get(s).map_or(0, |l| l.number()))
        .collect()
}

struct Itemized {
    graphemes: Range<usize>,
    face: usize,
    level: u8,
    script: Script,
}

/// `text` as one line of `size` px with `letter_spacing` after every character, its clusters drawn by `chain`.
///
/// Face choice per grapheme: a Common or Inherited cluster (spaces, punctuation, digits, joiners) keeps the face of the
/// last cluster of a real script when that face covers it; otherwise the text's own face draws it if it covers it;
/// otherwise `chain.fallback`. Right-to-left runs are shaped whole in their script; left-to-right runs keep the
/// word-by-word arithmetic of [`Face::glyphs`], a whole face at one level as one unit, so text the own face covers, with nothing right to
/// left, gives exactly [`Face::glyphs`] and [`Face::measure`].
pub fn shape_line(
    text: &str,
    size: f64,
    letter_spacing: f64,
    chain: &mut dyn FaceChain,
) -> ShapedLine {
    shape_line_with_level(text, size, letter_spacing, None, chain)
}

/// Shapes a single line with an optional explicit paragraph base direction (`default_rtl`), so
/// wrapped continuation lines of a right-to-left paragraph preserve RTL ordering even when the
/// wrapped line starts with digits or Latin text.
pub fn shape_line_with_level(
    text: &str,
    size: f64,
    letter_spacing: f64,
    default_rtl: Option<bool>,
    chain: &mut dyn FaceChain,
) -> ShapedLine {
    shape_line_slice(
        text,
        0..text.len(),
        size,
        letter_spacing,
        default_rtl,
        chain,
    )
}

/// Shapes byte slice `line_range` of `paragraph` using UAX #9 BiDi computed over the full
/// `paragraph` (inheriting paragraph base direction and passing pre/post text for Arabic joining
/// context across wrapped or inline-styled boundaries).
pub fn shape_line_slice(
    paragraph: &str,
    line_range: Range<usize>,
    size: f64,
    letter_spacing: f64,
    default_rtl: Option<bool>,
    chain: &mut dyn FaceChain,
) -> ShapedLine {
    let Some(text) = paragraph.get(line_range.clone()) else {
        return ShapedLine::default();
    };
    if text.is_empty() {
        return ShapedLine::default();
    }
    let graphemes: Vec<(usize, &str)> = text
        .grapheme_indices(true)
        .map(|(rel, g)| (line_range.start + rel, g))
        .collect();
    let starts: Vec<usize> = graphemes.iter().map(|g| g.0).collect();
    let end_of = |i: usize| starts.get(i).copied().unwrap_or(line_range.end);
    let levels = levels(paragraph, line_range.clone(), &starts, default_rtl);

    // each cluster's script; a Common one (spaces, punctuation, digits, emoji) takes the script before it, or for the
    // ones opening the line the first real script after them
    let own: Vec<Script> = graphemes.iter().map(|&(_, g)| cluster_script(g)).collect();
    let mut scripts = own.clone();
    let mut last = own
        .iter()
        .copied()
        .find(|s| *s != Script::COMMON)
        .unwrap_or(Script::COMMON);
    for s in &mut scripts {
        if *s == Script::COMMON {
            *s = last;
        } else {
            last = *s;
        }
    }

    let mut faces = Vec::with_capacity(graphemes.len());
    let mut strong_face: Option<usize> = None;
    for (i, &(_, g)) in graphemes.iter().enumerate() {
        let common = own[i] == Script::COMMON;
        let face = match strong_face {
            Some(f) if common && chain.face(f).covers_cluster(g) => f,
            _ if chain.face(0).covers_cluster(g) => 0,
            _ => chain.fallback(g, scripts[i]).unwrap_or(0),
        };
        if !common {
            strong_face = Some(face);
        }
        faces.push(face);
    }

    let mut items: Vec<Itemized> = Vec::new();
    for i in 0..graphemes.len() {
        let rtl = levels[i] % 2 == 1;
        match items.last_mut() {
            // the text's own face shapes a left-to-right run whole, whatever its scripts (as `Face::glyphs` does)
            Some(item)
                if item.face == faces[i]
                    && item.level == levels[i]
                    && ((!rtl && item.face == 0) || item.script == scripts[i]) =>
            {
                item.graphemes.end = i + 1;
            }
            _ => items.push(Itemized {
                graphemes: i..i + 1,
                face: faces[i],
                level: levels[i],
                script: scripts[i],
            }),
        }
    }
    let run_levels: Vec<Level> = items
        .iter()
        .map(|it| Level::new(it.level).unwrap_or_else(|_| Level::ltr()))
        .collect();
    let order = BidiInfo::reorder_visual(&run_levels);

    let grapheme_start = |byte: usize| -> usize {
        let i = starts.partition_point(|&s| s <= byte);
        starts[i.saturating_sub(1)]
    };
    let mut runs = Vec::with_capacity(items.len());
    let mut x = 0f32;
    for &at in &order {
        let item = &items[at];
        let abs_range = starts[item.graphemes.start]..end_of(item.graphemes.end);
        let rel_range = (abs_range.start - line_range.start)..(abs_range.end - line_range.start);
        let face = chain.face(item.face);
        let rtl = item.level % 2 == 1;
        let run_text = &paragraph[abs_range.clone()];
        let RunShape {
            glyphs: placed,
            width,
        } = if rtl {
            face.shape_rtl(
                run_text,
                size,
                letter_spacing,
                (
                    item.script,
                    &paragraph[..abs_range.start],
                    &paragraph[abs_range.end..],
                ),
            )
        } else {
            face.shape_ltr(run_text, size, letter_spacing, Props::LeftToRight)
        };
        let glyphs: Vec<ClusterGlyph> = placed
            .iter()
            .map(|g| ClusterGlyph {
                id: g.id,
                x: f64::from(x + g.x),
                y: g.y,
                cluster: grapheme_start(abs_range.start + g.cluster) - line_range.start,
            })
            .collect();
        let rel_starts: Vec<usize> = starts.iter().map(|&s| s - line_range.start).collect();
        let clusters = run_clusters(
            text,
            &rel_range,
            item.graphemes.clone(),
            (&rel_starts, end_of(item.graphemes.end) - line_range.start),
            &placed,
            (f64::from(x), letter_spacing),
            rtl,
        );
        runs.push(LineRun {
            face: item.face,
            range: rel_range,
            rtl,
            x: f64::from(x),
            width: f64::from(width),
            glyphs,
            clusters,
        });
        x += width;
    }
    ShapedLine {
        runs,
        width: f64::from(x),
    }
}

/// The run's grapheme clusters with their extents, left to right.
fn run_clusters(
    text: &str,
    range: &Range<usize>,
    graphemes: Range<usize>,
    (starts, run_end): (&[usize], usize),
    placed: &[crate::Placed],
    (run_x, letter_spacing): (f64, f64),
    rtl: bool,
) -> Vec<RunCluster> {
    let first = graphemes.start;
    let count = graphemes.len();
    let mut spans: Vec<Option<(f64, f64)>> = vec![None; count];
    for g in placed {
        let at = range.start + g.cluster;
        let local = starts
            .partition_point(|&s| s <= at)
            .saturating_sub(1)
            .saturating_sub(first)
            .min(count.saturating_sub(1));
        if let Some(span) = spans.get_mut(local) {
            *span = Some(span.map_or((g.left, g.right), |(l, r)| (l.min(g.left), r.max(g.right))));
        }
    }
    let end_of = |i: usize| starts.get(i + 1).copied().unwrap_or(run_end).min(run_end);
    let mut out: Vec<RunCluster> = graphemes
        .zip(spans)
        .map(|(i, span)| {
            let (start, end) = (starts[i], end_of(i));
            let spacing = letter_spacing * text[start..end].chars().count() as f64;
            let (x0, x1) = span.map_or((f64::NAN, f64::NAN), |(l, r)| {
                (run_x + l, run_x + r + spacing)
            });
            RunCluster { start, end, x0, x1 }
        })
        .collect();
    // a cluster a ligature took in sits, empty, at the trailing edge of the cluster before it in reading order
    let mut edge = f64::NAN;
    for c in &mut out {
        if c.x0.is_nan() {
            let at = if edge.is_nan() { run_x } else { edge };
            c.x0 = at;
            c.x1 = at;
        } else {
            edge = if rtl { c.x0 } else { c.x1 };
        }
    }
    out.sort_by(|a, b| a.x0.total_cmp(&b.x0).then(a.start.cmp(&b.start)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_respect_explicit_rtl_paragraph_direction_on_digit_continuation_lines() {
        let line = "2026!";
        let starts: Vec<usize> = line.grapheme_indices(true).map(|(i, _)| i).collect();
        // Without paragraph context, "2026!" defaults to LTR (all level 0).
        let ltr = levels(line, 0..line.len(), &starts, None);
        assert_eq!(ltr, vec![0, 0, 0, 0, 0]);
        // Inheriting an RTL paragraph base direction keeps "!" at level 1 (RTL) and "2026" at level 2 (EN).
        let rtl = levels(line, 0..line.len(), &starts, Some(true));
        assert_eq!(rtl, vec![2, 2, 2, 2, 1]);
    }

    #[test]
    fn levels_over_paragraph_slice_preserve_paragraph_direction() {
        let paragraph = "مرحبا 2026!";
        let line2_start = paragraph.find("2026").unwrap_or(0);
        let slice = &paragraph[line2_start..];
        let starts: Vec<usize> = slice
            .grapheme_indices(true)
            .map(|(rel, _)| line2_start + rel)
            .collect();
        let got = levels(paragraph, line2_start..paragraph.len(), &starts, None);
        assert_eq!(got, vec![2, 2, 2, 2, 1]);
    }
}
