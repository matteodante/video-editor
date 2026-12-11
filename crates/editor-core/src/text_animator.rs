//! Stackable text animators: each animator holds the properties it changes and the selectors that say how much of
//! each character, word or line it reaches; a text item stacks any number of them, top to bottom, over its preset
//! motion. Text on a path places the laid-out lines along a Bézier path in the text box.

use editor_types::layer::PathVertex;
use std::f64::consts::PI;

/// One animator of a text item's stack.
#[derive(Clone, Debug, PartialEq)]
pub struct TextAnimator {
    /// Stable within the item; keys the animator's keyframe lanes (`textAnimator:<id>:<property>`). Never contains `:`.
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub properties: AnimatorProperties,
    /// Combined top to bottom; an animator with none reaches every character fully.
    pub selectors: Vec<TextSelector>,
}

/// What an animator changes, each at its full value where the selection is 100 %. A property left `None` is not part
/// of the animator.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AnimatorProperties {
    /// Pixels in the text box, added to each character's position.
    pub position: Option<[f64; 2]>,
    /// Percent per axis (100 leaves the character as it is), about the character's baseline centre.
    pub scale: Option<[f64; 2]>,
    /// Degrees, clockwise on screen, about the character's baseline centre.
    pub rotation: Option<f64>,
    /// Degrees of slant (-85 to 85), along `skew_axis`.
    pub skew: Option<f64>,
    /// Degrees: the direction the skew slants along, 0 slanting horizontally.
    pub skew_axis: Option<f64>,
    /// Pixels added after each character, in reading order.
    pub tracking: Option<f64>,
    /// The fill colour a fully selected character takes; partial selections mix toward it.
    pub fill_color: Option<[u8; 3]>,
    /// The stroke colour a fully selected character takes; partial selections mix toward it.
    pub stroke_color: Option<[u8; 3]>,
    /// Percent opacity a fully selected character takes (0 to 100).
    pub opacity: Option<f64>,
    /// Pixels of Gaussian blur radius a fully selected character takes (the scale of the text shadow's blur).
    pub blur: Option<f64>,
}

impl AnimatorProperties {
    pub fn is_empty(&self) -> bool {
        self.position.is_none()
            && self.scale.is_none()
            && self.rotation.is_none()
            && self.skew.is_none()
            && self.skew_axis.is_none()
            && self.tracking.is_none()
            && self.fill_color.is_none()
            && self.stroke_color.is_none()
            && self.opacity.is_none()
            && self.blur.is_none()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TextSelector {
    Range(RangeSelector),
    Wiggly(WigglySelector),
}

impl TextSelector {
    pub fn id(&self) -> &str {
        match self {
            TextSelector::Range(r) => &r.id,
            TextSelector::Wiggly(w) => &w.id,
        }
    }

    pub fn mode(&self) -> SelectorMode {
        match self {
            TextSelector::Range(r) => r.mode,
            TextSelector::Wiggly(w) => w.mode,
        }
    }

    pub fn based_on(&self) -> SelectorBasis {
        match self {
            TextSelector::Range(r) => r.based_on,
            TextSelector::Wiggly(w) => w.based_on,
        }
    }
}

/// How a selector's amount combines with the selectors above it in its animator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectorMode {
    Add,
    Subtract,
    Intersect,
    Min,
    Max,
    Difference,
}

impl SelectorMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Intersect => "intersect",
            Self::Min => "min",
            Self::Max => "max",
            Self::Difference => "difference",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "add" => Self::Add,
            "subtract" => Self::Subtract,
            "intersect" => Self::Intersect,
            "min" => Self::Min,
            "max" => Self::Max,
            "difference" => Self::Difference,
            _ => return None,
        })
    }
}

/// The units a selector counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectorBasis {
    /// Grapheme clusters as shaped (a ligature counts once), spaces included.
    Characters,
    CharactersExcludingSpaces,
    Words,
    Lines,
}

impl SelectorBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Characters => "characters",
            Self::CharactersExcludingSpaces => "charactersExcludingSpaces",
            Self::Words => "words",
            Self::Lines => "lines",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "characters" => Self::Characters,
            "charactersExcludingSpaces" => Self::CharactersExcludingSpaces,
            "words" => Self::Words,
            "lines" => Self::Lines,
            _ => return None,
        })
    }
}

/// Whether a range selector's start, end and offset are percentages of the unit count or unit indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeUnits {
    Percent,
    Index,
}

impl RangeUnits {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Percent => "percent",
            Self::Index => "index",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "percent" => Self::Percent,
            "index" => Self::Index,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeShape {
    Square,
    RampUp,
    RampDown,
    Triangle,
    Round,
    Smooth,
}

impl RangeShape {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Square => "square",
            Self::RampUp => "rampUp",
            Self::RampDown => "rampDown",
            Self::Triangle => "triangle",
            Self::Round => "round",
            Self::Smooth => "smooth",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "square" => Self::Square,
            "rampUp" => Self::RampUp,
            "rampDown" => Self::RampDown,
            "triangle" => Self::Triangle,
            "round" => Self::Round,
            "smooth" => Self::Smooth,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RangeSelector {
    /// Stable within the animator; keys its lanes (`textSelector:<animator>:<id>:<param>`). Never contains `:`.
    pub id: String,
    pub mode: SelectorMode,
    pub based_on: SelectorBasis,
    pub units: RangeUnits,
    pub start: f64,
    pub end: f64,
    pub offset: f64,
    pub shape: RangeShape,
    /// Percent (0 to 100): the square shape's soft edge, 100 being one unit wide.
    pub smoothness: f64,
    /// Percent (-100 to 100).
    pub ease_high: f64,
    /// Percent (-100 to 100).
    pub ease_low: f64,
    pub randomize_order: bool,
    pub random_seed: u32,
    /// Percent (-100 to 100).
    pub amount: f64,
}

impl Default for RangeSelector {
    fn default() -> Self {
        Self {
            id: "range-1".into(),
            mode: SelectorMode::Add,
            based_on: SelectorBasis::Characters,
            units: RangeUnits::Percent,
            start: 0.0,
            end: 100.0,
            offset: 0.0,
            shape: RangeShape::Square,
            smoothness: 100.0,
            ease_high: 0.0,
            ease_low: 0.0,
            randomize_order: false,
            random_seed: 0,
            amount: 100.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WigglySelector {
    /// Stable within the animator; keys its lanes (`textSelector:<animator>:<id>:<param>`). Never contains `:`.
    pub id: String,
    pub mode: SelectorMode,
    pub based_on: SelectorBasis,
    /// Percent (-100 to 100).
    pub max_amount: f64,
    /// Percent (-100 to 100).
    pub min_amount: f64,
    pub wiggles_per_second: f64,
    /// Percent (0 to 100): how alike neighbouring units wiggle.
    pub correlation: f64,
    /// Degrees.
    pub temporal_phase: f64,
    /// Degrees.
    pub spatial_phase: f64,
    /// One wiggle for both axes of a two-axis property instead of one per axis.
    pub lock_dimensions: bool,
    pub random_seed: u32,
}

impl Default for WigglySelector {
    fn default() -> Self {
        Self {
            id: "wiggly-1".into(),
            mode: SelectorMode::Add,
            based_on: SelectorBasis::Characters,
            max_amount: 100.0,
            min_amount: -100.0,
            wiggles_per_second: 2.0,
            correlation: 50.0,
            temporal_phase: 0.0,
            spatial_phase: 0.0,
            lock_dimensions: true,
            random_seed: 0,
        }
    }
}

/// Text set along a path. The lines keep their layout: each character's baseline centre goes to the point its
/// horizontal position reaches along the path, lines after the first offset along the path's normal by their
/// baseline distance from the first line.
#[derive(Clone, Debug, PartialEq)]
pub struct TextPath {
    /// In the text box's normalised space (0 to 1 across its width and height), as mask and shape paths are; handles
    /// are offsets from their vertex.
    pub vertices: Vec<PathVertex>,
    pub closed: bool,
    /// Runs the text from the last vertex to the first.
    pub reversed: bool,
    /// Turns each character to the path's direction at its point; off keeps characters upright.
    pub perpendicular: bool,
    /// Spreads each line from the first margin to the last, adding the same space between characters.
    pub force_alignment: bool,
    /// Pixels along the path before the text starts (left-aligned and forced lines).
    pub first_margin: f64,
    /// Pixels along the path kept free after the text ends (right-aligned and forced lines).
    pub last_margin: f64,
}

impl Default for TextPath {
    fn default() -> Self {
        Self {
            vertices: vec![
                PathVertex {
                    position: [0.05, 0.5],
                    in_handle: [0.0, 0.0],
                    out_handle: [0.15, -0.25],
                },
                PathVertex {
                    position: [0.95, 0.5],
                    in_handle: [-0.15, -0.25],
                    out_handle: [0.0, 0.0],
                },
            ],
            closed: false,
            reversed: false,
            perpendicular: true,
            force_alignment: false,
            first_margin: 0.0,
            last_margin: 0.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Cluster segmentation and selector evaluation
// ---------------------------------------------------------------------------

/// Unit membership of one grapheme cluster in reading order across a text layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClusterInfo {
    /// Zero-based line index.
    pub line: usize,
    /// Zero-based index among non-whitespace clusters (`None` for whitespace).
    pub non_space_index: Option<usize>,
    /// Zero-based word index across the text (`None` for whitespace).
    pub word_index: Option<usize>,
}

/// Precomputed unit indices for every grapheme cluster in reading order across all lines.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ClusterMap {
    pub clusters: Vec<ClusterInfo>,
    pub line_count: usize,
    pub non_space_count: usize,
    pub word_count: usize,
}

impl ClusterMap {
    /// Builds a `ClusterMap` from per-line grapheme cluster text slices (in reading order).
    pub fn from_line_clusters<S: AsRef<str>>(lines: &[Vec<S>]) -> Self {
        let mut clusters = Vec::new();
        let mut non_space_count = 0usize;
        let mut word_count = 0usize;
        for (line_idx, line) in lines.iter().enumerate() {
            let mut in_word = false;
            for slice in line {
                let s = slice.as_ref();
                let is_space = s.chars().all(char::is_whitespace);
                if is_space {
                    in_word = false;
                    clusters.push(ClusterInfo {
                        line: line_idx,
                        non_space_index: None,
                        word_index: None,
                    });
                } else {
                    if !in_word {
                        word_count += 1;
                        in_word = true;
                    }
                    let ns = non_space_count;
                    non_space_count += 1;
                    clusters.push(ClusterInfo {
                        line: line_idx,
                        non_space_index: Some(ns),
                        word_index: Some(word_count - 1),
                    });
                }
            }
        }
        Self {
            clusters,
            line_count: lines.len(),
            non_space_count,
            word_count,
        }
    }

    /// Convenience builder splitting each line by Unicode scalar value (for tests and simple callers).
    pub fn from_lines(lines: &[&str]) -> Self {
        let per_line: Vec<Vec<String>> = lines
            .iter()
            .map(|l| l.chars().map(|c| c.to_string()).collect())
            .collect();
        Self::from_line_clusters(&per_line)
    }

    pub fn unit_count(&self, basis: SelectorBasis) -> usize {
        match basis {
            SelectorBasis::Characters => self.clusters.len(),
            SelectorBasis::CharactersExcludingSpaces => self.non_space_count,
            SelectorBasis::Words => self.word_count,
            SelectorBasis::Lines => self.line_count,
        }
    }

    pub fn unit_index(&self, cluster_index: usize, basis: SelectorBasis) -> Option<usize> {
        let info = self.clusters.get(cluster_index)?;
        match basis {
            SelectorBasis::Characters => Some(cluster_index),
            SelectorBasis::CharactersExcludingSpaces => info.non_space_index,
            SelectorBasis::Words => info.word_index,
            SelectorBasis::Lines => Some(info.line),
        }
    }
}

/// Deterministic splitmix64 mixing step.
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Deterministic Fisher-Yates permutation mapping logical unit index -> randomized rank.
fn random_permutation(count: usize, seed: u32) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    let mut state = u64::from(seed) ^ 0xa076_1d64_78bd_642f;
    for i in (1..count).rev() {
        state = splitmix64(state);
        let j = (state as usize) % (i + 1);
        order.swap(i, j);
    }
    let mut rank = vec![0usize; count];
    for (pos, &unit) in order.iter().enumerate() {
        rank[unit] = pos;
    }
    rank
}

/// Monotonic cubic Hermite ease remap on `[0, 1]` controlled by AE `ease_low` and `ease_high` (each in `-100..=100`).
///
/// At `(0, 0)` this is the identity `f(t) = t`. At `(100, 100)` it is smoothstep `3t^2 - 2t^3`.
/// For all `(ease_low, ease_high)` in `[-100, 100]^2`, tangents `m0 = 1 - ease_low/100` and
/// `m1 = 1 - ease_high/100` lie in `[0, 2]`, guaranteeing `f([0, 1]) = [0, 1]` and `f'(t) >= 0`.
pub fn apply_selector_ease(t: f64, ease_low: f64, ease_high: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let l = ease_low.clamp(-100.0, 100.0) * 0.01;
    let h = ease_high.clamp(-100.0, 100.0) * 0.01;
    if l == 0.0 && h == 0.0 {
        return t;
    }
    let m0 = 1.0 - l;
    let m1 = 1.0 - h;
    let t2 = t * t;
    let t3 = t2 * t;
    (t3 * (m0 + m1 - 2.0) + t2 * (3.0 - 2.0 * m0 - m1) + t * m0).clamp(0.0, 1.0)
}

/// Evaluates one `RangeSelector` for a single unit `unit_index` (already randomized if desired) out of `unit_count`.
/// Returns a signed weight in `[-1.0, 1.0]`.
pub fn evaluate_range_unit(sel: &RangeSelector, unit_index: usize, unit_count: usize) -> f64 {
    if unit_count == 0 || unit_index >= unit_count {
        return 0.0;
    }
    let n = unit_count as f64;
    let (raw_start, raw_end) = match sel.units {
        RangeUnits::Percent => (
            (sel.start + sel.offset) * 0.01 * n,
            (sel.end + sel.offset) * 0.01 * n,
        ),
        RangeUnits::Index => (sel.start + sel.offset, sel.end + sel.offset),
    };
    let lo = raw_start.min(raw_end);
    let hi = raw_start.max(raw_end);
    let span = hi - lo;
    let reversed = raw_start > raw_end;
    let center = unit_index as f64 + 0.5;

    let shape_weight = match sel.shape {
        RangeShape::Square => {
            if span <= 1e-12 {
                0.0
            } else {
                let sm = sel.smoothness.clamp(0.0, 100.0) * 0.01;
                if sm <= 1e-12 {
                    if center >= lo && center < hi {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    let a = center - 0.5 * sm;
                    let b = center + 0.5 * sm;
                    ((b.min(hi) - a.max(lo)).max(0.0) / sm).clamp(0.0, 1.0)
                }
            }
        }
        RangeShape::RampUp
        | RangeShape::RampDown
        | RangeShape::Triangle
        | RangeShape::Round
        | RangeShape::Smooth => {
            if span <= 1e-12 {
                match sel.shape {
                    RangeShape::RampUp
                        if (!reversed && center >= hi) || (reversed && center < lo) =>
                    {
                        1.0
                    }
                    RangeShape::RampDown
                        if (!reversed && center < lo) || (reversed && center >= hi) =>
                    {
                        1.0
                    }
                    _ => 0.0,
                }
            } else {
                let u = if !reversed {
                    (center - lo) / span
                } else {
                    (hi - center) / span
                };
                match sel.shape {
                    RangeShape::RampUp => u.clamp(0.0, 1.0),
                    RangeShape::RampDown => (1.0 - u).clamp(0.0, 1.0),
                    RangeShape::Triangle => {
                        if !(0.0..=1.0).contains(&u) {
                            0.0
                        } else {
                            (1.0 - (2.0 * u - 1.0).abs()).clamp(0.0, 1.0)
                        }
                    }
                    RangeShape::Round => {
                        if !(0.0..=1.0).contains(&u) {
                            0.0
                        } else {
                            let d = 2.0 * u - 1.0;
                            (1.0 - d * d).max(0.0).sqrt()
                        }
                    }
                    RangeShape::Smooth => {
                        if !(0.0..=1.0).contains(&u) {
                            0.0
                        } else {
                            0.5 * (1.0 - (2.0 * PI * u).cos())
                        }
                    }
                    RangeShape::Square => unreachable!(),
                }
            }
        }
    };

    let eased = apply_selector_ease(shape_weight, sel.ease_low, sel.ease_high);
    eased * (sel.amount.clamp(-100.0, 100.0) * 0.01)
}

/// Deterministic 1D lattice value in `[-1.0, 1.0]` for `WigglySelector`.
fn lattice_noise(seed: u64, lattice: i64) -> f64 {
    let h = splitmix64(seed ^ (lattice as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    // Map upper 53 bits to [-1, 1]
    let unit = ((h >> 11) as f64) * (1.0 / ((1u64 << 53) as f64));
    unit * 2.0 - 1.0
}

/// Smooth C2 quintic-interpolated value noise in `[-1.0, 1.0]`, frame-order independent.
fn smooth_noise_1d(seed: u64, x: f64) -> f64 {
    let xi = x.floor();
    let i0 = xi as i64;
    let f = x - xi;
    let fade = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let v0 = lattice_noise(seed, i0);
    let v1 = lattice_noise(seed, i0.wrapping_add(1));
    v0 + (v1 - v0) * fade
}

/// Evaluates one `WigglySelector` for `unit_index` at `time_seconds`.
/// Returns `[wx, wy]` in `[-1.0, 1.0]`; when `lock_dimensions` is true, `wx == wy`.
pub fn evaluate_wiggly_unit(
    sel: &WigglySelector,
    unit_index: usize,
    time_seconds: f64,
) -> [f64; 2] {
    let corr = sel.correlation.clamp(0.0, 100.0) * 0.01;
    let t = time_seconds * sel.wiggles_per_second + sel.temporal_phase / 360.0;
    let spatial = sel.spatial_phase / 360.0;
    let lo = sel.min_amount.clamp(-100.0, 100.0) * 0.01;
    let hi = sel.max_amount.clamp(-100.0, 100.0) * 0.01;

    let sample_axis = |axis: u64| -> f64 {
        let base_seed =
            splitmix64(u64::from(sel.random_seed) ^ axis.wrapping_mul(0x517c_c1b7_2722_0a95));
        let unit_seed = splitmix64(
            base_seed ^ ((unit_index as u64).wrapping_add(1)).wrapping_mul(0x2545_f491_4f6c_dd1d),
        );
        let shared = smooth_noise_1d(base_seed, t + spatial);
        let local = smooth_noise_1d(unit_seed, t + unit_index as f64 * 0.37 + spatial);
        let n = (shared * corr + local * (1.0 - corr)).clamp(-1.0, 1.0);
        let u = 0.5 * (n + 1.0);
        lo + (hi - lo) * u
    };

    let wx = sample_axis(0);
    let wy = if sel.lock_dimensions {
        wx
    } else {
        sample_axis(1)
    };
    [wx, wy]
}

/// Combines a selector's weight `s` into `acc` according to `mode`.
pub fn combine_selector_weight(acc: f64, s: f64, mode: SelectorMode) -> f64 {
    match mode {
        SelectorMode::Add => (acc + s).clamp(-1.0, 1.0),
        SelectorMode::Subtract => (acc - s).clamp(-1.0, 1.0),
        SelectorMode::Intersect => (acc * s).clamp(-1.0, 1.0),
        SelectorMode::Min => acc.min(s),
        SelectorMode::Max => acc.max(s),
        SelectorMode::Difference => (acc - s).abs().clamp(0.0, 1.0),
    }
}

/// Evaluates all selectors of one animator for every cluster in `map`, returning `[wx, wy]` per cluster.
pub fn evaluate_animator_weights(
    selectors: &[TextSelector],
    map: &ClusterMap,
    time_seconds: f64,
) -> Vec<[f64; 2]> {
    let n = map.clusters.len();
    if n == 0 {
        return Vec::new();
    }
    if selectors.is_empty() {
        return vec![[1.0, 1.0]; n];
    }

    let mut weights = vec![[0.0, 0.0]; n];
    for (sel_idx, selector) in selectors.iter().enumerate() {
        let basis = selector.based_on();
        let unit_count = map.unit_count(basis);
        let mode = selector.mode();

        let perm = match selector {
            TextSelector::Range(r) if r.randomize_order && unit_count > 1 => {
                Some(random_permutation(unit_count, r.random_seed))
            }
            _ => None,
        };

        for (ci, acc) in weights.iter_mut().enumerate() {
            let sample = match map.unit_index(ci, basis) {
                None => [0.0, 0.0],
                Some(raw_u) => match selector {
                    TextSelector::Range(r) => {
                        let u = perm.as_ref().map_or(raw_u, |p| p[raw_u]);
                        let w = evaluate_range_unit(r, u, unit_count);
                        [w, w]
                    }
                    TextSelector::Wiggly(w) => evaluate_wiggly_unit(w, raw_u, time_seconds),
                },
            };

            if sel_idx == 0 {
                *acc = match mode {
                    SelectorMode::Subtract => [
                        (1.0 - sample[0]).clamp(-1.0, 1.0),
                        (1.0 - sample[1]).clamp(-1.0, 1.0),
                    ],
                    SelectorMode::Difference => [
                        sample[0].abs().clamp(0.0, 1.0),
                        sample[1].abs().clamp(0.0, 1.0),
                    ],
                    SelectorMode::Add
                    | SelectorMode::Intersect
                    | SelectorMode::Min
                    | SelectorMode::Max => sample,
                };
            } else {
                acc[0] = combine_selector_weight(acc[0], sample[0], mode);
                acc[1] = combine_selector_weight(acc[1], sample[1], mode);
            }
        }
    }

    weights
}

// ---------------------------------------------------------------------------
// Animator stacking into per-cluster state
// ---------------------------------------------------------------------------

/// Stacked per-cluster result of all enabled `TextAnimator`s on a text layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClusterAnimatorState {
    /// Additional X/Y offset in pixels (text-box space).
    pub position: [f64; 2],
    /// Multiplicative scale per axis (1.0 = unchanged).
    pub scale: [f64; 2],
    /// Additional clockwise rotation in degrees about the cluster's baseline centre.
    pub rotation: f64,
    /// Slant in degrees (-85 to 85) along `skew_axis`.
    pub skew: f64,
    /// Direction the skew slants along, in degrees (0 = horizontal).
    pub skew_axis: f64,
    /// Extra tracking in pixels added after this cluster in reading order.
    pub tracking: f64,
    /// Fill RGB if any animator modified fill colour.
    pub fill_color: Option<[u8; 3]>,
    /// Stroke RGB if any animator modified stroke colour.
    pub stroke_color: Option<[u8; 3]>,
    /// Multiplicative opacity in `0.0..=1.0`.
    pub opacity: f64,
    /// Additional Gaussian blur radius in pixels (`>= 0.0`).
    pub blur: f64,
}

impl Default for ClusterAnimatorState {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl ClusterAnimatorState {
    pub const IDENTITY: Self = Self {
        position: [0.0, 0.0],
        scale: [1.0, 1.0],
        rotation: 0.0,
        skew: 0.0,
        skew_axis: 0.0,
        tracking: 0.0,
        fill_color: None,
        stroke_color: None,
        opacity: 1.0,
        blur: 0.0,
    };

    pub fn is_identity(&self) -> bool {
        self.position == [0.0, 0.0]
            && self.scale == [1.0, 1.0]
            && self.rotation == 0.0
            && self.skew == 0.0
            && self.tracking == 0.0
            && self.fill_color.is_none()
            && self.stroke_color.is_none()
            && self.opacity == 1.0
            && self.blur == 0.0
    }

    /// 2x2 linear matrix `[a, b, c, d]` for `scale`, `skew` (along `skew_axis`), and `rotation` (clockwise on screen),
    /// where `x' = a·x + c·y`, `y' = b·x + d·y`.
    pub fn linear_matrix(&self) -> [f64; 4] {
        // Order: Scale -> Skew (in skew_axis frame) -> Rotation
        let mut a = self.scale[0];
        let mut b = 0.0;
        let mut c = 0.0;
        let mut d = self.scale[1];

        if self.skew != 0.0 {
            let slant = self.skew.clamp(-85.0, 85.0).to_radians().tan();
            let axis = self.skew_axis.to_radians();
            let (sa, ca) = axis.sin_cos();
            // R(axis) * [[1, -slant], [0, 1]] * R(-axis)
            // When axis = 0: [[1, -slant], [0, 1]] (matches italic slant: top shifts right for positive skew).
            let k00 = 1.0 + slant * sa * ca;
            let k01 = -slant * ca * ca;
            let k10 = slant * sa * sa;
            let k11 = 1.0 - slant * sa * ca;
            let (na, nb, nc, nd) = (
                k00 * a + k01 * b,
                k10 * a + k11 * b,
                k00 * c + k01 * d,
                k10 * c + k11 * d,
            );
            a = na;
            b = nb;
            c = nc;
            d = nd;
        }

        if self.rotation != 0.0 {
            let (sr, cr) = self.rotation.to_radians().sin_cos();
            let (na, nb, nc, nd) = (
                cr * a - sr * b,
                sr * a + cr * b,
                cr * c - sr * d,
                sr * c + cr * d,
            );
            a = na;
            b = nb;
            c = nc;
            d = nd;
        }

        [a, b, c, d]
    }
}

fn lerp_rgb(from: [u8; 3], to: [u8; 3], t: f64) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| -> u8 {
        (f64::from(a) + (f64::from(b) - f64::from(a)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [
        mix(from[0], to[0]),
        mix(from[1], to[1]),
        mix(from[2], to[2]),
    ]
}

/// Evaluates and stacks all enabled `animators` top-to-bottom across every cluster in `map`.
/// `base_fill` and `base_stroke` provide the starting colours when an animator partially mixes colour.
pub fn evaluate_animators(
    animators: &[TextAnimator],
    map: &ClusterMap,
    time_seconds: f64,
    base_fill: &[([u8; 3], [u8; 3])],
) -> Vec<ClusterAnimatorState> {
    let n = map.clusters.len();
    let mut states = vec![ClusterAnimatorState::IDENTITY; n];
    if n == 0 || animators.is_empty() {
        return states;
    }

    for animator in animators {
        if !animator.enabled || animator.properties.is_empty() {
            continue;
        }
        let weights = evaluate_animator_weights(&animator.selectors, map, time_seconds);
        let props = &animator.properties;

        for (i, state) in states.iter_mut().enumerate() {
            let [wx, wy] = weights[i];
            let w = wx;
            let t = w.clamp(0.0, 1.0);

            if let Some([px, py]) = props.position {
                state.position[0] += px * wx;
                state.position[1] += py * wy;
            }
            if let Some([sx, sy]) = props.scale {
                let fx = 1.0 + (sx * 0.01 - 1.0) * wx;
                let fy = 1.0 + (sy * 0.01 - 1.0) * wy;
                state.scale[0] *= fx;
                state.scale[1] *= fy;
            }
            if let Some(deg) = props.rotation {
                state.rotation += deg * w;
            }
            if let Some(deg) = props.skew {
                state.skew = (state.skew + deg * w).clamp(-85.0, 85.0);
                if let Some(axis) = props.skew_axis
                    && w.abs() > 1e-12
                {
                    state.skew_axis = axis;
                }
            }
            if let Some(track) = props.tracking {
                state.tracking += track * w;
            }
            if let Some(target) = props.fill_color
                && t > 0.0
            {
                let base = base_fill.get(i).map_or([255, 255, 255], |pair| pair.0);
                let from = state.fill_color.unwrap_or(base);
                state.fill_color = Some(lerp_rgb(from, target, t));
            }
            if let Some(target) = props.stroke_color
                && t > 0.0
            {
                let base = base_fill.get(i).map_or([0, 0, 0], |pair| pair.1);
                let from = state.stroke_color.unwrap_or(base);
                state.stroke_color = Some(lerp_rgb(from, target, t));
            }
            if let Some(pct) = props.opacity {
                let target = (pct * 0.01).clamp(0.0, 1.0);
                let factor = 1.0 + (target - 1.0) * t;
                state.opacity = (state.opacity * factor).clamp(0.0, 1.0);
            }
            if let Some(blur) = props.blur
                && blur > 0.0
                && t > 0.0
            {
                state.blur = (state.blur + blur * t).max(0.0);
            }
        }
    }

    states
}

/// Returns true when a text style has any enabled animator with at least one property, or a valid text path.
pub fn has_active_animators_or_path(animators: &[TextAnimator], path: Option<&TextPath>) -> bool {
    let active_anim = animators
        .iter()
        .any(|a| a.enabled && !a.properties.is_empty());
    let active_path = path.is_some_and(|p| p.vertices.len() >= 2);
    active_anim || active_path
}

// ---------------------------------------------------------------------------
// Text on Path: arc-length parameterized cubic Bézier curve
// ---------------------------------------------------------------------------

const SAMPLES_PER_SEGMENT: usize = 64;

#[derive(Clone, Copy, Debug)]
struct CubicSegment {
    p0: [f64; 2],
    p1: [f64; 2],
    p2: [f64; 2],
    p3: [f64; 2],
}

impl CubicSegment {
    fn eval(&self, t: f64) -> [f64; 2] {
        let u = 1.0 - t;
        let u2 = u * u;
        let u3 = u2 * u;
        let t2 = t * t;
        let t3 = t2 * t;
        [
            u3 * self.p0[0]
                + 3.0 * u2 * t * self.p1[0]
                + 3.0 * u * t2 * self.p2[0]
                + t3 * self.p3[0],
            u3 * self.p0[1]
                + 3.0 * u2 * t * self.p1[1]
                + 3.0 * u * t2 * self.p2[1]
                + t3 * self.p3[1],
        ]
    }

    fn derivative(&self, t: f64) -> [f64; 2] {
        let u = 1.0 - t;
        let dx = 3.0 * u * u * (self.p1[0] - self.p0[0])
            + 6.0 * u * t * (self.p2[0] - self.p1[0])
            + 3.0 * t * t * (self.p3[0] - self.p2[0]);
        let dy = 3.0 * u * u * (self.p1[1] - self.p0[1])
            + 6.0 * u * t * (self.p2[1] - self.p1[1])
            + 3.0 * t * t * (self.p3[1] - self.p2[1]);
        [dx, dy]
    }

    fn unit_tangent(&self, t: f64) -> [f64; 2] {
        let d = self.derivative(t);
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if len > 1e-9 {
            return [d[0] / len, d[1] / len];
        }
        // Fallback when handle length is zero at an endpoint
        let eps = if t < 0.5 { 1e-4 } else { -1e-4 };
        let a = self.eval(t);
        let b = self.eval((t + eps).clamp(0.0, 1.0));
        let (dx, dy) = if eps > 0.0 {
            (b[0] - a[0], b[1] - a[1])
        } else {
            (a[0] - b[0], a[1] - b[1])
        };
        let l2 = (dx * dx + dy * dy).sqrt();
        if l2 > 1e-9 {
            return [dx / l2, dy / l2];
        }
        let cx = self.p3[0] - self.p0[0];
        let cy = self.p3[1] - self.p0[1];
        let cl = (cx * cx + cy * cy).sqrt();
        if cl > 1e-9 {
            [cx / cl, cy / cl]
        } else {
            [1.0, 0.0]
        }
    }
}

/// Point, unit tangent, and downward normal sampled on a [`TextPathCurve`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathSample {
    pub position: [f64; 2],
    /// Unit tangent pointing along the path's forward direction.
    pub tangent: [f64; 2],
    /// Unit normal pointing 90° clockwise from the tangent (+Y down for a horizontal LTR path).
    pub normal: [f64; 2],
    /// Tangent angle in radians (clockwise from +X on screen).
    pub angle_radians: f64,
}

/// Arc-length parameterized Bézier curve in pixel coordinates built from a [`TextPath`].
#[derive(Clone, Debug)]
pub struct TextPathCurve {
    segments: Vec<CubicSegment>,
    /// Cumulative arc-length table of size `segments.len() * SAMPLES_PER_SEGMENT + 1`.
    arc_lengths: Vec<f64>,
    pub total_length: f64,
    pub closed: bool,
}

impl TextPathCurve {
    /// Builds a pixel-space curve from `path`, mapped into `(origin, box_size)`.
    /// Returns `None` if `path` has fewer than 2 vertices.
    pub fn build(path: &TextPath, origin: (f64, f64), box_size: (f64, f64)) -> Option<Self> {
        let n = path.vertices.len();
        if n < 2 {
            return None;
        }
        let (ox, oy) = origin;
        let (bw, bh) = box_size;
        let to_px = |p: [f64; 2]| [ox + p[0] * bw, oy + p[1] * bh];
        let seg_count = if path.closed { n } else { n - 1 };
        let mut segments = Vec::with_capacity(seg_count);
        for i in 0..seg_count {
            let a = path.vertices[i];
            let b = path.vertices[(i + 1) % n];
            let p0 = to_px(a.position);
            let p1 = [p0[0] + a.out_handle[0] * bw, p0[1] + a.out_handle[1] * bh];
            let p3 = to_px(b.position);
            let p2 = [p3[0] + b.in_handle[0] * bw, p3[1] + b.in_handle[1] * bh];
            segments.push(CubicSegment { p0, p1, p2, p3 });
        }
        if path.reversed {
            segments.reverse();
            for s in &mut segments {
                *s = CubicSegment {
                    p0: s.p3,
                    p1: s.p2,
                    p2: s.p1,
                    p3: s.p0,
                };
            }
        }

        let mut arc_lengths = Vec::with_capacity(seg_count * SAMPLES_PER_SEGMENT + 1);
        arc_lengths.push(0.0);
        let mut total = 0.0;
        for seg in &segments {
            let mut prev = seg.eval(0.0);
            for k in 1..=SAMPLES_PER_SEGMENT {
                let t = k as f64 / SAMPLES_PER_SEGMENT as f64;
                let cur = seg.eval(t);
                let dx = cur[0] - prev[0];
                let dy = cur[1] - prev[1];
                total += (dx * dx + dy * dy).sqrt();
                arc_lengths.push(total);
                prev = cur;
            }
        }

        Some(Self {
            segments,
            arc_lengths,
            total_length: total,
            closed: path.closed,
        })
    }

    /// Samples position, unit tangent, downward normal, and tangent angle at arc length `distance` (pixels).
    pub fn sample(&self, distance: f64) -> PathSample {
        if self.total_length <= 1e-12 || self.segments.is_empty() {
            let pos = self.segments.first().map_or([0.0, 0.0], |s| s.p0);
            return PathSample {
                position: pos,
                tangent: [1.0, 0.0],
                normal: [0.0, 1.0],
                angle_radians: 0.0,
            };
        }

        let s = if self.closed {
            distance.rem_euclid(self.total_length)
        } else if distance < 0.0 {
            let seg = &self.segments[0];
            let p = seg.eval(0.0);
            let t = seg.unit_tangent(0.0);
            return PathSample {
                position: [p[0] + t[0] * distance, p[1] + t[1] * distance],
                tangent: t,
                normal: [-t[1], t[0]],
                angle_radians: t[1].atan2(t[0]),
            };
        } else if distance > self.total_length {
            let seg = &self.segments[self.segments.len() - 1];
            let p = seg.eval(1.0);
            let t = seg.unit_tangent(1.0);
            let extra = distance - self.total_length;
            return PathSample {
                position: [p[0] + t[0] * extra, p[1] + t[1] * extra],
                tangent: t,
                normal: [-t[1], t[0]],
                angle_radians: t[1].atan2(t[0]),
            };
        } else {
            distance
        };

        // Binary search cumulative arc length table
        let idx = self
            .arc_lengths
            .partition_point(|&len| len < s)
            .saturating_sub(1)
            .min(self.arc_lengths.len() - 2);
        let s0 = self.arc_lengths[idx];
        let s1 = self.arc_lengths[idx + 1];
        let frac = if (s1 - s0).abs() > 1e-12 {
            ((s - s0) / (s1 - s0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let seg_idx = (idx / SAMPLES_PER_SEGMENT).min(self.segments.len() - 1);
        let local_k = idx % SAMPLES_PER_SEGMENT;
        let t = ((local_k as f64) + frac) / SAMPLES_PER_SEGMENT as f64;
        let seg = &self.segments[seg_idx];
        let position = seg.eval(t);
        let tangent = seg.unit_tangent(t);
        PathSample {
            position,
            tangent,
            normal: [-tangent[1], tangent[0]],
            angle_radians: tangent[1].atan2(tangent[0]),
        }
    }

    /// Computes each cluster's baseline distance along the path for one line given cluster baseline-centre
    /// X offsets relative to the line's left edge, total line width, alignment, and path options.
    pub fn line_cluster_distances(
        &self,
        cluster_centers: &[f64],
        line_width: f64,
        align: crate::text::HAlign,
        path: &TextPath,
    ) -> Vec<f64> {
        let m = cluster_centers.len();
        if m == 0 {
            return Vec::new();
        }
        let available = self.total_length - path.first_margin - path.last_margin;
        if path.force_alignment && m > 1 {
            let extra_gap = (available - line_width) / (m - 1) as f64;
            return cluster_centers
                .iter()
                .enumerate()
                .map(|(i, &cx)| path.first_margin + cx + extra_gap * i as f64)
                .collect();
        }
        let base_start = match align {
            crate::text::HAlign::Left => path.first_margin,
            crate::text::HAlign::Right => self.total_length - path.last_margin - line_width,
            crate::text::HAlign::Center => path.first_margin + (available - line_width) * 0.5,
        };
        cluster_centers.iter().map(|&cx| base_start + cx).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::HAlign;

    fn approx(a: f64, b: f64, eps: f64) {
        assert!(
            (a - b).abs() <= eps,
            "expected {a} ≈ {b} (diff {}, eps {eps})",
            (a - b).abs()
        );
    }

    #[test]
    fn range_selector_square_smoothness_and_hard_edge() {
        // 4 characters: unit intervals [0,1], [1,2], [2,3], [3,4]; centres 0.5, 1.5, 2.5, 3.5
        // Range 0%..62.5% => [0, 2.5]
        let mut sel = RangeSelector {
            start: 0.0,
            end: 62.5,
            smoothness: 100.0,
            shape: RangeShape::Square,
            ..Default::default()
        };
        // Smoothness 100%: char 0 = 1.0, char 1 = 1.0, char 2 = 0.5, char 3 = 0.0
        approx(evaluate_range_unit(&sel, 0, 4), 1.0, 1e-12);
        approx(evaluate_range_unit(&sel, 1, 4), 1.0, 1e-12);
        approx(evaluate_range_unit(&sel, 2, 4), 0.5, 1e-12);
        approx(evaluate_range_unit(&sel, 3, 4), 0.0, 1e-12);

        // Smoothness 50%: char 2 sample interval is [2.25, 2.75], overlap with [0, 2.5] is 0.25/0.5 = 0.5
        sel.smoothness = 50.0;
        approx(evaluate_range_unit(&sel, 2, 4), 0.5, 1e-12);
        // Range [0, 2.625]: overlap of [2.25, 2.75] is 0.375/0.5 = 0.75
        sel.end = 65.625;
        approx(evaluate_range_unit(&sel, 2, 4), 0.75, 1e-12);

        // Smoothness 0% (hard edge): centre 2.5 is strictly < 2.625 => 1.0, at 2.5 => 0.0
        sel.smoothness = 0.0;
        approx(evaluate_range_unit(&sel, 2, 4), 1.0, 1e-12);
        sel.end = 62.5;
        approx(evaluate_range_unit(&sel, 2, 4), 0.0, 1e-12);
    }

    #[test]
    fn range_selector_all_six_shapes_match_hand_computed_values() {
        // 4 units, start=0, end=4 (index units), centres = 0.5, 1.5, 2.5, 3.5
        // u = 0.125, 0.375, 0.625, 0.875
        let base = RangeSelector {
            units: RangeUnits::Index,
            start: 0.0,
            end: 4.0,
            ..Default::default()
        };
        let us = [0.125, 0.375, 0.625, 0.875];

        // RampUp: w = u; beyond end stays 1.0, before start stays 0.0
        let mut s = RangeSelector {
            shape: RangeShape::RampUp,
            ..base.clone()
        };
        for (i, &u) in us.iter().enumerate() {
            approx(evaluate_range_unit(&s, i, 4), u, 1e-12);
        }
        // Offset shifts [0, 4] to [1, 3] (start=1, end=3): char 0 (c=0.5) => 0.0, char 3 (c=3.5) => 1.0
        s.start = 1.0;
        s.end = 3.0;
        approx(evaluate_range_unit(&s, 0, 4), 0.0, 1e-12);
        approx(evaluate_range_unit(&s, 1, 4), 0.25, 1e-12);
        approx(evaluate_range_unit(&s, 2, 4), 0.75, 1e-12);
        approx(evaluate_range_unit(&s, 3, 4), 1.0, 1e-12);

        // RampDown: w = 1 - u; before start stays 1.0, after end stays 0.0
        s.shape = RangeShape::RampDown;
        approx(evaluate_range_unit(&s, 0, 4), 1.0, 1e-12);
        approx(evaluate_range_unit(&s, 1, 4), 0.75, 1e-12);
        approx(evaluate_range_unit(&s, 2, 4), 0.25, 1e-12);
        approx(evaluate_range_unit(&s, 3, 4), 0.0, 1e-12);

        // Triangle on [0, 4]: 1 - |2u - 1| => 0.25, 0.75, 0.75, 0.25
        let tri = RangeSelector {
            shape: RangeShape::Triangle,
            ..base.clone()
        };
        for (i, want) in [0.25, 0.75, 0.75, 0.25].into_iter().enumerate() {
            approx(evaluate_range_unit(&tri, i, 4), want, 1e-12);
        }

        // Round on [0, 4]: sqrt(1 - (2u - 1)^2)
        let rnd = RangeSelector {
            shape: RangeShape::Round,
            ..base.clone()
        };
        for (i, &u) in us.iter().enumerate() {
            let d = 2.0 * u - 1.0;
            approx(evaluate_range_unit(&rnd, i, 4), (1.0 - d * d).sqrt(), 1e-12);
        }

        // Smooth on [0, 4]: 0.5 * (1 - cos(2*pi*u))
        let sm = RangeSelector {
            shape: RangeShape::Smooth,
            ..base
        };
        for (i, &u) in us.iter().enumerate() {
            let want = 0.5 * (1.0 - (2.0 * PI * u).cos());
            approx(evaluate_range_unit(&sm, i, 4), want, 1e-12);
        }
    }

    #[test]
    fn range_selector_ease_high_and_low_exact_values() {
        // (0, 0) -> identity
        approx(apply_selector_ease(0.25, 0.0, 0.0), 0.25, 1e-12);
        approx(apply_selector_ease(0.5, 0.0, 0.0), 0.5, 1e-12);
        // (100, 100) -> smoothstep 3t^2 - 2t^3
        approx(
            apply_selector_ease(0.25, 100.0, 100.0),
            3.0 * 0.0625 - 2.0 * 0.015625,
            1e-12,
        );
        approx(apply_selector_ease(0.5, 100.0, 100.0), 0.5, 1e-12);
        // ease_high=100, ease_low=0 => m0=1, m1=0 => H(0.5) = 0.625
        approx(apply_selector_ease(0.5, 0.0, 100.0), 0.625, 1e-12);
        // ease_low=100, ease_high=0 => m0=0, m1=1 => H(0.5) = 0.375
        approx(apply_selector_ease(0.5, 100.0, 0.0), 0.375, 1e-12);
        // Negative ease (-100, 100) => m0=2, m1=0 => 2t - t^2 => H(0.5) = 0.75
        approx(apply_selector_ease(0.5, -100.0, 100.0), 0.75, 1e-12);
        // Monotonicity across extreme corners
        for &l in &[-100.0, -50.0, 0.0, 50.0, 100.0] {
            for &h in &[-100.0, -50.0, 0.0, 50.0, 100.0] {
                let mut prev = -1.0;
                for k in 0..=20 {
                    let v = apply_selector_ease(k as f64 / 20.0, l, h);
                    assert!(v >= prev - 1e-12 && (0.0..=1.0).contains(&v));
                    prev = v;
                }
            }
        }
    }

    #[test]
    fn selector_basis_and_modes_match_reference() {
        let map = ClusterMap::from_lines(&["ab cd", "ef"]);
        // Characters: 7 ("a","b"," ","c","d","e","f")
        assert_eq!(map.unit_count(SelectorBasis::Characters), 7);
        // Excluding spaces: 6
        assert_eq!(map.unit_count(SelectorBasis::CharactersExcludingSpaces), 6);
        assert_eq!(
            map.unit_index(2, SelectorBasis::CharactersExcludingSpaces),
            None
        );
        assert_eq!(
            map.unit_index(3, SelectorBasis::CharactersExcludingSpaces),
            Some(2)
        );
        // Words: 3 ("ab", "cd", "ef")
        assert_eq!(map.unit_count(SelectorBasis::Words), 3);
        assert_eq!(map.unit_index(0, SelectorBasis::Words), Some(0));
        assert_eq!(map.unit_index(2, SelectorBasis::Words), None);
        assert_eq!(map.unit_index(3, SelectorBasis::Words), Some(1));
        assert_eq!(map.unit_index(5, SelectorBasis::Words), Some(2));
        // Lines: 2
        assert_eq!(map.unit_count(SelectorBasis::Lines), 2);
        assert_eq!(map.unit_index(4, SelectorBasis::Lines), Some(0));
        assert_eq!(map.unit_index(5, SelectorBasis::Lines), Some(1));

        // Selector modes: hand-computed combination of [0.8, 0.4]
        approx(
            combine_selector_weight(0.8, 0.4, SelectorMode::Add),
            1.0,
            1e-12,
        );
        approx(
            combine_selector_weight(0.8, 0.4, SelectorMode::Subtract),
            0.4,
            1e-12,
        );
        approx(
            combine_selector_weight(0.8, 0.4, SelectorMode::Intersect),
            0.32,
            1e-12,
        );
        approx(
            combine_selector_weight(0.8, 0.4, SelectorMode::Min),
            0.4,
            1e-12,
        );
        approx(
            combine_selector_weight(0.8, 0.4, SelectorMode::Max),
            0.8,
            1e-12,
        );
        approx(
            combine_selector_weight(0.8, 0.4, SelectorMode::Difference),
            0.4,
            1e-12,
        );

        // Two selectors: Add 0..100% (amount 100%) + Subtract 0..50% (amount 100%) on 4 chars
        let map4 = ClusterMap::from_lines(&["ABCD"]);
        let sels = vec![
            TextSelector::Range(RangeSelector {
                id: "r1".into(),
                mode: SelectorMode::Add,
                start: 0.0,
                end: 100.0,
                ..Default::default()
            }),
            TextSelector::Range(RangeSelector {
                id: "r2".into(),
                mode: SelectorMode::Subtract,
                start: 0.0,
                end: 50.0,
                ..Default::default()
            }),
        ];
        let w = evaluate_animator_weights(&sels, &map4, 0.0);
        assert_eq!(w, vec![[0.0, 0.0], [0.0, 0.0], [1.0, 1.0], [1.0, 1.0]]);
    }

    #[test]
    fn randomize_order_is_bijection_and_deterministic() {
        let map = ClusterMap::from_lines(&["ABCDEFGH"]);
        let sel = TextSelector::Range(RangeSelector {
            start: 0.0,
            end: 50.0,
            randomize_order: true,
            random_seed: 42,
            ..Default::default()
        });
        let w1 = evaluate_animator_weights(std::slice::from_ref(&sel), &map, 0.0);
        let w2 = evaluate_animator_weights(std::slice::from_ref(&sel), &map, 0.0);
        assert_eq!(w1, w2);
        let selected_count = w1.iter().filter(|w| w[0] > 0.5).count();
        assert_eq!(selected_count, 4, "exactly half of the 8 units selected");
    }

    #[test]
    fn wiggly_selector_determinism_correlation_and_lock_dimensions() {
        let mut sel = WigglySelector {
            max_amount: 100.0,
            min_amount: -100.0,
            wiggles_per_second: 2.0,
            correlation: 100.0,
            lock_dimensions: true,
            random_seed: 7,
            ..Default::default()
        };
        // 100% correlation: all units share the exact same value at a given time
        let a = evaluate_wiggly_unit(&sel, 0, 1.25);
        let b = evaluate_wiggly_unit(&sel, 5, 1.25);
        assert_eq!(a, b);
        assert_eq!(a[0], a[1], "locked dimensions must match");
        assert!((-1.0..=1.0).contains(&a[0]));

        // 0% correlation and unlocked dimensions: different units and axes diverge, still deterministic
        sel.correlation = 0.0;
        sel.lock_dimensions = false;
        let u0 = evaluate_wiggly_unit(&sel, 0, 1.25);
        let u1 = evaluate_wiggly_unit(&sel, 1, 1.25);
        assert_ne!(u0[0], u0[1], "unlocked axes should differ");
        assert_ne!(u0, u1, "uncorrelated units should differ");
        assert_eq!(u0, evaluate_wiggly_unit(&sel, 0, 1.25), "deterministic");
    }

    #[test]
    fn stacked_animators_combine_all_properties_accurately() {
        let map = ClusterMap::from_lines(&["AB"]);
        // Animator 1: full selection on both A and B
        let a1 = TextAnimator {
            id: "a1".into(),
            name: "First".into(),
            enabled: true,
            properties: AnimatorProperties {
                position: Some([10.0, -20.0]),
                scale: Some([200.0, 50.0]),
                rotation: Some(30.0),
                skew: Some(15.0),
                skew_axis: Some(0.0),
                tracking: Some(4.0),
                fill_color: Some([200, 100, 0]),
                stroke_color: Some([0, 200, 100]),
                opacity: Some(50.0),
                blur: Some(6.0),
            },
            selectors: vec![],
        };
        // Animator 2: selects only B (50%..100%), stacks on top
        let a2 = TextAnimator {
            id: "a2".into(),
            name: "Second".into(),
            enabled: true,
            properties: AnimatorProperties {
                position: Some([5.0, 10.0]),
                scale: Some([50.0, 200.0]),
                rotation: Some(-10.0),
                skew: Some(5.0),
                skew_axis: None,
                tracking: Some(2.0),
                fill_color: Some([100, 200, 100]),
                stroke_color: None,
                opacity: Some(50.0),
                blur: Some(4.0),
            },
            selectors: vec![TextSelector::Range(RangeSelector {
                start: 50.0,
                end: 100.0,
                ..Default::default()
            })],
        };
        let base = vec![([255, 255, 255], [0, 0, 0]); 2];
        let states = evaluate_animators(&[a1, a2], &map, 0.0, &base);

        // Cluster A: only a1 applies
        assert_eq!(states[0].position, [10.0, -20.0]);
        assert_eq!(states[0].scale, [2.0, 0.5]);
        approx(states[0].rotation, 30.0, 1e-12);
        approx(states[0].skew, 15.0, 1e-12);
        approx(states[0].tracking, 4.0, 1e-12);
        assert_eq!(states[0].fill_color, Some([200, 100, 0]));
        assert_eq!(states[0].stroke_color, Some([0, 200, 100]));
        approx(states[0].opacity, 0.5, 1e-12);
        approx(states[0].blur, 6.0, 1e-12);

        // Cluster B: a1 then a2 stacked
        assert_eq!(states[1].position, [15.0, -10.0]);
        approx(states[1].scale[0], 1.0, 1e-12); // 2.0 * 0.5
        approx(states[1].scale[1], 1.0, 1e-12); // 0.5 * 2.0
        approx(states[1].rotation, 20.0, 1e-12);
        approx(states[1].skew, 20.0, 1e-12);
        approx(states[1].tracking, 6.0, 1e-12);
        assert_eq!(states[1].fill_color, Some([100, 200, 100]));
        assert_eq!(states[1].stroke_color, Some([0, 200, 100]));
        approx(states[1].opacity, 0.25, 1e-12); // 0.5 * 0.5
        approx(states[1].blur, 10.0, 1e-12); // 6 + 4
    }

    #[test]
    fn text_path_arc_length_tangent_reverse_and_force_align() {
        // Horizontal line from (0, 0.5) to (1, 0.5) in a 400x200 box => length 400
        let mut path = TextPath {
            vertices: vec![
                PathVertex {
                    position: [0.0, 0.5],
                    in_handle: [0.0, 0.0],
                    out_handle: [0.0, 0.0],
                },
                PathVertex {
                    position: [1.0, 0.5],
                    in_handle: [0.0, 0.0],
                    out_handle: [0.0, 0.0],
                },
            ],
            closed: false,
            reversed: false,
            perpendicular: true,
            force_alignment: true,
            first_margin: 40.0,
            last_margin: 60.0,
        };
        let curve = TextPathCurve::build(&path, (10.0, 20.0), (400.0, 200.0)).unwrap();
        approx(curve.total_length, 400.0, 1e-6);
        let mid = curve.sample(200.0);
        approx(mid.position[0], 210.0, 1e-6);
        approx(mid.position[1], 120.0, 1e-6);
        approx(mid.tangent[0], 1.0, 1e-6);
        approx(mid.tangent[1], 0.0, 1e-6);
        approx(mid.normal[0], 0.0, 1e-6);
        approx(mid.normal[1], 1.0, 1e-6);
        approx(mid.angle_radians, 0.0, 1e-6);

        // Force alignment: available = 400 - 40 - 60 = 300; line_width = 100; 3 chars at centres 10, 50, 90
        // extra_gap = (300 - 100) / 2 = 100 => distances: 40+10=50, 40+50+100=190, 40+90+200=330
        let dists = curve.line_cluster_distances(&[10.0, 50.0, 90.0], 100.0, HAlign::Left, &path);
        approx(dists[0], 50.0, 1e-6);
        approx(dists[1], 190.0, 1e-6);
        approx(dists[2], 330.0, 1e-6);

        // Reversed path flips start/end and tangent points left (-1, 0)
        path.reversed = true;
        let rev = TextPathCurve::build(&path, (10.0, 20.0), (400.0, 200.0)).unwrap();
        let s0 = rev.sample(0.0);
        approx(s0.position[0], 410.0, 1e-6);
        approx(s0.tangent[0], -1.0, 1e-6);
        approx(s0.angle_radians.abs(), PI, 1e-6);

        // Quarter-circle cubic Bezier approximation (k = 0.55228475): radius 100 in 200x200 box
        let k = 0.5522847498307936 * 0.5;
        let arc = TextPath {
            vertices: vec![
                PathVertex {
                    position: [0.0, 0.5],
                    in_handle: [0.0, 0.0],
                    out_handle: [0.0, -k],
                },
                PathVertex {
                    position: [0.5, 0.0],
                    in_handle: [-k, 0.0],
                    out_handle: [0.0, 0.0],
                },
            ],
            closed: false,
            reversed: false,
            perpendicular: true,
            force_alignment: false,
            first_margin: 0.0,
            last_margin: 0.0,
        };
        let arc_curve = TextPathCurve::build(&arc, (0.0, 0.0), (200.0, 200.0)).unwrap();
        // Arc length of quarter circle radius 100 is 50 * PI ≈ 157.0796
        approx(arc_curve.total_length, 50.0 * PI, 0.25);
        // Midpoint at 45°: tangent should be at -45° (+X, -Y)
        let mid_arc = arc_curve.sample(arc_curve.total_length * 0.5);
        approx(mid_arc.angle_radians, -PI * 0.25, 0.01);
    }
}
