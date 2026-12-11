use editor_types::text::PathVerb;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

/// Point corner style shared by Wiggle Paths and Zig-Zag operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum PathPointKind {
    #[default]
    Corner,
    Smooth,
}

/// Composite stacking order for Repeater copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RepeaterComposite {
    /// Later copies paint above earlier copies (copy 0 on bottom, copy N-1 on top).
    #[default]
    Above,
    /// Earlier copies paint above later copies (copy 0 on top, copy N-1 on bottom).
    Below,
}

/// Line join style for Offset Paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OffsetLineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// Boolean operation mode for Merge Paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MergePathsMode {
    /// Combine all subpaths into one compound path without clipping.
    #[default]
    Merge,
    /// Boolean union (A U B).
    Add,
    /// Boolean difference (A \ B).
    Subtract,
    /// Boolean intersection (A ∩ B).
    Intersect,
    /// Boolean symmetric difference / XOR (A ⊕ B).
    Exclude,
}

/// Repeater procedural shape operator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepeaterModifier {
    pub enabled: bool,
    pub copies: f64,
    pub offset: f64,
    pub anchor: [f64; 2],
    pub position: [f64; 2],
    /// Per-copy scale percentage (`[100.0, 100.0]` is identity).
    pub scale: [f64; 2],
    /// Per-copy rotation in degrees.
    pub rotation: f64,
    /// Opacity percentage of the first copy (`0.0..=100.0`).
    pub start_opacity: f64,
    /// Opacity percentage of the last copy (`0.0..=100.0`).
    pub end_opacity: f64,
    pub composite: RepeaterComposite,
}

impl Default for RepeaterModifier {
    fn default() -> Self {
        Self {
            enabled: true,
            copies: 3.0,
            offset: 0.0,
            anchor: [0.0, 0.0],
            position: [100.0, 0.0],
            scale: [100.0, 100.0],
            rotation: 0.0,
            start_opacity: 100.0,
            end_opacity: 100.0,
            composite: RepeaterComposite::Above,
        }
    }
}

/// Deterministic seeded Wiggle Paths procedural operator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WigglePathsModifier {
    pub enabled: bool,
    pub size: f64,
    pub detail: f64,
    pub points: PathPointKind,
    pub wiggles_per_second: f64,
    /// Spatial correlation percentage (`0.0..=100.0`).
    pub correlation: f64,
    /// Temporal phase offset in degrees.
    pub temporal_phase: f64,
    /// Spatial phase offset in degrees.
    pub spatial_phase: f64,
    pub seed: u64,
}

impl Default for WigglePathsModifier {
    fn default() -> Self {
        Self {
            enabled: true,
            size: 10.0,
            detail: 10.0,
            points: PathPointKind::Corner,
            wiggles_per_second: 2.0,
            correlation: 50.0,
            temporal_phase: 0.0,
            spatial_phase: 0.0,
            seed: 1,
        }
    }
}

/// Zig-Zag procedural operator subdividing segments into sawtooth or sinusoidal waves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZigZagModifier {
    pub enabled: bool,
    pub size: f64,
    pub ridges_per_segment: f64,
    pub points: PathPointKind,
}

impl Default for ZigZagModifier {
    fn default() -> Self {
        Self {
            enabled: true,
            size: 10.0,
            ridges_per_segment: 5.0,
            points: PathPointKind::Corner,
        }
    }
}

/// Round Corners fillet procedural operator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundCornersModifier {
    pub enabled: bool,
    pub radius: f64,
}

impl Default for RoundCornersModifier {
    fn default() -> Self {
        Self {
            enabled: true,
            radius: 10.0,
        }
    }
}

/// Offset Paths procedural operator expanding or contracting outlines.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OffsetPathsModifier {
    pub enabled: bool,
    pub amount: f64,
    pub line_join: OffsetLineJoin,
    pub miter_limit: f64,
}

impl Default for OffsetPathsModifier {
    fn default() -> Self {
        Self {
            enabled: true,
            amount: 10.0,
            line_join: OffsetLineJoin::Miter,
            miter_limit: 4.0,
        }
    }
}

/// Merge Paths boolean path operator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergePathsModifier {
    pub enabled: bool,
    pub mode: MergePathsMode,
}

impl Default for MergePathsModifier {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: MergePathsMode::Add,
        }
    }
}

/// A single stackable procedural shape operator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ShapeModifier {
    Repeater(RepeaterModifier),
    WigglePaths(WigglePathsModifier),
    ZigZag(ZigZagModifier),
    RoundCorners(RoundCornersModifier),
    OffsetPaths(OffsetPathsModifier),
    MergePaths(MergePathsModifier),
}

impl ShapeModifier {
    pub fn is_enabled(&self) -> bool {
        match self {
            Self::Repeater(m) => m.enabled,
            Self::WigglePaths(m) => m.enabled,
            Self::ZigZag(m) => m.enabled,
            Self::RoundCorners(m) => m.enabled,
            Self::OffsetPaths(m) => m.enabled,
            Self::MergePaths(m) => m.enabled,
        }
    }
}

/// A single evaluated paintable shape instance emitted by a modifier stack.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeOpInstance {
    /// Separate vector paths carried by this instance (flattened into one draw on paint,
    /// or consumed as operands by Merge Paths).
    pub paths: Vec<Vec<PathVerb>>,
    /// Accumulated opacity multiplier in `[0.0, 1.0]`.
    pub opacity: f64,
}

impl ShapeOpInstance {
    /// Concatenate all subpaths of this instance into a single `Vec<PathVerb>`.
    pub fn combined_verbs(&self) -> Vec<PathVerb> {
        let cap: usize = self.paths.iter().map(Vec::len).sum();
        let mut out = Vec::with_capacity(cap);
        for path in &self.paths {
            out.extend_from_slice(path);
        }
        out
    }
}

/// A flattened 2D polyline contour in double precision.
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
}

const DEFAULT_FLATNESS: f64 = 0.08;
const MAX_REPEATER_COPIES: usize = 512;
const GEOM_EPS: f64 = 1e-7;

fn pt_dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

fn pt_sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn pt_add(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn pt_scale(a: [f64; 2], s: f64) -> [f64; 2] {
    [a[0] * s, a[1] * s]
}

fn pt_dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn pt_cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn to_f64(p: [f32; 2]) -> [f64; 2] {
    [f64::from(p[0]), f64::from(p[1])]
}

fn to_f32(p: [f64; 2]) -> [f32; 2] {
    [p[0] as f32, p[1] as f32]
}

/// Signed area of a polygon in Y-down screen coordinates (`> 0` is clockwise).
pub fn contour_signed_area(points: &[[f64; 2]]) -> f64 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

/// Total signed area across all closed contours of a `PathVerb` sequence.
pub fn path_signed_area(verbs: &[PathVerb]) -> f64 {
    let contours = path_verbs_to_contours(verbs, DEFAULT_FLATNESS);
    contours
        .iter()
        .filter(|c| c.closed && c.points.len() >= 3)
        .map(|c| contour_signed_area(&c.points))
        .sum()
}

fn flatten_quad(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], flatness: f64, out: &mut Vec<[f64; 2]>) {
    let dd = [p0[0] - 2.0 * p1[0] + p2[0], p0[1] - 2.0 * p1[1] + p2[1]];
    let tol = flatness.max(1e-3);
    let n = ((dd[0].hypot(dd[1]) / (4.0 * tol)).sqrt().ceil() as usize).clamp(1, 256);
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let u = 1.0 - t;
        out.push([
            u * u * p0[0] + 2.0 * u * t * p1[0] + t * t * p2[0],
            u * u * p0[1] + 2.0 * u * t * p1[1] + t * t * p2[1],
        ]);
    }
}

fn flatten_cubic(
    p0: [f64; 2],
    p1: [f64; 2],
    p2: [f64; 2],
    p3: [f64; 2],
    flatness: f64,
    out: &mut Vec<[f64; 2]>,
) {
    let d1 = (p0[0] - 2.0 * p1[0] + p2[0]).hypot(p0[1] - 2.0 * p1[1] + p2[1]);
    let d2 = (p1[0] - 2.0 * p2[0] + p3[0]).hypot(p1[1] - 2.0 * p2[1] + p3[1]);
    let tol = flatness.max(1e-3);
    let n = ((0.75 * d1.max(d2) / tol).sqrt().ceil() as usize).clamp(1, 256);
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let u = 1.0 - t;
        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        out.push([
            a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
            a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1],
        ]);
    }
}

fn dedup_contour_points(points: &mut Vec<[f64; 2]>, closed: bool) {
    let mut cleaned: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for &p in points.iter() {
        if !p[0].is_finite() || !p[1].is_finite() {
            continue;
        }
        if let Some(&prev) = cleaned.last()
            && pt_dist(prev, p) <= GEOM_EPS
        {
            continue;
        }
        cleaned.push(p);
    }
    if closed
        && cleaned.len() > 1
        && let (Some(&first), Some(&last)) = (cleaned.first(), cleaned.last())
        && pt_dist(first, last) <= GEOM_EPS
    {
        cleaned.pop();
    }
    *points = cleaned;
}

/// Convert `PathVerb` commands into flattened polyline contours.
pub fn path_verbs_to_contours(verbs: &[PathVerb], flatness: f64) -> Vec<Contour> {
    let mut contours = Vec::new();
    let mut current: Vec<[f64; 2]> = Vec::new();
    let mut last = [0.0f64; 2];
    let mut start = [0.0f64; 2];

    let flush = |pts: &mut Vec<[f64; 2]>, closed: bool, contours: &mut Vec<Contour>| {
        dedup_contour_points(pts, closed);
        let min_len = if closed { 3 } else { 2 };
        if pts.len() >= min_len {
            contours.push(Contour {
                points: std::mem::take(pts),
                closed,
            });
        } else {
            pts.clear();
        }
    };

    for verb in verbs {
        match *verb {
            PathVerb::Move(p) => {
                if !current.is_empty() {
                    flush(&mut current, false, &mut contours);
                }
                let p64 = to_f64(p);
                current.push(p64);
                last = p64;
                start = p64;
            }
            PathVerb::Line(p) => {
                let p64 = to_f64(p);
                current.push(p64);
                last = p64;
            }
            PathVerb::Quad(c, p) => {
                let p64 = to_f64(p);
                flatten_quad(last, to_f64(c), p64, flatness, &mut current);
                last = p64;
            }
            PathVerb::Cubic(c1, c2, p) => {
                let p64 = to_f64(p);
                flatten_cubic(last, to_f64(c1), to_f64(c2), p64, flatness, &mut current);
                last = p64;
            }
            PathVerb::Close => {
                flush(&mut current, true, &mut contours);
                last = start;
            }
        }
    }
    if !current.is_empty() {
        flush(&mut current, false, &mut contours);
    }
    contours
}

/// Convert polyline contours back to `PathVerb` commands.
pub fn contours_to_path_verbs(contours: &[Contour]) -> Vec<PathVerb> {
    let mut verbs = Vec::new();
    for contour in contours {
        let Some(&first) = contour.points.first() else {
            continue;
        };
        if contour.points.len() < 2 {
            continue;
        }
        verbs.push(PathVerb::Move(to_f32(first)));
        for &p in &contour.points[1..] {
            verbs.push(PathVerb::Line(to_f32(p)));
        }
        if contour.closed {
            verbs.push(PathVerb::Close);
        }
    }
    verbs
}

fn transform_verbs(verbs: &[PathVerb], mut map: impl FnMut([f64; 2]) -> [f64; 2]) -> Vec<PathVerb> {
    let mut out = Vec::with_capacity(verbs.len());
    for verb in verbs {
        match *verb {
            PathVerb::Move(p) => out.push(PathVerb::Move(to_f32(map(to_f64(p))))),
            PathVerb::Line(p) => out.push(PathVerb::Line(to_f32(map(to_f64(p))))),
            PathVerb::Quad(c, p) => out.push(PathVerb::Quad(
                to_f32(map(to_f64(c))),
                to_f32(map(to_f64(p))),
            )),
            PathVerb::Cubic(c1, c2, p) => out.push(PathVerb::Cubic(
                to_f32(map(to_f64(c1))),
                to_f32(map(to_f64(c2))),
                to_f32(map(to_f64(p))),
            )),
            PathVerb::Close => out.push(PathVerb::Close),
        }
    }
    out
}

/// Fit Catmull-Rom-style smooth cubic Bézier curves through a contour's points.
fn smooth_contour_to_verbs(points: &[[f64; 2]], closed: bool, tension: f64) -> Vec<PathVerb> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let mut verbs = Vec::with_capacity(n + 2);
    verbs.push(PathVerb::Move(to_f32(points[0])));
    let seg_count = if closed { n } else { n - 1 };
    let k = (tension / 6.0).clamp(0.0, 0.5);
    for i in 0..seg_count {
        let p0 = if closed {
            points[(i + n - 1) % n]
        } else if i == 0 {
            points[0]
        } else {
            points[i - 1]
        };
        let p1 = points[i];
        let p2 = points[(i + 1) % n];
        let p3 = if closed {
            points[(i + 2) % n]
        } else if i + 2 < n {
            points[i + 2]
        } else {
            points[n - 1]
        };
        let c1 = pt_add(p1, pt_scale(pt_sub(p2, p0), k));
        let c2 = pt_sub(p2, pt_scale(pt_sub(p3, p1), k));
        verbs.push(PathVerb::Cubic(to_f32(c1), to_f32(c2), to_f32(p2)));
    }
    if closed {
        verbs.push(PathVerb::Close);
    }
    verbs
}

// ============================================================================
// 1. Repeater
// ============================================================================

/// Apply a `RepeaterModifier` to an existing list of shape instances.
pub fn apply_repeater(
    instances: &[ShapeOpInstance],
    modifier: &RepeaterModifier,
    pivot: [f64; 2],
) -> Vec<ShapeOpInstance> {
    if !modifier.enabled {
        return instances.to_vec();
    }
    let raw_copies = if modifier.copies.is_finite() {
        modifier.copies.max(0.0)
    } else {
        0.0
    };
    let whole_copies = (raw_copies.ceil() as usize).min(MAX_REPEATER_COPIES);
    if whole_copies == 0 {
        return Vec::new();
    }
    let last_frac = raw_copies - (whole_copies as f64 - 1.0);
    let last_frac_alpha = if last_frac < 1.0 - 1e-6 {
        last_frac.clamp(0.0, 1.0)
    } else {
        1.0
    };

    let anchor_world = [pivot[0] + modifier.anchor[0], pivot[1] + modifier.anchor[1]];
    let sx_base = (modifier.scale[0] / 100.0).max(0.0);
    let sy_base = (modifier.scale[1] / 100.0).max(0.0);
    let start_op = modifier.start_opacity.clamp(0.0, 100.0) / 100.0;
    let end_op = modifier.end_opacity.clamp(0.0, 100.0) / 100.0;

    let mut out = Vec::with_capacity(instances.len().saturating_mul(whole_copies));
    let indices: Vec<usize> = match modifier.composite {
        RepeaterComposite::Above => (0..whole_copies).collect(),
        RepeaterComposite::Below => (0..whole_copies).rev().collect(),
    };

    for copy_idx in indices {
        let idx = copy_idx as f64 + modifier.offset;
        let tx = modifier.position[0] * idx;
        let ty = modifier.position[1] * idx;
        let sx = if sx_base == 0.0 && idx == 0.0 {
            1.0
        } else {
            sx_base.powf(idx)
        };
        let sy = if sy_base == 0.0 && idx == 0.0 {
            1.0
        } else {
            sy_base.powf(idx)
        };
        let (sin_r, cos_r) = (modifier.rotation * idx).to_radians().sin_cos();

        let t_op = if whole_copies <= 1 {
            0.0
        } else {
            copy_idx as f64 / (whole_copies - 1) as f64
        };
        let mut copy_opacity = start_op + (end_op - start_op) * t_op;
        if copy_idx + 1 == whole_copies {
            copy_opacity *= last_frac_alpha;
        }
        copy_opacity = copy_opacity.clamp(0.0, 1.0);

        for inst in instances {
            let paths = inst
                .paths
                .iter()
                .map(|verbs| {
                    transform_verbs(verbs, |p| {
                        let dx = (p[0] - anchor_world[0]) * sx;
                        let dy = (p[1] - anchor_world[1]) * sy;
                        let rx = dx * cos_r - dy * sin_r;
                        let ry = dx * sin_r + dy * cos_r;
                        [anchor_world[0] + rx + tx, anchor_world[1] + ry + ty]
                    })
                })
                .collect();
            out.push(ShapeOpInstance {
                paths,
                opacity: (inst.opacity * copy_opacity).clamp(0.0, 1.0),
            });
        }
    }
    out
}

// ============================================================================
// 2. Wiggle Paths (deterministic, frame-order independent)
// ============================================================================

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn hash_unit_signed(seed: u64, a: i64, b: i64, channel: u64) -> f64 {
    let mut h = splitmix64(seed ^ channel.wrapping_mul(0x517c_c1b7_2722_0a95));
    h = splitmix64(h ^ (a as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    h = splitmix64(h ^ (b as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9));
    // Map upper 53 bits to [-1.0, 1.0].
    let u = (h >> 11) as f64 / ((1u64 << 53) as f64);
    u * 2.0 - 1.0
}

fn quintic(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Smooth deterministic 2D value noise in `[-1.0, 1.0]`.
fn value_noise_2d(seed: u64, x: f64, y: f64, channel: u64) -> f64 {
    let xi = x.floor() as i64;
    let yi = y.floor() as i64;
    let fx = quintic(x - x.floor());
    let fy = quintic(y - y.floor());

    let n00 = hash_unit_signed(seed, xi, yi, channel);
    let n10 = hash_unit_signed(seed, xi + 1, yi, channel);
    let n01 = hash_unit_signed(seed, xi, yi + 1, channel);
    let n11 = hash_unit_signed(seed, xi + 1, yi + 1, channel);

    let nx0 = n00 + (n10 - n00) * fx;
    let nx1 = n01 + (n11 - n01) * fx;
    nx0 + (nx1 - nx0) * fy
}

fn subdivide_contour_for_wiggle(contour: &Contour, detail: f64) -> Vec<[f64; 2]> {
    let n = contour.points.len();
    if n < 2 {
        return contour.points.clone();
    }
    let seg_count = if contour.closed { n } else { n - 1 };
    let density = detail.max(0.0);
    let mut out = Vec::new();
    for i in 0..seg_count {
        let a = contour.points[i];
        let b = contour.points[(i + 1) % n];
        let len = pt_dist(a, b);
        let steps = if density <= 0.0 || len <= GEOM_EPS {
            1
        } else {
            ((len * density / 100.0).ceil() as usize).clamp(1, 128)
        };
        for s in 0..steps {
            let t = s as f64 / steps as f64;
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
    }
    if !contour.closed
        && let Some(&last) = contour.points.last()
    {
        out.push(last);
    }
    out
}

/// Apply deterministic, frame-order-independent Wiggle Paths displacement to a `PathVerb` path.
pub fn apply_wiggle_paths(
    verbs: &[PathVerb],
    modifier: &WigglePathsModifier,
    time_seconds: f64,
) -> Vec<PathVerb> {
    if !modifier.enabled || modifier.size.abs() <= GEOM_EPS {
        return verbs.to_vec();
    }
    let contours = path_verbs_to_contours(verbs, DEFAULT_FLATNESS);
    let corr = modifier.correlation.clamp(0.0, 100.0) / 100.0;
    let t_coord = time_seconds * modifier.wiggles_per_second + modifier.temporal_phase / 360.0;
    let s_phase = modifier.spatial_phase / 360.0;

    let mut out_verbs = Vec::new();
    for (contour_idx, contour) in contours.iter().enumerate() {
        let pts = subdivide_contour_for_wiggle(contour, modifier.detail);
        let m = pts.len();
        if m < 2 {
            continue;
        }
        // Cumulative arc length for spatial phase stability.
        let mut cum = vec![0.0f64; m];
        for i in 1..m {
            cum[i] = cum[i - 1] + pt_dist(pts[i - 1], pts[i]);
        }
        let total_len = cum.last().copied().unwrap_or(0.0).max(1.0);

        let contour_seed = splitmix64(modifier.seed ^ ((contour_idx as u64).wrapping_add(1)));
        let global_n = value_noise_2d(contour_seed, s_phase, t_coord, 10);
        let global_t = value_noise_2d(contour_seed, s_phase + 17.3, t_coord, 20);

        let mut displaced = Vec::with_capacity(m);
        for i in 0..m {
            let prev = if contour.closed {
                pts[(i + m - 1) % m]
            } else if i == 0 {
                pts[0]
            } else {
                pts[i - 1]
            };
            let next = if contour.closed {
                pts[(i + 1) % m]
            } else if i + 1 < m {
                pts[i + 1]
            } else {
                pts[m - 1]
            };
            let tang = pt_sub(next, prev);
            let tlen = tang[0].hypot(tang[1]);
            let (tx, ty) = if tlen > GEOM_EPS {
                (tang[0] / tlen, tang[1] / tlen)
            } else {
                (1.0, 0.0)
            };
            let (nx, ny) = (-ty, tx);

            // Spatial coordinate scales inversely with correlation so high correlation yields
            // smooth waves and low correlation yields independent per-vertex jitter.
            let spatial_freq = 1.0 + (1.0 - corr) * (m as f64 * 0.5).max(1.0);
            let s_coord = (cum[i] / total_len) * spatial_freq + s_phase;
            let local_n = value_noise_2d(contour_seed, s_coord, t_coord, 1);
            let local_t = value_noise_2d(contour_seed, s_coord + 31.7, t_coord, 2);

            let dn = ((1.0 - corr) * local_n + corr * global_n) * modifier.size;
            let dt = ((1.0 - corr) * local_t + corr * global_t) * modifier.size * 0.35;
            displaced.push([pts[i][0] + nx * dn + tx * dt, pts[i][1] + ny * dn + ty * dt]);
        }

        match modifier.points {
            PathPointKind::Corner => {
                out_verbs.extend(contours_to_path_verbs(&[Contour {
                    points: displaced,
                    closed: contour.closed,
                }]));
            }
            PathPointKind::Smooth => {
                out_verbs.extend(smooth_contour_to_verbs(&displaced, contour.closed, 1.0));
            }
        }
    }
    out_verbs
}

// ============================================================================
// 3. Zig-Zag
// ============================================================================

/// Apply Zig-Zag sawtooth (`Corner`) or sinusoidal (`Smooth`) wave modulation to a path.
pub fn apply_zig_zag(verbs: &[PathVerb], modifier: &ZigZagModifier) -> Vec<PathVerb> {
    if !modifier.enabled
        || modifier.size.abs() <= GEOM_EPS
        || modifier.ridges_per_segment <= GEOM_EPS
    {
        return verbs.to_vec();
    }
    let contours = path_verbs_to_contours(verbs, DEFAULT_FLATNESS);
    let ridges = (modifier.ridges_per_segment.round() as usize).clamp(1, 256);
    let steps_per_seg = ridges * 2;
    let mut out_verbs = Vec::new();

    for contour in &contours {
        let n = contour.points.len();
        if n < 2 {
            continue;
        }
        let seg_count = if contour.closed { n } else { n - 1 };

        match modifier.points {
            PathPointKind::Corner => {
                let mut pts = Vec::with_capacity(seg_count * steps_per_seg + 1);
                for i in 0..seg_count {
                    let a = contour.points[i];
                    let b = contour.points[(i + 1) % n];
                    let diff = pt_sub(b, a);
                    let len = diff[0].hypot(diff[1]);
                    if len <= GEOM_EPS {
                        continue;
                    }
                    let normal = [-diff[1] / len, diff[0] / len];
                    pts.push(a);
                    for s in 1..steps_per_seg {
                        let t = s as f64 / steps_per_seg as f64;
                        let sign = if s % 2 == 1 { 1.0 } else { -1.0 };
                        let base = [a[0] + diff[0] * t, a[1] + diff[1] * t];
                        pts.push(pt_add(base, pt_scale(normal, sign * modifier.size)));
                    }
                }
                if !contour.closed
                    && let Some(&last) = contour.points.last()
                {
                    pts.push(last);
                }
                out_verbs.extend(contours_to_path_verbs(&[Contour {
                    points: pts,
                    closed: contour.closed,
                }]));
            }
            PathPointKind::Smooth => {
                let mut started = false;
                for i in 0..seg_count {
                    let a = contour.points[i];
                    let b = contour.points[(i + 1) % n];
                    let diff = pt_sub(b, a);
                    let len = diff[0].hypot(diff[1]);
                    if len <= GEOM_EPS {
                        continue;
                    }
                    let tang = [diff[0] / len, diff[1] / len];
                    let normal = [-tang[1], tang[0]];
                    let step_len = len / steps_per_seg as f64;
                    let handle = step_len * 0.3642;

                    let mut wave_pts = Vec::with_capacity(steps_per_seg + 1);
                    wave_pts.push(a);
                    for s in 1..steps_per_seg {
                        let t = s as f64 / steps_per_seg as f64;
                        let sign = if s % 2 == 1 { 1.0 } else { -1.0 };
                        let base = [a[0] + diff[0] * t, a[1] + diff[1] * t];
                        wave_pts.push(pt_add(base, pt_scale(normal, sign * modifier.size)));
                    }
                    wave_pts.push(b);

                    if !started {
                        out_verbs.push(PathVerb::Move(to_f32(wave_pts[0])));
                        started = true;
                    }
                    for s in 0..steps_per_seg {
                        let p0 = wave_pts[s];
                        let p1 = wave_pts[s + 1];
                        let c1 = pt_add(p0, pt_scale(tang, handle));
                        let c2 = pt_sub(p1, pt_scale(tang, handle));
                        out_verbs.push(PathVerb::Cubic(to_f32(c1), to_f32(c2), to_f32(p1)));
                    }
                }
                if started && contour.closed {
                    out_verbs.push(PathVerb::Close);
                }
            }
        }
    }
    out_verbs
}

// ============================================================================
// 4. Round Corners (exact circular arc fillet without self-intersection)
// ============================================================================

/// Fillet sharp corners by `radius` with anti-self-intersection edge clamping.
pub fn apply_round_corners(verbs: &[PathVerb], modifier: &RoundCornersModifier) -> Vec<PathVerb> {
    if !modifier.enabled || modifier.radius <= GEOM_EPS {
        return verbs.to_vec();
    }
    let contours = path_verbs_to_contours(verbs, DEFAULT_FLATNESS);
    let mut out_verbs = Vec::new();

    for contour in &contours {
        let n = contour.points.len();
        if n < 3 {
            out_verbs.extend(contours_to_path_verbs(std::slice::from_ref(contour)));
            continue;
        }
        let mut started = false;
        let last_idx = n - 1;
        for i in 0..n {
            if !contour.closed && (i == 0 || i == last_idx) {
                let p = contour.points[i];
                if !started {
                    out_verbs.push(PathVerb::Move(to_f32(p)));
                    started = true;
                } else {
                    out_verbs.push(PathVerb::Line(to_f32(p)));
                }
                continue;
            }
            let prev = contour.points[(i + n - 1) % n];
            let cur = contour.points[i];
            let next = contour.points[(i + 1) % n];

            let v1 = pt_sub(prev, cur);
            let v2 = pt_sub(next, cur);
            let len1 = v1[0].hypot(v1[1]);
            let len2 = v2[0].hypot(v2[1]);
            if len1 <= GEOM_EPS || len2 <= GEOM_EPS {
                continue;
            }
            let u1 = pt_scale(v1, 1.0 / len1);
            let u2 = pt_scale(v2, 1.0 / len2);
            let dot = pt_dot(u1, u2).clamp(-1.0, 1.0);
            let theta = dot.acos();
            // Skip near-collinear or degenerate spikes.
            if theta < 1e-4 || (PI - theta).abs() < 1e-4 {
                if !started {
                    out_verbs.push(PathVerb::Move(to_f32(cur)));
                    started = true;
                } else {
                    out_verbs.push(PathVerb::Line(to_f32(cur)));
                }
                continue;
            }

            let tan_half = (0.5 * theta).tan();
            let desired_d = modifier.radius / tan_half;
            // Clamp to half of each adjacent edge so neighboring fillets never cross.
            let d = desired_d.min(len1 * 0.5).min(len2 * 0.5);
            let r_eff = d * tan_half;
            let phi = PI - theta;
            let k = (4.0 / 3.0) * (0.25 * phi).tan() * r_eff;

            let t1 = pt_add(cur, pt_scale(u1, d));
            let t2 = pt_add(cur, pt_scale(u2, d));
            let c1 = pt_sub(t1, pt_scale(u1, k));
            let c2 = pt_sub(t2, pt_scale(u2, k));

            if !started {
                out_verbs.push(PathVerb::Move(to_f32(t1)));
                started = true;
            } else {
                out_verbs.push(PathVerb::Line(to_f32(t1)));
            }
            out_verbs.push(PathVerb::Cubic(to_f32(c1), to_f32(c2), to_f32(t2)));
        }
        if started && contour.closed {
            out_verbs.push(PathVerb::Close);
        }
    }
    out_verbs
}

// ============================================================================
// 5. Offset Paths (Miter / Round / Bevel + positive/negative self-intersection cleanup)
// ============================================================================

fn line_intersection(p1: [f64; 2], d1: [f64; 2], p2: [f64; 2], d2: [f64; 2]) -> Option<[f64; 2]> {
    let denom = pt_cross(d1, d2);
    if denom.abs() <= 1e-10 {
        return None;
    }
    let t = pt_cross(pt_sub(p2, p1), d2) / denom;
    Some([p1[0] + d1[0] * t, p1[1] + d1[1] * t])
}

fn push_round_arc(
    center: [f64; 2],
    start: [f64; 2],
    end: [f64; 2],
    radius: f64,
    clockwise_in_ydown: bool,
    out: &mut Vec<[f64; 2]>,
) {
    let a0 = (start[1] - center[1]).atan2(start[0] - center[0]);
    let a1 = (end[1] - center[1]).atan2(end[0] - center[0]);
    let mut sweep = a1 - a0;
    if clockwise_in_ydown {
        while sweep < 0.0 {
            sweep += TAU;
        }
        while sweep > TAU {
            sweep -= TAU;
        }
    } else {
        while sweep > 0.0 {
            sweep -= TAU;
        }
        while sweep < -TAU {
            sweep += TAU;
        }
    }
    let abs_sweep = sweep.abs();
    let steps = ((abs_sweep * radius.abs() / 2.0).ceil() as usize).clamp(4, 32);
    out.push(start);
    for s in 1..steps {
        let ang = a0 + sweep * (s as f64 / steps as f64);
        out.push([
            center[0] + radius.abs() * ang.cos(),
            center[1] + radius.abs() * ang.sin(),
        ]);
    }
    out.push(end);
}

fn offset_single_contour(
    contour: &Contour,
    amount: f64,
    line_join: OffsetLineJoin,
    miter_limit: f64,
) -> Option<Contour> {
    let pts = &contour.points;
    let n = pts.len();
    if n < 2 || (contour.closed && n < 3) {
        return None;
    }
    let miter_cap = miter_limit.max(1.0);

    // Precompute unit edge tangents and outward normals (for CW Y-down, outward is (dy, -dx)).
    let seg_count = if contour.closed { n } else { n - 1 };
    let mut edges: Vec<[[f64; 2]; 4]> = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        let d = pt_sub(b, a);
        let len = d[0].hypot(d[1]);
        if len <= GEOM_EPS {
            continue;
        }
        let tang = [d[0] / len, d[1] / len];
        let norm = [tang[1], -tang[0]];
        edges.push([a, b, tang, norm]);
    }
    if edges.is_empty() || (contour.closed && edges.len() < 3) {
        return None;
    }

    if !contour.closed {
        let mut out_pts = Vec::with_capacity(edges.len() * 2);
        let first = edges[0];
        out_pts.push(pt_add(first[0], pt_scale(first[3], amount)));
        for i in 0..edges.len().saturating_sub(1) {
            let [_, p, t1, n1] = edges[i];
            let [_, _, t2, n2] = edges[i + 1];
            let e1 = pt_add(p, pt_scale(n1, amount));
            let s2 = pt_add(p, pt_scale(n2, amount));
            let is_outer = pt_cross(t1, t2) * amount > 0.0;
            if is_outer {
                emit_outer_join(
                    p,
                    e1,
                    s2,
                    t1,
                    t2,
                    amount,
                    line_join,
                    miter_cap,
                    &mut out_pts,
                );
            } else if let Some(hit) = line_intersection(e1, t1, s2, t2) {
                out_pts.push(hit);
            } else {
                out_pts.push(e1);
            }
        }
        if let Some(last) = edges.last() {
            out_pts.push(pt_add(last[1], pt_scale(last[3], amount)));
        }
        dedup_contour_points(&mut out_pts, false);
        return if out_pts.len() >= 2 {
            Some(Contour {
                points: out_pts,
                closed: false,
            })
        } else {
            None
        };
    }

    let original_area = contour_signed_area(pts);
    let m = edges.len();
    let mut out_pts = Vec::with_capacity(m * 2);
    for i in 0..m {
        let [_, p, t1, n1] = edges[(i + m - 1) % m];
        let [_, _, t2, n2] = edges[i];
        let e1 = pt_add(p, pt_scale(n1, amount));
        let s2 = pt_add(p, pt_scale(n2, amount));
        let is_outer = pt_cross(t1, t2) * amount > 0.0;
        if is_outer {
            emit_outer_join(
                p,
                e1,
                s2,
                t1,
                t2,
                amount,
                line_join,
                miter_cap,
                &mut out_pts,
            );
        } else if let Some(hit) = line_intersection(e1, t1, s2, t2) {
            out_pts.push(hit);
        } else {
            out_pts.push(e1);
        }
    }
    dedup_contour_points(&mut out_pts, true);
    if out_pts.len() < 3 {
        return None;
    }

    // Check collapse: if shrinking caused the contour to flip orientation or vanish, drop it.
    let new_area = contour_signed_area(&out_pts);
    if amount < 0.0 && original_area > 0.0 && new_area <= 1e-3 {
        return None;
    }
    if amount > 0.0 && original_area < 0.0 && new_area >= -1e-3 {
        return None;
    }
    // Additional exact inward-collapse check for convex/simple polygons: if centroid/inward
    // edges inverted completely, validate via planar cleanup.
    if amount < 0.0 && original_area > 0.0 {
        // Compute bbox span of original contour: if |amount| * 2 >= min(w, h), a simple shape
        // cannot survive a uniform negative offset.
        let (min_x, max_x, min_y, max_y) = contour_bbox(pts);
        if (-amount) * 2.0 >= (max_x - min_x).min(max_y - min_y) - 1e-6 {
            return None;
        }
    }

    Some(Contour {
        points: out_pts,
        closed: true,
    })
}

#[allow(clippy::too_many_arguments)]
fn emit_outer_join(
    corner: [f64; 2],
    e1: [f64; 2],
    s2: [f64; 2],
    t1: [f64; 2],
    t2: [f64; 2],
    amount: f64,
    line_join: OffsetLineJoin,
    miter_limit: f64,
    out: &mut Vec<[f64; 2]>,
) {
    match line_join {
        OffsetLineJoin::Bevel => {
            out.push(e1);
            out.push(s2);
        }
        OffsetLineJoin::Round => {
            push_round_arc(corner, e1, s2, amount, amount > 0.0, out);
        }
        OffsetLineJoin::Miter => {
            if let Some(hit) = line_intersection(e1, t1, s2, t2) {
                let miter_dist = pt_dist(corner, hit);
                if miter_dist <= amount.abs() * miter_limit + 1e-6 {
                    out.push(hit);
                    return;
                }
            }
            out.push(e1);
            out.push(s2);
        }
    }
}

fn contour_bbox(pts: &[[f64; 2]]) -> (f64, f64, f64, f64) {
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &p in pts {
        min_x = min_x.min(p[0]);
        max_x = max_x.max(p[0]);
        min_y = min_y.min(p[1]);
        max_y = max_y.max(p[1]);
    }
    (min_x, max_x, min_y, max_y)
}

/// Apply Offset Paths expansion or contraction to a `PathVerb` path.
pub fn apply_offset_paths(verbs: &[PathVerb], modifier: &OffsetPathsModifier) -> Vec<PathVerb> {
    if !modifier.enabled || modifier.amount.abs() <= GEOM_EPS {
        return verbs.to_vec();
    }
    let mut contours = path_verbs_to_contours(verbs, DEFAULT_FLATNESS);
    // Normalize single-contour closed shapes to CW (area > 0) so positive `amount` always
    // expands outward even if the input path had CCW winding.
    if contours.len() == 1 && contours[0].closed && contour_signed_area(&contours[0].points) < 0.0 {
        contours[0].points.reverse();
    }

    let mut open_out = Vec::new();
    let mut closed_out: Vec<Vec<[f64; 2]>> = Vec::new();
    for contour in &contours {
        if let Some(res) = offset_single_contour(
            contour,
            modifier.amount,
            modifier.line_join,
            modifier.miter_limit,
        ) {
            if res.closed {
                closed_out.push(res.points);
            } else {
                open_out.push(res);
            }
        }
    }

    let mut final_contours = open_out;
    if !closed_out.is_empty() {
        // Clean self-intersections and unify overlapping offset contours via exact boolean union.
        let cleaned = boolean_contours(&closed_out, &[], MergePathsMode::Add);
        for ring in cleaned {
            final_contours.push(Contour {
                points: ring,
                closed: true,
            });
        }
    }
    contours_to_path_verbs(&final_contours)
}

// ============================================================================
// 6. Merge Paths (exact 2D planar arrangement boolean clipping)
// ============================================================================

#[derive(Clone, Copy)]
struct Seg2 {
    a: [f64; 2],
    b: [f64; 2],
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

impl Seg2 {
    fn new(a: [f64; 2], b: [f64; 2]) -> Self {
        Self {
            a,
            b,
            min_x: a[0].min(b[0]),
            max_x: a[0].max(b[0]),
            min_y: a[1].min(b[1]),
            max_y: a[1].max(b[1]),
        }
    }

    fn bbox_overlaps(&self, other: &Self, eps: f64) -> bool {
        self.min_x <= other.max_x + eps
            && self.max_x + eps >= other.min_x
            && self.min_y <= other.max_y + eps
            && self.max_y + eps >= other.min_y
    }
}

/// Non-zero winding rule point-in-polygon test against a set of closed contours.
fn point_in_contours_nonzero(contours: &[Vec<[f64; 2]>], p: [f64; 2]) -> bool {
    let mut winding: i32 = 0;
    for ring in contours {
        let n = ring.len();
        if n < 3 {
            continue;
        }
        for i in 0..n {
            let a = ring[i];
            let b = ring[(i + 1) % n];
            if a[1] <= p[1] {
                if b[1] > p[1] && pt_cross(pt_sub(b, a), pt_sub(p, a)) > 0.0 {
                    winding += 1;
                }
            } else if b[1] <= p[1] && pt_cross(pt_sub(b, a), pt_sub(p, a)) < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

fn collect_segment_splits(s1: &Seg2, s2: &Seg2, t1_out: &mut Vec<f64>, t2_out: &mut Vec<f64>) {
    let eps = 1e-8;
    let d1 = pt_sub(s1.b, s1.a);
    let d2 = pt_sub(s2.b, s2.a);
    let denom = pt_cross(d1, d2);
    let diff = pt_sub(s2.a, s1.a);

    if denom.abs() > 1e-11 {
        let t1 = pt_cross(diff, d2) / denom;
        let t2 = pt_cross(diff, d1) / denom;
        if t1 >= -eps && t1 <= 1.0 + eps && t2 >= -eps && t2 <= 1.0 + eps {
            if t1 > eps && t1 < 1.0 - eps {
                t1_out.push(t1.clamp(0.0, 1.0));
            }
            if t2 > eps && t2 < 1.0 - eps {
                t2_out.push(t2.clamp(0.0, 1.0));
            }
        }
    } else {
        // Parallel: check collinearity via perpendicular distance from s2.a to line s1.
        let len1 = d1[0].hypot(d1[1]);
        let len2 = d2[0].hypot(d2[1]);
        if len1 <= GEOM_EPS || len2 <= GEOM_EPS {
            return;
        }
        let perp = pt_cross(diff, d1).abs() / len1;
        if perp > 1e-6 {
            return;
        }
        // Project endpoints of s2 onto s1 and vice versa.
        let inv_len1_sq = 1.0 / (len1 * len1);
        let inv_len2_sq = 1.0 / (len2 * len2);
        let u_a = pt_dot(pt_sub(s2.a, s1.a), d1) * inv_len1_sq;
        let u_b = pt_dot(pt_sub(s2.b, s1.a), d1) * inv_len1_sq;
        if u_a > eps && u_a < 1.0 - eps {
            t1_out.push(u_a);
        }
        if u_b > eps && u_b < 1.0 - eps {
            t1_out.push(u_b);
        }
        let v_a = pt_dot(pt_sub(s1.a, s2.a), d2) * inv_len2_sq;
        let v_b = pt_dot(pt_sub(s1.b, s2.a), d2) * inv_len2_sq;
        if v_a > eps && v_a < 1.0 - eps {
            t2_out.push(v_a);
        }
        if v_b > eps && v_b < 1.0 - eps {
            t2_out.push(v_b);
        }
    }
}

struct VertexPool {
    coords: Vec<[f64; 2]>,
    buckets: HashMap<(i64, i64), Vec<usize>>,
    tol: f64,
}

impl VertexPool {
    fn new(tol: f64) -> Self {
        Self {
            coords: Vec::new(),
            buckets: HashMap::new(),
            tol,
        }
    }

    fn cell(&self, p: [f64; 2]) -> (i64, i64) {
        let inv = 1.0 / self.tol;
        ((p[0] * inv).floor() as i64, (p[1] * inv).floor() as i64)
    }

    fn intern(&mut self, p: [f64; 2]) -> usize {
        let (cx, cy) = self.cell(p);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(ids) = self.buckets.get(&(cx + dx, cy + dy)) {
                    for &id in ids {
                        if pt_dist(self.coords[id], p) <= self.tol {
                            return id;
                        }
                    }
                }
            }
        }
        let id = self.coords.len();
        self.coords.push(p);
        self.buckets.entry((cx, cy)).or_default().push(id);
        id
    }
}

/// Ray hit distance `t > 0` from origin `orig` along unit direction `dir` against segment `a..b`.
fn ray_segment_hit(orig: [f64; 2], dir: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Option<f64> {
    let seg = pt_sub(b, a);
    let denom = pt_cross(dir, seg);
    let diff = pt_sub(a, orig);
    if denom.abs() > 1e-12 {
        let t = pt_cross(diff, seg) / denom;
        let u = pt_cross(diff, dir) / denom;
        if t > 1e-9 && (-1e-9..=1.0 + 1e-9).contains(&u) {
            return Some(t);
        }
        None
    } else {
        // Collinear ray & segment: return nearest positive endpoint distance if on ray.
        let perp = pt_cross(diff, dir).abs();
        if perp > 1e-8 {
            return None;
        }
        let ta = pt_dot(diff, dir);
        let tb = pt_dot(pt_sub(b, orig), dir);
        let mut best: Option<f64> = None;
        if ta > 1e-9 {
            best = Some(ta);
        }
        if tb > 1e-9 {
            best = Some(best.map_or(tb, |cur| cur.min(tb)));
        }
        best
    }
}

fn simplify_collinear_ring(ring: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut pts = ring.to_vec();
    dedup_contour_points(&mut pts, true);
    let mut changed = true;
    while changed && pts.len() >= 4 {
        changed = false;
        let n = pts.len();
        for i in 0..n {
            let a = pts[(i + n - 1) % n];
            let b = pts[i];
            let c = pts[(i + 1) % n];
            let ab = pt_sub(b, a);
            let bc = pt_sub(c, b);
            let l1 = ab[0].hypot(ab[1]);
            let l2 = bc[0].hypot(bc[1]);
            if l1 <= GEOM_EPS || l2 <= GEOM_EPS {
                pts.remove(i);
                changed = true;
                break;
            }
            let cross = pt_cross(ab, bc).abs() / (l1 * l2);
            let dot = pt_dot(ab, bc);
            if cross <= 1e-6 && dot > 0.0 {
                pts.remove(i);
                changed = true;
                break;
            }
        }
    }
    pts
}

/// Exact 2D boolean operation on two polygon sets (`subject`, `clip`), returning closed contours
/// with canonical `Fill::NonZero` winding (CW `area > 0` for solids, CCW `area < 0` for holes).
pub fn boolean_contours(
    subject: &[Vec<[f64; 2]>],
    clip: &[Vec<[f64; 2]>],
    mode: MergePathsMode,
) -> Vec<Vec<[f64; 2]>> {
    if mode == MergePathsMode::Merge {
        let mut merged = subject.to_vec();
        merged.extend_from_slice(clip);
        return merged;
    }

    let mut raw_segs: Vec<Seg2> = Vec::new();
    let push_contours = |contours: &[Vec<[f64; 2]>], segs: &mut Vec<Seg2>| {
        for ring in contours {
            let n = ring.len();
            if n < 3 {
                continue;
            }
            for i in 0..n {
                let a = ring[i];
                let b = ring[(i + 1) % n];
                if pt_dist(a, b) > GEOM_EPS {
                    segs.push(Seg2::new(a, b));
                }
            }
        }
    };
    push_contours(subject, &mut raw_segs);
    push_contours(clip, &mut raw_segs);
    if raw_segs.is_empty() {
        return Vec::new();
    }

    // 1. Find all pairwise segment intersections and split parameters.
    let seg_count = raw_segs.len();
    let mut splits: Vec<Vec<f64>> = vec![Vec::new(); seg_count];
    for i in 0..seg_count {
        for j in (i + 1)..seg_count {
            if raw_segs[i].bbox_overlaps(&raw_segs[j], 1e-6) {
                let (left, right) = splits.split_at_mut(j);
                collect_segment_splits(&raw_segs[i], &raw_segs[j], &mut left[i], &mut right[0]);
            }
        }
    }

    // 2. Build deduplicated undirected edge set over canonical vertices.
    let mut pool = VertexPool::new(1e-5);
    let mut unique_edges: Vec<(usize, usize)> = Vec::new();
    let mut seen_edges: HashMap<(usize, usize), ()> = HashMap::new();

    for (idx, seg) in raw_segs.iter().enumerate() {
        let mut ts = std::mem::take(&mut splits[idx]);
        ts.push(0.0);
        ts.push(1.0);
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|a, b| (*a - *b).abs() <= 1e-8);
        let d = pt_sub(seg.b, seg.a);
        for pair in ts.windows(2) {
            let p0 = [seg.a[0] + d[0] * pair[0], seg.a[1] + d[1] * pair[0]];
            let p1 = [seg.a[0] + d[0] * pair[1], seg.a[1] + d[1] * pair[1]];
            let u = pool.intern(p0);
            let v = pool.intern(p1);
            if u == v {
                continue;
            }
            let key = if u < v { (u, v) } else { (v, u) };
            if seen_edges.insert(key, ()).is_none() {
                unique_edges.push(key);
            }
        }
    }
    if unique_edges.is_empty() {
        return Vec::new();
    }

    // 3. Construct half-edges: half-edge 2*k is u->v, half-edge 2*k+1 is v->u.
    let num_verts = pool.coords.len();
    let num_he = unique_edges.len() * 2;
    let mut he_from = vec![0usize; num_he];
    let mut he_to = vec![0usize; num_he];
    let mut outgoing: Vec<Vec<(f64, usize)>> = vec![Vec::new(); num_verts];

    for (k, &(u, v)) in unique_edges.iter().enumerate() {
        let e_uv = 2 * k;
        let e_vu = 2 * k + 1;
        he_from[e_uv] = u;
        he_to[e_uv] = v;
        he_from[e_vu] = v;
        he_to[e_vu] = u;
        let pu = pool.coords[u];
        let pv = pool.coords[v];
        let ang_uv = (pv[1] - pu[1]).atan2(pv[0] - pu[0]);
        let ang_vu = (pu[1] - pv[1]).atan2(pu[0] - pv[0]);
        outgoing[u].push((ang_uv, e_uv));
        outgoing[v].push((ang_vu, e_vu));
    }

    for list in &mut outgoing {
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
    }

    // Map each half-edge to its position in its origin vertex's sorted outgoing list.
    let mut pos_in_out = vec![0usize; num_he];
    for list in &outgoing {
        for (pos, &(_, he)) in list.iter().enumerate() {
            pos_in_out[he] = pos;
        }
    }

    // Link next(e): at v = he_to[e], find twin(e) = e ^ 1, take previous outgoing half-edge.
    let mut he_next = vec![0usize; num_he];
    for e in 0..num_he {
        let v = he_to[e];
        let twin = e ^ 1;
        let list = &outgoing[v];
        let pos = pos_in_out[twin];
        let prev_pos = if pos == 0 { list.len() - 1 } else { pos - 1 };
        he_next[e] = list[prev_pos].1;
    }

    // 4. Trace all elementary face cycles.
    let mut he_face = vec![usize::MAX; num_he];
    let mut face_cycles: Vec<Vec<usize>> = Vec::new();
    for start in 0..num_he {
        if he_face[start] != usize::MAX {
            continue;
        }
        let face_id = face_cycles.len();
        let mut cycle = Vec::new();
        let mut cur = start;
        while he_face[cur] == usize::MAX {
            he_face[cur] = face_id;
            cycle.push(cur);
            cur = he_next[cur];
        }
        face_cycles.push(cycle);
    }

    // Precompute arrangement segment endpoints for exact inward-ray probing.
    let arr_segs: Vec<([f64; 2], [f64; 2])> = unique_edges
        .iter()
        .map(|&(u, v)| (pool.coords[u], pool.coords[v]))
        .collect();

    // 5. Classify every face cycle using an exact interior probe point along its longest edge's
    //    inward normal (guaranteed strictly inside the elementary region adjacent to that cycle).
    let mut face_keep = vec![false; face_cycles.len()];
    for (face_id, cycle) in face_cycles.iter().enumerate() {
        // Pick the longest non-dangling edge of the cycle (ignore filament edges where both
        // sides belong to the same face).
        let mut best_edge: Option<(usize, f64)> = None;
        for &e in cycle {
            if he_face[e ^ 1] == face_id {
                continue;
            }
            let len = pt_dist(pool.coords[he_from[e]], pool.coords[he_to[e]]);
            if best_edge.is_none_or(|(_, bl)| len > bl) {
                best_edge = Some((e, len));
            }
        }
        let Some((probe_he, edge_len)) = best_edge else {
            continue;
        };
        if edge_len <= GEOM_EPS {
            continue;
        }
        let pa = pool.coords[he_from[probe_he]];
        let pb = pool.coords[he_to[probe_he]];
        let mid = [0.5 * (pa[0] + pb[0]), 0.5 * (pa[1] + pb[1])];
        let dir = pt_sub(pb, pa);
        // Right-hand (inward for CW Y-down face) unit normal: (-dy/L, dx/L).
        let n_in = [-dir[1] / edge_len, dir[0] / edge_len];
        let probe_undir = probe_he / 2;

        let mut min_t = f64::INFINITY;
        for (seg_idx, &(sa, sb)) in arr_segs.iter().enumerate() {
            if seg_idx == probe_undir {
                continue;
            }
            if let Some(t) = ray_segment_hit(mid, n_in, sa, sb)
                && t < min_t
            {
                min_t = t;
            }
        }

        let (in_a, in_b) = if !min_t.is_finite() {
            // Unbounded exterior face.
            (false, false)
        } else {
            let probe = [
                mid[0] + n_in[0] * (0.5 * min_t),
                mid[1] + n_in[1] * (0.5 * min_t),
            ];
            (
                point_in_contours_nonzero(subject, probe),
                point_in_contours_nonzero(clip, probe),
            )
        };

        face_keep[face_id] = match mode {
            MergePathsMode::Merge => in_a || in_b,
            MergePathsMode::Add => in_a || in_b,
            MergePathsMode::Subtract => in_a && !in_b,
            MergePathsMode::Intersect => in_a && in_b,
            MergePathsMode::Exclude => in_a ^ in_b,
        };
    }

    // 6. Extract boundary half-edges where keep(face(e)) && !keep(face(twin(e))).
    let mut is_boundary = vec![false; num_he];
    for e in 0..num_he {
        let f_in = he_face[e];
        let f_out = he_face[e ^ 1];
        if face_keep[f_in] && !face_keep[f_out] {
            is_boundary[e] = true;
        }
    }

    // 7. Stitch boundary half-edges into closed contours.
    // At any vertex with multiple outgoing boundary half-edges, walk backward from twin(e) in
    // outgoing[v] to pick the tightest turn that stays around kept faces (preventing pinch crossings).
    let mut visited = vec![false; num_he];
    let mut result = Vec::new();
    for start in 0..num_he {
        if !is_boundary[start] || visited[start] {
            continue;
        }
        let mut ring = Vec::new();
        let mut cur = start;
        let mut guard = 0usize;
        while !visited[cur] && guard <= num_he {
            guard += 1;
            visited[cur] = true;
            ring.push(pool.coords[he_from[cur]]);
            let v = he_to[cur];
            let twin = cur ^ 1;
            let list = &outgoing[v];
            let start_pos = pos_in_out[twin];
            let mut chosen = None;
            for step in 1..=list.len() {
                let idx = (start_pos + list.len() - step) % list.len();
                let cand = list[idx].1;
                if is_boundary[cand] && !visited[cand] {
                    chosen = Some(cand);
                    break;
                }
                if cand == start {
                    chosen = Some(start);
                    break;
                }
            }
            match chosen {
                Some(next_he) if next_he != start => cur = next_he,
                _ => break,
            }
        }
        let simplified = simplify_collinear_ring(&ring);
        if simplified.len() >= 3 && contour_signed_area(&simplified).abs() > 1e-4 {
            result.push(simplified);
        }
    }

    result
}

/// Apply boolean Merge Paths directly to two `PathVerb` paths (`subject` and `clip`).
pub fn merge_paths(subject: &[PathVerb], clip: &[PathVerb], mode: MergePathsMode) -> Vec<PathVerb> {
    if mode == MergePathsMode::Merge {
        let mut out = subject.to_vec();
        out.extend_from_slice(clip);
        return out;
    }
    let subj_rings: Vec<Vec<[f64; 2]>> = path_verbs_to_contours(subject, DEFAULT_FLATNESS)
        .into_iter()
        .filter(|c| c.closed && c.points.len() >= 3)
        .map(|c| c.points)
        .collect();
    let clip_rings: Vec<Vec<[f64; 2]>> = path_verbs_to_contours(clip, DEFAULT_FLATNESS)
        .into_iter()
        .filter(|c| c.closed && c.points.len() >= 3)
        .map(|c| c.points)
        .collect();

    let result_rings = boolean_contours(&subj_rings, &clip_rings, mode);
    let contours: Vec<Contour> = result_rings
        .into_iter()
        .map(|points| Contour {
            points,
            closed: true,
        })
        .collect();
    contours_to_path_verbs(&contours)
}

/// Apply a `MergePathsModifier` across all paths in all current instances.
pub fn apply_merge_paths(
    instances: &[ShapeOpInstance],
    modifier: &MergePathsModifier,
) -> Vec<ShapeOpInstance> {
    if !modifier.enabled || instances.is_empty() {
        return instances.to_vec();
    }
    let opacity = instances.first().map_or(1.0, |i| i.opacity);
    let operands: Vec<&Vec<PathVerb>> = instances
        .iter()
        .flat_map(|inst| inst.paths.iter())
        .collect();
    if operands.is_empty() {
        return Vec::new();
    }
    if modifier.mode == MergePathsMode::Merge {
        let mut combined = Vec::new();
        for op in operands {
            combined.extend_from_slice(op);
        }
        return vec![ShapeOpInstance {
            paths: vec![combined],
            opacity,
        }];
    }

    let mut acc = operands[0].clone();
    if operands.len() == 1 {
        acc = merge_paths(&acc, &[], modifier.mode);
    } else {
        for op in &operands[1..] {
            acc = merge_paths(&acc, op, modifier.mode);
        }
    }
    if acc.is_empty() {
        Vec::new()
    } else {
        vec![ShapeOpInstance {
            paths: vec![acc],
            opacity,
        }]
    }
}

// ============================================================================
// Stackable Operator Pipeline
// ============================================================================

/// Evaluate an ordered stack of procedural shape operators on one or more base paths.
///
/// Operators execute strictly in user-defined order:
/// - Per-path geometric modifiers (`WigglePaths`, `ZigZag`, `RoundCorners`, `OffsetPaths`)
///   transform every path of every current instance.
/// - `Repeater` duplicates all current instances with cumulative per-copy transforms and
///   interpolated opacity in `Above` or `Below` draw order.
/// - `MergePaths` merges/clips all current operand paths according to its boolean mode.
pub fn evaluate_shape_modifiers(
    base_paths: &[Vec<PathVerb>],
    modifiers: &[ShapeModifier],
    pivot: [f64; 2],
    time_seconds: f64,
) -> Vec<ShapeOpInstance> {
    let mut instances = vec![ShapeOpInstance {
        paths: base_paths.to_vec(),
        opacity: 1.0,
    }];

    for modifier in modifiers {
        if !modifier.is_enabled() {
            continue;
        }
        match modifier {
            ShapeModifier::Repeater(rep) => {
                instances = apply_repeater(&instances, rep, pivot);
            }
            ShapeModifier::WigglePaths(wig) => {
                for inst in &mut instances {
                    inst.paths = inst
                        .paths
                        .iter()
                        .map(|p| apply_wiggle_paths(p, wig, time_seconds))
                        .collect();
                }
            }
            ShapeModifier::ZigZag(zz) => {
                for inst in &mut instances {
                    inst.paths = inst.paths.iter().map(|p| apply_zig_zag(p, zz)).collect();
                }
            }
            ShapeModifier::RoundCorners(rc) => {
                for inst in &mut instances {
                    inst.paths = inst
                        .paths
                        .iter()
                        .map(|p| apply_round_corners(p, rc))
                        .collect();
                }
            }
            ShapeModifier::OffsetPaths(op) => {
                for inst in &mut instances {
                    inst.paths = inst
                        .paths
                        .iter()
                        .map(|p| apply_offset_paths(p, op))
                        .collect();
                }
            }
            ShapeModifier::MergePaths(mp) => {
                instances = apply_merge_paths(&instances, mp);
            }
        }
    }

    instances
}
