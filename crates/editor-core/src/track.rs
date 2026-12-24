//! Pure tracking data model, 2D similarity / stabilization solvers, planar homography
//! helpers, and Bézier mask-path warping for 2D Point, 4-Corner Planar, and Mask tracking.

use crate::pin::CornerPin;
use editor_types::layer::PathVertex;
use serde::{Deserialize, Serialize};

pub const IDENTITY_HOMOGRAPHY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

pub const CORNER_PIN_TOP_LEFT_CONTROL: &str = "cornerPin.topLeft";
pub const CORNER_PIN_TOP_RIGHT_CONTROL: &str = "cornerPin.topRight";
pub const CORNER_PIN_BOTTOM_RIGHT_CONTROL: &str = "cornerPin.bottomRight";
pub const CORNER_PIN_BOTTOM_LEFT_CONTROL: &str = "cornerPin.bottomLeft";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrackDirection {
    #[default]
    Forward,
    Backward,
    Bidirectional,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PointTrackMode {
    #[default]
    Position,
    PositionScaleRotation,
    Stabilize2D,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PointTrackConfig {
    pub pattern_radius: u32,
    pub search_radius: u32,
    pub pyramid_levels: u32,
    pub max_iterations: u32,
    pub min_confidence: f64,
    pub forward_backward_threshold: f64,
    pub update_template: bool,
}

impl Default for PointTrackConfig {
    fn default() -> Self {
        Self {
            pattern_radius: 12,
            search_radius: 32,
            pyramid_levels: 4,
            max_iterations: 20,
            min_confidence: 0.45,
            forward_backward_threshold: 1.5,
            update_template: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackPointSample {
    pub frame: i64,
    pub position: [f64; 2],
    pub confidence: f64,
    pub occluded: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PointTrackCurve {
    pub reference_frame: i64,
    pub reference_position: [f64; 2],
    pub samples: Vec<TrackPointSample>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoPointSample {
    pub frame: i64,
    pub translation: [f64; 2],
    pub scale: f64,
    pub rotation_deg: f64,
    pub point_a: TrackPointSample,
    pub point_b: TrackPointSample,
    pub confidence: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwoPointTrackCurve {
    pub reference_frame: i64,
    pub samples: Vec<TwoPointSample>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StabilizeTransformSample {
    pub frame: i64,
    pub dx: f64,
    pub dy: f64,
    pub scale: f64,
    pub rotation_deg: f64,
}

impl PointTrackCurve {
    /// Generates 2D translation-stabilizing deltas that cancel the tracked point motion.
    pub fn stabilize_translation(&self) -> Vec<StabilizeTransformSample> {
        let [rx, ry] = self.reference_position;
        self.samples
            .iter()
            .map(|s| StabilizeTransformSample {
                frame: s.frame,
                dx: -(s.position[0] - rx),
                dy: -(s.position[1] - ry),
                scale: 1.0,
                rotation_deg: 0.0,
            })
            .collect()
    }
}

impl TwoPointTrackCurve {
    /// Derives continuous translation, isotropic scale, and unwrapped rotation (degrees)
    /// from a synchronized pair of point tracks sharing a reference frame.
    pub fn from_point_pair(point_a: &PointTrackCurve, point_b: &PointTrackCurve) -> Option<Self> {
        let ref_frame = point_a.reference_frame;
        let a0 = point_a.reference_position;
        let b0 = point_b.reference_position;
        let base_dx = b0[0] - a0[0];
        let base_dy = b0[1] - a0[1];
        let base_len = base_dx.hypot(base_dy);
        if !base_len.is_finite() || base_len < 1e-6 {
            return None;
        }
        let base_angle = base_dy.atan2(base_dx);
        let mid0 = [0.5 * (a0[0] + b0[0]), 0.5 * (a0[1] + b0[1])];

        let mut samples = Vec::with_capacity(point_a.samples.len().min(point_b.samples.len()));
        let mut prev_deg: Option<f64> = None;

        for sa in &point_a.samples {
            let Some(sb) = point_b.samples.iter().find(|s| s.frame == sa.frame) else {
                continue;
            };
            let dx = sb.position[0] - sa.position[0];
            let dy = sb.position[1] - sa.position[1];
            let len = dx.hypot(dy);
            let scale = if len.is_finite() && len > 1e-6 {
                len / base_len
            } else {
                1.0
            };
            let raw_deg = (dy.atan2(dx) - base_angle).to_degrees();
            let rotation_deg = match prev_deg {
                Some(prev) => unwrap_angle_deg(prev, raw_deg),
                None => wrap_deg_180(raw_deg),
            };
            prev_deg = Some(rotation_deg);
            let mid = [
                0.5 * (sa.position[0] + sb.position[0]),
                0.5 * (sa.position[1] + sb.position[1]),
            ];
            samples.push(TwoPointSample {
                frame: sa.frame,
                translation: [mid[0] - mid0[0], mid[1] - mid0[1]],
                scale,
                rotation_deg,
                point_a: *sa,
                point_b: *sb,
                confidence: sa.confidence.min(sb.confidence),
            });
        }

        Some(Self {
            reference_frame: ref_frame,
            samples,
        })
    }

    /// Generates inverse 2D similarity transforms (translation, scale, rotation) that
    /// stabilize camera pan, zoom, and roll measured by the two-point track.
    pub fn stabilize_samples(&self) -> Vec<StabilizeTransformSample> {
        self.samples
            .iter()
            .map(|s| {
                let inv_scale = if s.scale.is_finite() && s.scale.abs() > 1e-6 {
                    1.0 / s.scale
                } else {
                    1.0
                };
                let inv_rot_deg = -s.rotation_deg;
                let rad = inv_rot_deg.to_radians();
                let (sin_r, cos_r) = rad.sin_cos();
                let tx = -s.translation[0];
                let ty = -s.translation[1];
                let dx = inv_scale * (cos_r * tx - sin_r * ty);
                let dy = inv_scale * (sin_r * tx + cos_r * ty);
                StabilizeTransformSample {
                    frame: s.frame,
                    dx,
                    dy,
                    scale: inv_scale,
                    rotation_deg: inv_rot_deg,
                }
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanarTrackConfig {
    pub pyramid_levels: u32,
    pub grid_cols: u32,
    pub grid_rows: u32,
    pub max_ic_iterations: u32,
    pub ransac_iterations: u32,
    pub ransac_threshold_px: f64,
    pub min_confidence: f64,
}

impl Default for PlanarTrackConfig {
    fn default() -> Self {
        Self {
            pyramid_levels: 4,
            grid_cols: 6,
            grid_rows: 6,
            max_ic_iterations: 15,
            ransac_iterations: 128,
            ransac_threshold_px: 2.0,
            min_confidence: 0.4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanarTrackSample {
    pub frame: i64,
    /// Corner positions `[topLeft, topRight, bottomRight, bottomLeft]` in image/canvas pixels.
    pub quad: [[f64; 2]; 4],
    /// Row-major 3x3 homography mapping reference-frame pixels to this frame's pixels.
    pub homography: [f64; 9],
    pub confidence: f64,
    pub inlier_ratio: f64,
    pub occluded: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanarTrackCurve {
    pub reference_frame: i64,
    pub reference_quad: [[f64; 2]; 4],
    pub samples: Vec<PlanarTrackSample>,
}

/// Serializable mirror of [`editor_types::layer::PathVertex`] for commands and bridge IPC.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackPathVertex {
    pub position: [f64; 2],
    pub in_handle: [f64; 2],
    pub out_handle: [f64; 2],
}

impl From<PathVertex> for TrackPathVertex {
    fn from(v: PathVertex) -> Self {
        Self {
            position: v.position,
            in_handle: v.in_handle,
            out_handle: v.out_handle,
        }
    }
}

impl From<TrackPathVertex> for PathVertex {
    fn from(v: TrackPathVertex) -> Self {
        Self {
            position: v.position,
            in_handle: v.in_handle,
            out_handle: v.out_handle,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskTrackSample {
    pub frame: i64,
    pub vertices: Vec<TrackPathVertex>,
    pub homography: [f64; 9],
    pub confidence: f64,
    pub occluded: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskTrackCurve {
    pub reference_frame: i64,
    pub width: f64,
    pub height: f64,
    pub samples: Vec<MaskTrackSample>,
}

fn wrap_deg_180(mut deg: f64) -> f64 {
    while deg > 180.0 {
        deg -= 360.0;
    }
    while deg <= -180.0 {
        deg += 360.0;
    }
    deg
}

fn unwrap_angle_deg(prev: f64, raw: f64) -> f64 {
    let delta = wrap_deg_180(raw - prev);
    prev + delta
}

pub fn project_point(h: &[f64; 9], p: [f64; 2]) -> Option<[f64; 2]> {
    let w = h[6] * p[0] + h[7] * p[1] + h[8];
    if !w.is_finite() || w.abs() < 1e-10 {
        return None;
    }
    let x = (h[0] * p[0] + h[1] * p[1] + h[2]) / w;
    let y = (h[3] * p[0] + h[4] * p[1] + h[5]) / w;
    if x.is_finite() && y.is_finite() {
        Some([x, y])
    } else {
        None
    }
}

pub fn mul_homography(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut out = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            out[r * 3 + c] = a[r * 3] * b[c] + a[r * 3 + 1] * b[3 + c] + a[r * 3 + 2] * b[6 + c];
        }
    }
    out
}

pub fn normalize_homography(h: [f64; 9]) -> Option<[f64; 9]> {
    let s = h[8];
    if !s.is_finite() || s.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / s;
    let mut out = [0.0; 9];
    for i in 0..9 {
        let v = h[i] * inv;
        if !v.is_finite() {
            return None;
        }
        out[i] = v;
    }
    out[8] = 1.0;
    Some(out)
}

pub fn invert_homography(m: &[f64; 9]) -> Option<[f64; 9]> {
    let inv = crate::pin::invert(m)?;
    normalize_homography(inv).or(Some(inv))
}

/// Solves the exact 3x3 projective homography mapping 4 source corners to 4 destination corners.
pub fn homography_from_quads(src: &[[f64; 2]; 4], dst: &[[f64; 2]; 4]) -> Option<[f64; 9]> {
    let mut a = [[0.0f64; 8]; 8];
    let mut b = [0.0f64; 8];
    for i in 0..4 {
        let [sx, sy] = src[i];
        let [dx, dy] = dst[i];
        let r0 = 2 * i;
        let r1 = r0 + 1;
        a[r0] = [sx, sy, 1.0, 0.0, 0.0, 0.0, -dx * sx, -dx * sy];
        b[r0] = dx;
        a[r1] = [0.0, 0.0, 0.0, sx, sy, 1.0, -dy * sx, -dy * sy];
        b[r1] = dy;
    }
    let sol = solve_linear_8x8(a, b)?;
    normalize_homography([
        sol[0], sol[1], sol[2], sol[3], sol[4], sol[5], sol[6], sol[7], 1.0,
    ])
}

/// Gaussian elimination with partial pivoting for an 8x8 linear system `A x = b`.
pub fn solve_linear_8x8(mut a: [[f64; 8]; 8], mut b: [f64; 8]) -> Option<[f64; 8]> {
    for col in 0..8 {
        let mut pivot_row = col;
        let mut pivot_val = a[col][col].abs();
        for (row, a_row) in a.iter().enumerate().skip(col + 1) {
            let v = a_row[col].abs();
            if v > pivot_val {
                pivot_val = v;
                pivot_row = row;
            }
        }
        if !pivot_val.is_finite() || pivot_val < 1e-12 {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            b.swap(col, pivot_row);
        }
        let inv_diag = 1.0 / a[col][col];
        for r in (col + 1)..8 {
            let factor = a[r][col] * inv_diag;
            if factor == 0.0 {
                continue;
            }
            a[r][col] = 0.0;
            for c in (col + 1)..8 {
                a[r][c] -= factor * a[col][c];
            }
            b[r] -= factor * b[col];
        }
    }
    let mut x = [0.0f64; 8];
    for r in (0..8).rev() {
        let mut sum = b[r];
        for c in (r + 1)..8 {
            sum -= a[r][c] * x[c];
        }
        let val = sum / a[r][r];
        if !val.is_finite() {
            return None;
        }
        x[r] = val;
    }
    Some(x)
}

/// Converts a tracked 4-corner quad `[TL, TR, BR, BL]` in canvas pixels into a
/// [`CornerPin`] offset relative to an item's base rectangle `(rect_origin, rect_size)`.
pub fn corner_pin_from_quad(
    quad: &[[f64; 2]; 4],
    rect_origin: [f64; 2],
    rect_size: [f64; 2],
) -> CornerPin {
    let [ox, oy] = rect_origin;
    let [w, h] = rect_size;
    CornerPin {
        top_left: [quad[0][0] - ox, quad[0][1] - oy],
        top_right: [quad[1][0] - (ox + w), quad[1][1] - oy],
        bottom_right: [quad[2][0] - (ox + w), quad[2][1] - (oy + h)],
        bottom_left: [quad[3][0] - ox, quad[3][1] - (oy + h)],
        reference: [
            (w.is_finite() && w > 1e-6).then_some(w),
            (h.is_finite() && h > 1e-6).then_some(h),
        ],
    }
}

/// Warps normalized `[0..1]` Bézier [`PathVertex`] vertices and their relative in/out handles
/// through a pixel-space 3x3 homography `h` for a mask/canvas of `(width, height)` pixels.
pub fn warp_mask_vertices(
    h: &[f64; 9],
    base: &[PathVertex],
    width: f64,
    height: f64,
) -> Vec<PathVertex> {
    if !width.is_finite() || !height.is_finite() || width <= 1e-6 || height <= 1e-6 {
        return base.to_vec();
    }
    let inv_w = 1.0 / width;
    let inv_h = 1.0 / height;
    base.iter()
        .map(|v| {
            let p_px = [v.position[0] * width, v.position[1] * height];
            let p_warped_px = project_point(h, p_px).unwrap_or(p_px);
            let pos = [p_warped_px[0] * inv_w, p_warped_px[1] * inv_h];

            let warp_handle = |handle: [f64; 2]| -> [f64; 2] {
                if handle == [0.0, 0.0] {
                    return [0.0, 0.0];
                }
                let ctrl_px = [
                    (v.position[0] + handle[0]) * width,
                    (v.position[1] + handle[1]) * height,
                ];
                let ctrl_warped = project_point(h, ctrl_px).unwrap_or(ctrl_px);
                [
                    ctrl_warped[0] * inv_w - pos[0],
                    ctrl_warped[1] * inv_h - pos[1],
                ]
            };

            PathVertex {
                position: pos,
                in_handle: warp_handle(v.in_handle),
                out_handle: warp_handle(v.out_handle),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_point_curve_recovers_exact_translation_scale_and_unwrapped_rotation() {
        let ref_a = [100.0, 100.0];
        let ref_b = [200.0, 100.0];
        let mut samples_a = Vec::new();
        let mut samples_b = Vec::new();

        for f in 0..=10 {
            let t = f as f64;
            let deg = t * 25.0; // crosses 180 deg at frame 8
            let rad = deg.to_radians();
            let scale = 1.0 + 0.05 * t;
            let tx = 4.0 * t;
            let ty = -2.5 * t;
            let mid0 = [150.0, 100.0];
            let transform = |p: [f64; 2]| -> [f64; 2] {
                let dx = p[0] - mid0[0];
                let dy = p[1] - mid0[1];
                [
                    mid0[0] + tx + scale * (rad.cos() * dx - rad.sin() * dy),
                    mid0[1] + ty + scale * (rad.sin() * dx + rad.cos() * dy),
                ]
            };
            samples_a.push(TrackPointSample {
                frame: f,
                position: transform(ref_a),
                confidence: 0.98,
                occluded: false,
            });
            samples_b.push(TrackPointSample {
                frame: f,
                position: transform(ref_b),
                confidence: 0.95,
                occluded: false,
            });
        }

        let curve_a = PointTrackCurve {
            reference_frame: 0,
            reference_position: ref_a,
            samples: samples_a,
        };
        let curve_b = PointTrackCurve {
            reference_frame: 0,
            reference_position: ref_b,
            samples: samples_b,
        };
        let two = TwoPointTrackCurve::from_point_pair(&curve_a, &curve_b).unwrap();
        assert_eq!(two.samples.len(), 11);
        for (idx, s) in two.samples.iter().enumerate() {
            let t = idx as f64;
            assert!((s.translation[0] - 4.0 * t).abs() < 1e-6);
            assert!((s.translation[1] - (-2.5 * t)).abs() < 1e-6);
            assert!((s.scale - (1.0 + 0.05 * t)).abs() < 1e-6);
            assert!(
                (s.rotation_deg - 25.0 * t).abs() < 1e-6,
                "frame {idx}: got {} expected {}",
                s.rotation_deg,
                25.0 * t
            );
        }

        let stab = two.stabilize_samples();
        let last = stab.last().unwrap();
        assert!((last.scale - 1.0 / 1.5).abs() < 1e-6);
        assert!((last.rotation_deg - (-250.0)).abs() < 1e-6);
    }

    #[test]
    fn homography_quad_roundtrip_and_mask_vertex_warping() {
        let src = [[100.0, 80.0], [300.0, 80.0], [300.0, 240.0], [100.0, 240.0]];
        let dst = [[125.0, 95.0], [315.0, 72.0], [335.0, 255.0], [92.0, 232.0]];
        let h = homography_from_quads(&src, &dst).unwrap();
        for (s, d) in src.iter().zip(dst.iter()) {
            let p = project_point(&h, *s).unwrap();
            assert!((p[0] - d[0]).abs() < 1e-8 && (p[1] - d[1]).abs() < 1e-8);
        }

        let base = vec![PathVertex {
            position: [0.25, 0.25],
            in_handle: [-0.05, 0.0],
            out_handle: [0.05, 0.0],
        }];
        let warped = warp_mask_vertices(&h, &base, 400.0, 320.0);
        let inv = invert_homography(&h).unwrap();
        let restored = warp_mask_vertices(&inv, &warped, 400.0, 320.0);
        assert!((restored[0].position[0] - base[0].position[0]).abs() < 1e-8);
        assert!((restored[0].position[1] - base[0].position[1]).abs() < 1e-8);
        assert!((restored[0].in_handle[0] - base[0].in_handle[0]).abs() < 1e-8);
        assert!((restored[0].out_handle[0] - base[0].out_handle[0]).abs() < 1e-8);
    }

    #[test]
    fn partial_tracker_configs_deserialize_with_defaults() {
        let pt: PointTrackConfig =
            serde_json::from_str(r#"{"patternRadius": 8, "updateTemplate": true}"#)
                .expect("partial PointTrackConfig");
        let pt_def = PointTrackConfig::default();
        assert_eq!(pt.pattern_radius, 8);
        assert_eq!(pt.search_radius, pt_def.search_radius);
        assert_eq!(pt.pyramid_levels, pt_def.pyramid_levels);
        assert_eq!(pt.max_iterations, pt_def.max_iterations);
        assert_eq!(pt.min_confidence, pt_def.min_confidence);
        assert_eq!(
            pt.forward_backward_threshold,
            pt_def.forward_backward_threshold
        );
        assert!(pt.update_template);

        let pl: PlanarTrackConfig =
            serde_json::from_str(r#"{"gridCols": 8, "ransacIterations": 256}"#)
                .expect("partial PlanarTrackConfig");
        let pl_def = PlanarTrackConfig::default();
        assert_eq!(pl.grid_cols, 8);
        assert_eq!(pl.grid_rows, pl_def.grid_rows);
        assert_eq!(pl.pyramid_levels, pl_def.pyramid_levels);
        assert_eq!(pl.max_ic_iterations, pl_def.max_ic_iterations);
        assert_eq!(pl.ransac_iterations, 256);
        assert_eq!(pl.ransac_threshold_px, pl_def.ransac_threshold_px);
        assert_eq!(pl.min_confidence, pl_def.min_confidence);
    }

    #[test]
    fn apply_point_track_effect_point_validates_target_effect_and_normalizes() {
        use crate::commands::track::{PointTrackBindTarget, PointTrackSource};
        use crate::commands::{Command, SessionError};
        use crate::project::{Project, SCHEMA_VERSION};
        use crate::session::Session;
        use editor_types::property::PropertyId;

        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1280, "height": 720, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [{{
                        "id": "clip-1",
                        "type": "shape",
                        "trackId": "t0",
                        "from": 10,
                        "durationInFrames": 60,
                        "shapeType": "rectangle",
                        "effects": [{{
                            "id": "fx-twirl",
                            "enabled": true,
                            "effect": {{
                                "type": "gpu-effect",
                                "gpuEffectType": "gpu-twirl",
                                "params": {{"centerX": 0.5, "centerY": 0.5, "angle": 90}}
                            }}
                        }}]
                    }}],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"#
        );
        let mut session = Session::new(Project::parse(&json).expect("parse"), 0);
        let curve = PointTrackSource::Single(PointTrackCurve {
            reference_frame: 10,
            reference_position: [320.0, 180.0],
            samples: vec![
                TrackPointSample {
                    frame: 10,
                    position: [320.0, 180.0],
                    confidence: 0.95,
                    occluded: false,
                },
                TrackPointSample {
                    frame: 20,
                    position: [640.0, 360.0],
                    confidence: 0.92,
                    occluded: false,
                },
            ],
        });

        // Missing effect ID is refused cleanly.
        let missing = session.apply(
            Command::ApplyPointTrack {
                composition_id: None,
                item_id: "clip-1".into(),
                target: PointTrackBindTarget::EffectPoint {
                    gpu_effect_type: "gpu-twirl".into(),
                    effect_id: "fx-missing".into(),
                    param_x: "centerX".into(),
                    param_y: "centerY".into(),
                    normalize_width: Some(1280.0),
                    normalize_height: Some(720.0),
                },
                track: curve.clone(),
                timeline_frames: true,
            },
            None,
        );
        assert!(matches!(missing, Err(SessionError::NotFound { .. })));

        // Valid effect ID writes normalized 0..1 keyframes and undoes cleanly.
        session
            .apply(
                Command::ApplyPointTrack {
                    composition_id: None,
                    item_id: "clip-1".into(),
                    target: PointTrackBindTarget::EffectPoint {
                        gpu_effect_type: "gpu-twirl".into(),
                        effect_id: "fx-twirl".into(),
                        param_x: "centerX".into(),
                        param_y: "centerY".into(),
                        normalize_width: Some(1280.0),
                        normalize_height: Some(720.0),
                    },
                    track: curve,
                    timeline_frames: true,
                },
                None,
            )
            .expect("apply valid effect point track");

        let kf = session.project().timeline.keyframes("clip-1").expect("kf");
        let prop_x = PropertyId::Effect {
            gpu_effect_type: "gpu-twirl".into(),
            effect_id: "fx-twirl".into(),
            param_key: "centerX".into(),
        };
        let prop_y = PropertyId::Effect {
            gpu_effect_type: "gpu-twirl".into(),
            effect_id: "fx-twirl".into(),
            param_key: "centerY".into(),
        };
        assert_eq!(kf.lane(&prop_x).len(), 2);
        assert_eq!(kf.lane(&prop_x)[0].value.as_scalar(), Some(0.25));
        assert_eq!(kf.lane(&prop_x)[1].value.as_scalar(), Some(0.5));
        assert_eq!(kf.lane(&prop_y)[0].value.as_scalar(), Some(0.25));
        assert_eq!(kf.lane(&prop_y)[1].value.as_scalar(), Some(0.5));

        let saved = session.to_json().expect("save");
        let reloaded = Project::parse(&saved).expect("reparse");
        assert_eq!(
            reloaded
                .timeline
                .keyframes("clip-1")
                .unwrap()
                .lane(&prop_x)
                .len(),
            2
        );

        session.undo(None).expect("undo");
        assert!(session.project().timeline.keyframes("clip-1").is_none());
    }
}
