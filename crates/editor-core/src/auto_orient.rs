use crate::keyframes::{
    Bezier, Easing, EasingConfig, ItemKeyframes, TemporalHandle, UnifiedKeyframe, apply_easing,
    apply_easing_config, cubic_bezier, interpolate,
};
use crate::transforms::ResolvedTransform;
pub use editor_types::layer::AutoOrientMode;
use editor_types::property::PropertyId;

const TANGENT_EPS: f64 = 1e-9;
const DEFAULT_INFLUENCE: f64 = 100.0 / 3.0;
const SPATIAL_LUT_SEGMENTS: usize = 64;

const GL5_NODES: [f64; 5] = [
    -0.906_179_845_938_664,
    -0.538_469_310_105_683_1,
    0.0,
    0.538_469_310_105_683_1,
    0.906_179_845_938_664,
];
const GL5_WEIGHTS: [f64; 5] = [
    0.236_926_885_056_189_1,
    0.478_628_670_499_366_5,
    0.568_888_888_888_888_9,
    0.478_628_670_499_366_5,
    0.236_926_885_056_189_1,
];

/// Exact analytical first derivative `B'(u)` of a 2D cubic Bézier curve at `u in [0, 1]`.
pub fn cubic_bezier_derivative(
    p0: [f64; 2],
    c1: [f64; 2],
    c2: [f64; 2],
    p3: [f64; 2],
    u: f64,
) -> [f64; 2] {
    let u = u.clamp(0.0, 1.0);
    let inv = 1.0 - u;
    let w0 = 3.0 * inv * inv;
    let w1 = 6.0 * inv * u;
    let w2 = 3.0 * u * u;
    [
        w0 * (c1[0] - p0[0]) + w1 * (c2[0] - c1[0]) + w2 * (p3[0] - c2[0]),
        w0 * (c1[1] - p0[1]) + w1 * (c2[1] - c1[1]) + w2 * (p3[1] - c2[1]),
    ]
}

/// Exact analytical second derivative `B''(u)` of a 2D cubic Bézier curve at `u in [0, 1]`.
fn cubic_bezier_second_derivative(
    p0: [f64; 2],
    c1: [f64; 2],
    c2: [f64; 2],
    p3: [f64; 2],
    u: f64,
) -> [f64; 2] {
    let u = u.clamp(0.0, 1.0);
    let inv = 1.0 - u;
    [
        6.0 * inv * (c2[0] - 2.0 * c1[0] + p0[0]) + 6.0 * u * (p3[0] - 2.0 * c2[0] + c1[0]),
        6.0 * inv * (c2[1] - 2.0 * c1[1] + p0[1]) + 6.0 * u * (p3[1] - 2.0 * c2[1] + c1[1]),
    ]
}

/// Unit tangent vector along a 2D cubic Bézier at `u in [0, 1]`, handling zero-velocity
/// endpoints and cusps via L'Hôpital second-derivative / micro-offset evaluation.
pub fn cubic_bezier_unit_tangent(
    p0: [f64; 2],
    c1: [f64; 2],
    c2: [f64; 2],
    p3: [f64; 2],
    u: f64,
) -> Option<[f64; 2]> {
    let u = u.clamp(0.0, 1.0);
    let d1 = cubic_bezier_derivative(p0, c1, c2, p3, u);
    let len1 = d1[0].hypot(d1[1]);
    if len1 > TANGENT_EPS {
        return Some([d1[0] / len1, d1[1] / len1]);
    }
    // Zero-velocity handle (e.g. c1 == p0 at u == 0 or c2 == p3 at u == 1):
    // use oriented second derivative, then micro-step look-ahead/behind.
    let d2 = cubic_bezier_second_derivative(p0, c1, c2, p3, u);
    let sign = if u >= 1.0 - 1e-9 { -1.0 } else { 1.0 };
    let d2_oriented = [d2[0] * sign, d2[1] * sign];
    let len2 = d2_oriented[0].hypot(d2_oriented[1]);
    if len2 > TANGENT_EPS {
        return Some([d2_oriented[0] / len2, d2_oriented[1] / len2]);
    }
    for delta in [1e-5, 1e-4, 1e-3, 1e-2] {
        for cand_u in [(u + delta).min(1.0), (u - delta).max(0.0)] {
            let d = cubic_bezier_derivative(p0, c1, c2, p3, cand_u);
            let l = d[0].hypot(d[1]);
            if l > TANGENT_EPS {
                return Some([d[0] / l, d[1] / l]);
            }
        }
    }
    let chord = [p3[0] - p0[0], p3[1] - p0[1]];
    let clen = chord[0].hypot(chord[1]);
    if clen > TANGENT_EPS {
        Some([chord[0] / clen, chord[1] / clen])
    } else {
        None
    }
}

/// Convert a 2D tangent vector `(dx, dy)` to orientation angle in degrees (`atan2(dy, dx)`).
pub fn tangent_to_degrees(tangent: [f64; 2]) -> Option<f64> {
    let len = tangent[0].hypot(tangent[1]);
    if !len.is_finite() || len <= TANGENT_EPS {
        return None;
    }
    Some(tangent[1].atan2(tangent[0]).to_degrees())
}

/// Shortest signed angular difference `(a - b)` wrapped to `[-180, 180]` degrees.
pub fn angle_diff_degrees(a: f64, b: f64) -> f64 {
    let mut d = (a - b) % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    d
}

struct SpatialCurve {
    p0: [f64; 2],
    c1: [f64; 2],
    c2: [f64; 2],
    p3: [f64; 2],
    cum_s: [f64; SPATIAL_LUT_SEGMENTS + 1],
}

impl SpatialCurve {
    fn new(p0: [f64; 2], c1: [f64; 2], c2: [f64; 2], p3: [f64; 2]) -> Self {
        let mut s = Self {
            p0,
            c1,
            c2,
            p3,
            cum_s: [0.0; SPATIAL_LUT_SEGMENTS + 1],
        };
        let mut total = 0.0;
        let inv_n = 1.0 / SPATIAL_LUT_SEGMENTS as f64;
        for i in 0..SPATIAL_LUT_SEGMENTS {
            let a = i as f64 * inv_n;
            let b = (i + 1) as f64 * inv_n;
            total += s.segment_arc_length(a, b);
            s.cum_s[i + 1] = total;
        }
        s
    }

    fn total_length(&self) -> f64 {
        self.cum_s[SPATIAL_LUT_SEGMENTS]
    }

    fn speed(&self, u: f64) -> f64 {
        let d = cubic_bezier_derivative(self.p0, self.c1, self.c2, self.p3, u);
        d[0].hypot(d[1])
    }

    fn segment_arc_length(&self, a: f64, b: f64) -> f64 {
        let half = 0.5 * (b - a);
        let mid = 0.5 * (a + b);
        let mut sum = 0.0;
        for k in 0..5 {
            sum += GL5_WEIGHTS[k] * self.speed(mid + half * GL5_NODES[k]);
        }
        half * sum
    }

    fn parameter_at_arc_fraction(&self, p: f64) -> f64 {
        let total = self.total_length();
        if total <= f64::EPSILON || p <= 0.0 {
            return 0.0;
        }
        if p >= 1.0 {
            return 1.0;
        }
        let target = p * total;
        let mut lo_i = 0usize;
        let mut hi_i = SPATIAL_LUT_SEGMENTS;
        while lo_i + 1 < hi_i {
            let mid = (lo_i + hi_i) / 2;
            if self.cum_s[mid] <= target {
                lo_i = mid;
            } else {
                hi_i = mid;
            }
        }
        let inv_n = 1.0 / SPATIAL_LUT_SEGMENTS as f64;
        let seg_start = lo_i as f64 * inv_n;
        let mut lo = seg_start;
        let mut hi = (lo_i + 1) as f64 * inv_n;
        let s0 = self.cum_s[lo_i];
        let seg_len = self.cum_s[lo_i + 1] - s0;
        if seg_len <= f64::EPSILON {
            return lo;
        }
        let local_target = target - s0;
        let mut u = lo + (local_target / seg_len) * (hi - lo);
        for _ in 0..20 {
            let s = self.segment_arc_length(seg_start, u);
            let err = s - local_target;
            if err.abs() <= 1e-12 * total.max(1.0) {
                break;
            }
            if err < 0.0 {
                lo = u;
            } else {
                hi = u;
            }
            if hi - lo < 1e-13 {
                u = 0.5 * (lo + hi);
                break;
            }
            let spd = self.speed(u);
            u = if spd >= 1e-6 {
                let next = u - err / spd;
                if next > lo && next < hi {
                    next
                } else {
                    0.5 * (lo + hi)
                }
            } else {
                0.5 * (lo + hi)
            };
        }
        u
    }
}

fn eval_timing(progress: f64, easing: Easing, config: Option<&EasingConfig>) -> f64 {
    match config {
        Some(c) => apply_easing_config(progress, c),
        None => apply_easing(progress, easing),
    }
}

fn eval_temporal_timing(
    prev: &UnifiedKeyframe,
    next: &UnifiedKeyframe,
    progress: f64,
    fps: f64,
    distance: f64,
) -> f64 {
    let fallback = || eval_timing(progress, prev.easing, prev.config.as_ref());
    if prev.ease_out.is_none() && next.ease_in.is_none() {
        return fallback();
    }
    let duration = (next.frame - prev.frame) / 1f64.max(fps);
    if duration <= 0.0 || distance <= f64::EPSILON {
        return fallback();
    }
    let average = distance / duration;
    let handle = |h: Option<TemporalHandle>| {
        let influence = (h
            .and_then(|h| h.influence)
            .unwrap_or(DEFAULT_INFLUENCE)
            .clamp(0.0, 100.0))
            / 100.0;
        let speed = 0f64.max(h.and_then(|h| h.speed).unwrap_or(average));
        (influence, speed)
    };
    let (out_influence, out_speed) = handle(prev.ease_out);
    let (in_influence, in_speed) = handle(next.ease_in);
    cubic_bezier(
        progress,
        Bezier {
            x1: out_influence,
            y1: out_influence * (out_speed / average),
            x2: 1.0 - in_influence,
            y2: 1.0 - in_influence * (in_speed / average),
        },
    )
}

fn segment_tangent_at(
    prev: &UnifiedKeyframe,
    next: &UnifiedKeyframe,
    progress: f64,
    fps: f64,
) -> Option<[f64; 2]> {
    let pv = prev.value.as_vec2()?;
    let nv = next.value.as_vec2()?;
    if prev.easing == Easing::Hold {
        return None;
    }
    let out = prev.spatial.and_then(|s| s.out_tangent).unwrap_or([0.0; 2]);
    let inn = next.spatial.and_then(|s| s.in_tangent).unwrap_or([0.0; 2]);
    if out == [0.0, 0.0] && inn == [0.0, 0.0] {
        let dx = nv[0] - pv[0];
        let dy = nv[1] - pv[1];
        let len = dx.hypot(dy);
        return if len > TANGENT_EPS {
            Some([dx / len, dy / len])
        } else {
            None
        };
    }
    let c1 = [pv[0] + out[0], pv[1] + out[1]];
    let c2 = [nv[0] + inn[0], nv[1] + inn[1]];
    let curve = SpatialCurve::new(pv, c1, c2, nv);
    if curve.total_length() <= TANGENT_EPS {
        return None;
    }
    let p = eval_temporal_timing(
        prev,
        next,
        progress.clamp(0.0, 1.0),
        fps,
        curve.total_length(),
    );
    let u = curve.parameter_at_arc_fraction(p);
    cubic_bezier_unit_tangent(pv, c1, c2, nv, u)
}

/// Evaluate analytical Auto-Orient tangent angle in degrees along a `PropertyId::Position`
/// keyframe lane at `frame`.
///
/// Handles zero-velocity stops, Hold segments, and out-of-range frames by preserving the
/// last valid tangent (scanning backward first, then forward).
pub fn evaluate_position_lane_tangent_degrees(
    keyframes: &[UnifiedKeyframe],
    frame: f64,
    fps: f64,
) -> Option<f64> {
    if keyframes.len() < 2 {
        return None;
    }
    let seg_count = keyframes.len() - 1;

    // Locate the active segment index.
    let active_seg = if frame <= keyframes[0].frame {
        0
    } else if frame >= keyframes[seg_count].frame {
        seg_count - 1
    } else {
        let mut found = seg_count - 1;
        for i in 0..seg_count {
            if keyframes[i].frame <= frame && keyframes[i + 1].frame > frame {
                found = i;
                break;
            }
        }
        found
    };

    let prev = &keyframes[active_seg];
    let next = &keyframes[active_seg + 1];
    let range = next.frame - prev.frame;
    if range > 0.0 {
        let progress = ((frame - prev.frame) / range).clamp(0.0, 1.0);
        if let Some(t) = segment_tangent_at(prev, next, progress, fps) {
            return tangent_to_degrees(t);
        }
    }

    // Current segment is stationary or Hold: preserve last valid tangent from earlier segments.
    for i in (0..active_seg).rev() {
        if let Some(t) = segment_tangent_at(&keyframes[i], &keyframes[i + 1], 1.0, fps) {
            return tangent_to_degrees(t);
        }
    }
    // Otherwise look ahead to the next moving segment.
    for i in (active_seg + 1)..seg_count {
        if let Some(t) = segment_tangent_at(&keyframes[i], &keyframes[i + 1], 0.0, fps) {
            return tangent_to_degrees(t);
        }
    }
    None
}

// ============================================================================
// Catmull-Rom Spline Trajectories (analytical position & tangent)
// ============================================================================

/// Catmull-Rom spatial spline trajectory parameterized by `t in [0, num_segments]`.
#[derive(Clone, Debug, PartialEq)]
pub struct CatmullRomPath {
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
    /// Parameterization exponent: `0.0` = uniform, `0.5` = centripetal (default), `1.0` = chordal.
    pub alpha: f64,
}

impl CatmullRomPath {
    pub fn new(points: Vec<[f64; 2]>, closed: bool) -> Self {
        Self {
            points,
            closed,
            alpha: 0.5,
        }
    }

    pub fn segment_count(&self) -> usize {
        if self.points.len() < 2 {
            0
        } else if self.closed {
            self.points.len()
        } else {
            self.points.len() - 1
        }
    }

    fn control_quad(&self, seg: usize) -> Option<[[f64; 2]; 4]> {
        let n = self.points.len();
        if n < 2 || seg >= self.segment_count() {
            return None;
        }
        let p1 = self.points[seg];
        let p2 = self.points[(seg + 1) % n];
        let p0 = if self.closed {
            self.points[(seg + n - 1) % n]
        } else if seg == 0 {
            [2.0 * p1[0] - p2[0], 2.0 * p1[1] - p2[1]]
        } else {
            self.points[seg - 1]
        };
        let p3 = if self.closed {
            self.points[(seg + 2) % n]
        } else if seg + 2 < n {
            self.points[seg + 2]
        } else {
            [2.0 * p2[0] - p1[0], 2.0 * p2[1] - p1[1]]
        };
        Some([p0, p1, p2, p3])
    }

    fn evaluate_segment(
        p0: [f64; 2],
        p1: [f64; 2],
        p2: [f64; 2],
        p3: [f64; 2],
        local_u: f64,
        alpha: f64,
    ) -> ([f64; 2], [f64; 2]) {
        let knot_step = |a: [f64; 2], b: [f64; 2]| {
            let d = (b[0] - a[0]).hypot(b[1] - a[1]);
            if d <= 1e-12 || alpha <= 0.0 {
                1.0
            } else {
                d.powf(alpha)
            }
        };
        let t0 = 0.0;
        let t1 = t0 + knot_step(p0, p1);
        let t2 = t1 + knot_step(p1, p2);
        let t3 = t2 + knot_step(p2, p3);
        let t = t1 + local_u.clamp(0.0, 1.0) * (t2 - t1);

        // Barry & Goldman pyramidal evaluation + exact product-rule analytical derivative dC/dt.
        let blend = |a: [f64; 2], da: [f64; 2], b: [f64; 2], db: [f64; 2], ta: f64, tb: f64| {
            let span = (tb - ta).max(1e-12);
            let w0 = (tb - t) / span;
            let w1 = (t - ta) / span;
            let dw0 = -1.0 / span;
            let dw1 = 1.0 / span;
            let val = [w0 * a[0] + w1 * b[0], w0 * a[1] + w1 * b[1]];
            let dval = [
                dw0 * a[0] + w0 * da[0] + dw1 * b[0] + w1 * db[0],
                dw0 * a[1] + w0 * da[1] + dw1 * b[1] + w1 * db[1],
            ];
            (val, dval)
        };

        let zero = [0.0, 0.0];
        let (a1, da1) = blend(p0, zero, p1, zero, t0, t1);
        let (a2, da2) = blend(p1, zero, p2, zero, t1, t2);
        let (a3, da3) = blend(p2, zero, p3, zero, t2, t3);

        let (b1, db1) = blend(a1, da1, a2, da2, t0, t2);
        let (b2, db2) = blend(a2, da2, a3, da3, t1, t3);

        let (c, dc) = blend(b1, db1, b2, db2, t1, t2);
        let dt_du = t2 - t1;
        (c, [dc[0] * dt_du, dc[1] * dt_du])
    }

    /// Evaluate position and analytical derivative `(pos, dpos/du)` at normalized path parameter `u in [0, 1]`.
    pub fn evaluate(&self, u: f64) -> Option<([f64; 2], [f64; 2])> {
        let segs = self.segment_count();
        if segs == 0 {
            return None;
        }
        let scaled = u.clamp(0.0, 1.0) * segs as f64;
        let seg = (scaled.floor() as usize).min(segs - 1);
        let local_u = (scaled - seg as f64).clamp(0.0, 1.0);
        let [p0, p1, p2, p3] = self.control_quad(seg)?;
        Some(Self::evaluate_segment(p0, p1, p2, p3, local_u, self.alpha))
    }

    /// Analytical tangent angle in degrees at normalized path parameter `u in [0, 1]`.
    pub fn tangent_angle_degrees(&self, u: f64) -> Option<f64> {
        let (_, d) = self.evaluate(u)?;
        if d[0].hypot(d[1]) > TANGENT_EPS {
            return tangent_to_degrees(d);
        }
        for delta in [1e-4, 1e-3, 1e-2] {
            for cand in [(u - delta).max(0.0), (u + delta).min(1.0)] {
                if let Some((_, dc)) = self.evaluate(cand)
                    && let Some(ang) = tangent_to_degrees(dc)
                {
                    return Some(ang);
                }
            }
        }
        None
    }
}

// ============================================================================
// Separated X / Y scalar lanes & ItemKeyframes integration
// ============================================================================

fn evaluate_separated_xy_tangent_degrees(
    x_lane: &[UnifiedKeyframe],
    y_lane: &[UnifiedKeyframe],
    frame: f64,
) -> Option<f64> {
    if x_lane.is_empty() && y_lane.is_empty() {
        return None;
    }
    let sample =
        |f: f64| -> [f64; 2] { [interpolate(x_lane, f, 0.0), interpolate(y_lane, f, 0.0)] };
    let h = 1e-4;
    let p_prev = sample(frame - h);
    let p_next = sample(frame + h);
    let dx = p_next[0] - p_prev[0];
    let dy = p_next[1] - p_prev[1];
    if dx.hypot(dy) > TANGENT_EPS {
        return tangent_to_degrees([dx, dy]);
    }

    // Zero velocity at `frame`: look backward, then forward across keyframe boundaries.
    let mut times: Vec<f64> = x_lane
        .iter()
        .chain(y_lane.iter())
        .map(|k| k.frame)
        .collect();
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
    if times.len() < 2 {
        return None;
    }

    // Backward scan for last valid moving interval.
    for pair in times.windows(2).rev() {
        let (t0, t1) = (pair[0], pair[1]);
        if t0 > frame {
            continue;
        }
        let probe = frame.min(t1) - (t1 - t0).min(1e-3) * 0.5;
        let a = sample((probe - h).max(t0));
        let b = sample((probe + h).min(t1));
        if let Some(ang) = tangent_to_degrees([b[0] - a[0], b[1] - a[1]]) {
            return Some(ang);
        }
    }
    // Forward scan for first valid moving interval.
    for pair in times.windows(2) {
        let (t0, t1) = (pair[0], pair[1]);
        if t1 < frame {
            continue;
        }
        let probe = frame.max(t0) + (t1 - t0).min(1e-3) * 0.5;
        let a = sample((probe - h).max(t0));
        let b = sample((probe + h).min(t1));
        if let Some(ang) = tangent_to_degrees([b[0] - a[0], b[1] - a[1]]) {
            return Some(ang);
        }
    }
    None
}

/// Evaluate Auto-Orient tangent rotation angle (degrees) for an item's keyframes at `relative_frame`.
pub fn auto_orient_rotation_degrees(
    keyframes: &ItemKeyframes,
    relative_frame: f64,
    fps: f64,
) -> Option<f64> {
    let pos_lane = keyframes.lane(&PropertyId::Position);
    if pos_lane.len() >= 2 {
        return evaluate_position_lane_tangent_degrees(pos_lane, relative_frame, fps);
    }
    let x_lane = keyframes.lane(&PropertyId::X);
    let y_lane = keyframes.lane(&PropertyId::Y);
    if x_lane.len() >= 2 || y_lane.len() >= 2 {
        return evaluate_separated_xy_tangent_degrees(x_lane, y_lane, relative_frame);
    }
    None
}

/// Apply Auto-Orient Along Path rotation offset onto a resolved transform.
pub fn apply_auto_orient(
    mut transform: ResolvedTransform,
    keyframes: Option<&ItemKeyframes>,
    relative_frame: f64,
    fps: f64,
    mode: AutoOrientMode,
) -> ResolvedTransform {
    if mode == AutoOrientMode::AlongPath
        && let Some(k) = keyframes
        && let Some(angle_deg) = auto_orient_rotation_degrees(k, relative_frame, fps)
    {
        transform.rotation += angle_deg;
    }
    transform
}

/// Compute ZYX Euler orientation angles `[rx_deg, ry_deg, rz_deg]` in AE world space
/// (`+X` right, `+Y` down, `+Z` into screen) so a 3D layer at `layer_pos` faces `target_pos`
/// (its local `-Z` front face normal points toward `target_pos`, with local `-Y` aligned to world up).
pub fn auto_orient_towards_target_euler_deg(
    layer_pos: [f64; 3],
    target_pos: [f64; 3],
) -> Option<[f64; 3]> {
    let from = glam::Vec3::new(
        layer_pos[0] as f32,
        layer_pos[1] as f32,
        layer_pos[2] as f32,
    );
    let to = glam::Vec3::new(
        target_pos[0] as f32,
        target_pos[1] as f32,
        target_pos[2] as f32,
    );
    let away = from - to;
    if away.length_squared() <= 1e-10 {
        return None;
    }
    let forward = away.normalize();
    let world_up = glam::Vec3::NEG_Y;
    let mut local_x = forward.cross(world_up);
    if local_x.length_squared() <= 1e-10 {
        let alt_up = if forward.y.abs() > 0.9 {
            glam::Vec3::Z
        } else {
            glam::Vec3::NEG_Y
        };
        local_x = forward.cross(alt_up);
        if local_x.length_squared() <= 1e-10 {
            return None;
        }
    }
    let local_x = local_x.normalize();
    let true_up = local_x.cross(forward).normalize();
    let local_y = -true_up;
    let basis = glam::Mat3::from_cols(local_x, local_y, forward);
    let quat = glam::Quat::from_mat3(&basis);
    let (rz, ry, rx) = quat.to_euler(glam::EulerRot::ZYX);
    Some([
        f64::from(rx.to_degrees()),
        f64::from(ry.to_degrees()),
        f64::from(rz.to_degrees()),
    ])
}

/// Apply 3D Auto-Orient (`TowardsCamera` / `TowardsPointOfInterest`) onto base ZYX orientation degrees.
pub fn apply_auto_orient_3d(
    base_orientation_deg: [f64; 3],
    layer_pos: [f64; 3],
    target_pos: Option<[f64; 3]>,
    mode: AutoOrientMode,
) -> [f64; 3] {
    if !matches!(
        mode,
        AutoOrientMode::TowardsCamera | AutoOrientMode::TowardsPointOfInterest
    ) {
        return base_orientation_deg;
    }
    let Some(target) = target_pos else {
        return base_orientation_deg;
    };
    let Some(auto_deg) = auto_orient_towards_target_euler_deg(layer_pos, target) else {
        return base_orientation_deg;
    };
    let auto_q = glam::Quat::from_euler(
        glam::EulerRot::ZYX,
        (auto_deg[2] as f32).to_radians(),
        (auto_deg[1] as f32).to_radians(),
        (auto_deg[0] as f32).to_radians(),
    );
    let base_q = glam::Quat::from_euler(
        glam::EulerRot::ZYX,
        (base_orientation_deg[2] as f32).to_radians(),
        (base_orientation_deg[1] as f32).to_radians(),
        (base_orientation_deg[0] as f32).to_radians(),
    );
    let combined = (auto_q * base_q).normalize();
    let (rz, ry, rx) = combined.to_euler(glam::EulerRot::ZYX);
    [
        f64::from(rx.to_degrees()),
        f64::from(ry.to_degrees()),
        f64::from(rz.to_degrees()),
    ]
}

#[cfg(test)]
mod auto_orient_3d_tests {
    use super::*;

    #[test]
    fn gpu_03_auto_orient_towards_camera_and_poi_faces_target() {
        // Layer at origin, target on +X axis -> should yaw to face +X.
        let deg = auto_orient_towards_target_euler_deg([0.0, 0.0, 0.0], [100.0, 0.0, 0.0])
            .expect("non-degenerate target");
        let q = glam::Quat::from_euler(
            glam::EulerRot::ZYX,
            (deg[2] as f32).to_radians(),
            (deg[1] as f32).to_radians(),
            (deg[0] as f32).to_radians(),
        );
        // Layer local front face is -Z; rotating -Z by auto_q must align with +X (towards target).
        let front = (q * glam::Vec3::NEG_Z).normalize();
        assert!(
            front.dot(glam::Vec3::X) > 0.99,
            "layer front {front:?} must point toward +X target"
        );
        let unchanged = apply_auto_orient_3d(
            [15.0, 20.0, 5.0],
            [0.0, 0.0, 0.0],
            Some([100.0, 0.0, 0.0]),
            AutoOrientMode::Off,
        );
        assert_eq!(unchanged, [15.0, 20.0, 5.0]);
        let oriented = apply_auto_orient_3d(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            Some([0.0, 100.0, -100.0]),
            AutoOrientMode::TowardsPointOfInterest,
        );
        assert!(
            oriented[0].abs() > 10.0,
            "pitch should orient toward elevated target: {oriented:?}"
        );
    }
}
