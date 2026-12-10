//! Stackable text animators: each animator holds the properties it changes and the selectors that say how much of
//! each character, word or line it reaches; a text item stacks any number of them, top to bottom, over its preset
//! motion. Text on a path places the laid-out lines along a Bézier path in the text box.

use editor_types::layer::PathVertex;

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

/// The units a selector counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectorBasis {
    /// Grapheme clusters as shaped (a ligature counts once), spaces included.
    Characters,
    CharactersExcludingSpaces,
    Words,
    Lines,
}

/// Whether a range selector's start, end and offset are percentages of the unit count or unit indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeUnits {
    Percent,
    Index,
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
