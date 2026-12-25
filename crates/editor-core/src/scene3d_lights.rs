//! 3D light evaluation (including keyframed position, target, direction, color, intensity, and
//! cone), camera-fitted directional shadow frustums, PCSS parameters, and re-exports of 3D light,
//! extrusion, and glTF types.

use crate::compose::Scene;
use crate::keyframes::{Easing, UnifiedKeyframe, interpolate, interpolate_vector, timing};
use crate::project::Scene3dCameraState;
use crate::scene3d::{
    look_at_view_matrix, orthographic_projection_wgpu, perspective_projection_wgpu, world_matrix_3d,
};
use editor_types::property::PropertyId;
pub use editor_types::scene3d::{
    ExtrusionBevelStyle, ExtrusionMaterial, ExtrusionSettings, GltfModelRef, Light3D, Light3DKind,
    LightFalloff, ResolvedLight3D,
};
use glam::{Mat4, Vec3, Vec4};

/// Maximum number of active 3D lights uploaded to the GPU PBR shader in a single 3D bin.
pub const MAX_SCENE_LIGHTS: usize = 8;

/// Maximum number of shadow-casting Spot/Directional lights stored in the pooled shadow-map array.
pub const MAX_SHADOW_CASTING_LIGHTS: usize = 4;

/// Default per-light shadow map resolution when `Light3D::shadow_resolution` is `None`.
pub const DEFAULT_SHADOW_RESOLUTION: u32 = 1024;

/// World-space bounding box of active 3D items used to fit directional shadow maps tightly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionalShadowBounds {
    pub world_min: Vec3,
    pub world_max: Vec3,
}

/// Camera and visible-scene bounds context for fitting directional shadow maps by default.
#[derive(Clone, Copy, Debug)]
pub struct ShadowFitContext<'a> {
    pub camera: &'a Scene3dCameraState,
    pub scene_bounds: Option<DirectionalShadowBounds>,
}

fn choose_light_up(forward: Vec3) -> Vec3 {
    // AE composition screen-up is -Y; switch to +Z when the light points nearly vertically.
    if forward.y.abs() > 0.96 {
        Vec3::Z
    } else {
        Vec3::NEG_Y
    }
}

fn eval_light_scalar(
    scene: &Scene<'_>,
    light_id: &str,
    from: i64,
    frame: f64,
    prop: &PropertyId,
    base: f64,
) -> f64 {
    crate::graph::eval_scalar(scene, light_id, from as f64, prop, base, frame, scene.fps)
}

fn eval_vec3_lane(lane: &[UnifiedKeyframe], rel_frame: f64, base: [f64; 3]) -> [f64; 3] {
    let mut pts: Vec<(f64, [f64; 3], &UnifiedKeyframe)> = lane
        .iter()
        .filter_map(|k| k.value.as_vec3().map(|v| (k.frame, v, k)))
        .collect();
    if pts.is_empty() {
        return base;
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    if pts.len() == 1 || rel_frame <= pts[0].0 {
        return pts[0].1;
    }
    if rel_frame >= pts[pts.len() - 1].0 {
        return pts[pts.len() - 1].1;
    }
    for pair in pts.windows(2) {
        let (f0, v0, k0) = pair[0];
        let (f1, v1, _) = pair[1];
        if f0 <= rel_frame && f1 > rel_frame {
            let span = f1 - f0;
            if span <= 0.0 || k0.easing == Easing::Hold {
                return v0;
            }
            let p = timing((rel_frame - f0) / span, k0.easing, k0.config.as_ref());
            return [
                v0[0] + (v1[0] - v0[0]) * p,
                v0[1] + (v1[1] - v0[1]) * p,
                v0[2] + (v1[2] - v0[2]) * p,
            ];
        }
    }
    base
}

fn eval_color_rgb_lane(lane: &[UnifiedKeyframe], rel_frame: f64, base: [f64; 3]) -> [f64; 3] {
    let mut pts: Vec<(f64, [f64; 3], &UnifiedKeyframe)> = lane
        .iter()
        .filter_map(|k| {
            k.value
                .as_color_rgba()
                .map(|c| {
                    (
                        k.frame,
                        [f64::from(c[0]), f64::from(c[1]), f64::from(c[2])],
                        k,
                    )
                })
                .or_else(|| k.value.as_vec3().map(|v| (k.frame, v, k)))
        })
        .collect();
    if pts.is_empty() {
        return base;
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    if pts.len() == 1 || rel_frame <= pts[0].0 {
        return pts[0].1;
    }
    if rel_frame >= pts[pts.len() - 1].0 {
        return pts[pts.len() - 1].1;
    }
    for pair in pts.windows(2) {
        let (f0, v0, k0) = pair[0];
        let (f1, v1, _) = pair[1];
        if f0 <= rel_frame && f1 > rel_frame {
            let span = f1 - f0;
            if span <= 0.0 || k0.easing == Easing::Hold {
                return v0;
            }
            let p = timing((rel_frame - f0) / span, k0.easing, k0.config.as_ref());
            return [
                v0[0] + (v1[0] - v0[0]) * p,
                v0[1] + (v1[1] - v0[1]) * p,
                v0[2] + (v1[2] - v0[2]) * p,
            ];
        }
    }
    base
}

/// Evaluated local-space values of a [`Light3D`] at one frame (with keyframes, links and
/// expressions applied, before parent matrix or shadow-frustum fitting).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightValues {
    pub color: [f64; 3],
    pub intensity: f64,
    pub cone_angle_deg: f64,
    pub cone_feather: f64,
    pub position: [f64; 3],
    pub target: [f64; 3],
    pub direction: [f64; 3],
}

/// Evaluates a light's Vec3 property through its Vec3 lane (and optional Vec2 lane for X/Y)
/// before per-axis scalar lanes, links and expressions run on top.
pub(crate) fn light_vec3_pre_scalar(
    kf: Option<&crate::keyframes::ItemKeyframes>,
    rel_frame: f64,
    fps: f64,
    base: [f64; 3],
    vec3_prop: &PropertyId,
    vec2_prop: Option<&PropertyId>,
) -> [f64; 3] {
    let Some(kf) = kf else {
        return base;
    };
    let mut v = eval_vec3_lane(kf.lane(vec3_prop), rel_frame, base);
    if let Some(vp2) = vec2_prop {
        let l2 = kf.lane(vp2);
        if !l2.is_empty() {
            let xy = interpolate_vector(vp2, l2, rel_frame, [v[0], v[1]], fps);
            v[0] = xy[0];
            v[1] = xy[1];
        }
    }
    v
}

pub(crate) fn eval_light_color_lane(
    kf: Option<&crate::keyframes::ItemKeyframes>,
    rel_frame: f64,
    base: [f64; 3],
) -> [f64; 3] {
    match kf {
        Some(kf) => eval_color_rgb_lane(kf.lane(&PropertyId::LightColor), rel_frame, base),
        None => base,
    }
}

fn eval_light_vec3(
    scene: &Scene<'_>,
    light: &Light3D,
    rel_frame: f64,
    base: [f64; 3],
    vec3_prop: &PropertyId,
    vec2_prop: Option<&PropertyId>,
    scalar_props: [&PropertyId; 3],
) -> [f64; 3] {
    let light_id = light.id.as_str();
    let Some(kf) = scene.timeline.keyframes(light_id) else {
        return base;
    };
    let mut v = light_vec3_pre_scalar(Some(kf), rel_frame, scene.fps, base, vec3_prop, vec2_prop);
    for (idx, sp) in scalar_props.iter().enumerate() {
        let lane = kf.lane(sp);
        let base_c = if !lane.is_empty() {
            interpolate(lane, rel_frame, v[idx])
        } else {
            v[idx]
        };
        let has_link_or_expr = kf.links.iter().any(|l| l.enabled && &l.target == *sp)
            || kf.expressions.iter().any(|e| e.enabled && &e.target == *sp);
        if has_link_or_expr {
            v[idx] = crate::graph::eval_scalar(
                scene,
                light_id,
                light.from as f64,
                sp,
                v[idx],
                light.from as f64 + rel_frame,
                scene.fps,
            );
        } else {
            v[idx] = base_c;
        }
    }
    v
}

fn aabb_corners(min: Vec3, max: Vec3) -> [Vec3; 8] {
    [
        Vec3::new(min.x, min.y, min.z),
        Vec3::new(max.x, min.y, min.z),
        Vec3::new(min.x, max.y, min.z),
        Vec3::new(max.x, max.y, min.z),
        Vec3::new(min.x, min.y, max.z),
        Vec3::new(max.x, min.y, max.z),
        Vec3::new(min.x, max.y, max.z),
        Vec3::new(max.x, max.y, max.z),
    ]
}

fn quantize_shadow_half_span(raw_half_span: f32) -> f32 {
    let clamped = raw_half_span.max(32.0);
    // Power-of-2 ladder with 1.5x intermediate rungs (32, 48, 64, 96, 128, 192, 256, 384, ...):
    // keeps ortho_width and shadow texel size constant during slow camera moves & sub-frame steps
    // while staying within 1.5x of tight visible bounds.
    let exp = (clamped / 32.0).log2().floor().max(0.0);
    let base = 32.0 * 2.0f32.powf(exp);
    if clamped <= base {
        base
    } else if clamped <= base * 1.5 {
        base * 1.5
    } else {
        base * 2.0
    }
}

/// Computes a tight, texel-stable camera-fitted orthographic light `projection * view` matrix
/// along `dir_world`, returning `(view_proj, ortho_width, ortho_depth)`.
fn fit_directional_shadow_to_camera(
    dir_world: Vec3,
    extent: f32,
    shadow_resolution: u32,
    ctx: &ShadowFitContext<'_>,
) -> (Mat4, f32, f32) {
    let up = choose_light_up(dir_world);
    let cam_view = Mat4::from_cols_array(&ctx.camera.view);
    let cam_proj = Mat4::from_cols_array(&ctx.camera.projection);
    let cam_vp = Mat4::from_cols_array(&ctx.camera.view_proj);
    let Some(bounds) = ctx.scene_bounds else {
        // No 3D items: center around camera focus point.
        let cam_inv = cam_view.inverse();
        let cam_fwd = cam_inv.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
        let focus = Vec3::from_array(ctx.camera.eye_world)
            + cam_fwd * ctx.camera.focus_distance.max(extent * 0.5);
        let half_span = quantize_shadow_half_span(extent * 0.85);
        let dist = extent * 1.5;
        let eye = focus - dir_world * dist;
        let view = look_at_view_matrix(eye, focus, up);
        let depth = dist * 3.0;
        let proj = orthographic_projection_wgpu(half_span, half_span, 1.0, depth + 1.0);
        return (proj * view, half_span * 2.0, depth);
    };

    let scene_corners = aabb_corners(bounds.world_min, bounds.world_max);
    let mut cam_z_min = f32::INFINITY;
    let mut cam_z_max = f32::NEG_INFINITY;
    for &c in &scene_corners {
        let vc = cam_view.transform_point3(c);
        cam_z_min = cam_z_min.min(vc.z);
        cam_z_max = cam_z_max.max(vc.z);
    }

    // Anchor canonical light space at world origin so the texel lattice never drifts across frames.
    let temp_view = look_at_view_matrix(-dir_world * 1000.0, Vec3::ZERO, up);

    let mut s_min = Vec3::splat(f32::INFINITY);
    let mut s_max = Vec3::splat(f32::NEG_INFINITY);
    for &c in &scene_corners {
        let lc = temp_view.transform_point3(c);
        s_min = s_min.min(lc);
        s_max = s_max.max(lc);
    }

    // Unproject camera frustum slices over the visible scene Z range when scene lies in front of camera.
    let (mut xy_min_x, mut xy_max_x, mut xy_min_y, mut xy_max_y) =
        (s_min.x, s_max.x, s_min.y, s_max.y);
    // Keep light Z range tied strictly to scene casters so camera motion never shifts depth precision.
    let z_min = s_min.z;
    let z_max = s_max.z;

    let near = ctx.camera.near_plane.max(0.1);
    let far = ctx.camera.far_plane.max(near + 10.0);
    if cam_z_max > near && cam_vp.determinant().abs() > 1e-10 {
        let vis_near = cam_z_min.max(near);
        let vis_far = cam_z_max.min(far).max(vis_near + 8.0);
        let to_ndc_z = |vz: f32| -> f32 {
            let clip = cam_proj * Vec4::new(0.0, 0.0, vz, 1.0);
            if clip.w.abs() > 1e-6 {
                (clip.z / clip.w).clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        let nz0 = to_ndc_z(vis_near);
        let nz1 = to_ndc_z(vis_far);
        let inv_vp = cam_vp.inverse();
        let mut f_min = Vec3::splat(f32::INFINITY);
        let mut f_max = Vec3::splat(f32::NEG_INFINITY);
        let mut valid_frustum = true;
        for &nz in &[nz0, nz1] {
            for &ny in &[-1.0f32, 1.0] {
                for &nx in &[-1.0f32, 1.0] {
                    let h = inv_vp * Vec4::new(nx, ny, nz, 1.0);
                    if h.w.abs() <= 1e-6 {
                        valid_frustum = false;
                    } else {
                        let wp = h.truncate() / h.w;
                        let lp = temp_view.transform_point3(wp);
                        f_min = f_min.min(lp);
                        f_max = f_max.max(lp);
                    }
                }
            }
        }
        if valid_frustum && f_min.is_finite() && f_max.is_finite() {
            // Intersect camera frustum XY with scene bounds XY so huge off-screen geometry doesn't
            // dilute texel density.
            let ix0 = f_min.x.max(s_min.x);
            let ix1 = f_max.x.min(s_max.x);
            let iy0 = f_min.y.max(s_min.y);
            let iy1 = f_max.y.min(s_max.y);
            if ix1 > ix0 + 1.0 && iy1 > iy0 + 1.0 {
                xy_min_x = ix0;
                xy_max_x = ix1;
                xy_min_y = iy0;
                xy_max_y = iy1;
            }
        }
    }

    let span_x = (xy_max_x - xy_min_x).max(32.0);
    let span_y = (xy_max_y - xy_min_y).max(32.0);
    // Quantized extent with >=10% margin prevents both edge clipping and texel-size drift.
    let half_span = quantize_shadow_half_span(span_x.max(span_y) * 0.55);
    let ortho_width = half_span * 2.0;

    // Snap orthographic center to world-anchored shadow-map texel grid so static shadow edges never crawl.
    let texel = ortho_width / (shadow_resolution.max(256) as f32);
    let mut cx = (xy_min_x + xy_max_x) * 0.5;
    let mut cy = (xy_min_y + xy_max_y) * 0.5;
    if texel > 1e-5 {
        cx = (cx / texel).round() * texel;
        cy = (cy / texel).round() * texel;
    }

    let z_pad = ((z_max - z_min) * 0.15).max(64.0);
    let light_z_near_in_temp = z_min - z_pad;
    let ortho_depth = ((z_max + z_pad) - light_z_near_in_temp).max(64.0);

    let light_eye = temp_view
        .inverse()
        .transform_point3(Vec3::new(cx, cy, light_z_near_in_temp));
    let view = look_at_view_matrix(light_eye, light_eye + dir_world, up);
    let proj = orthographic_projection_wgpu(half_span, half_span, 1.0, ortho_depth + 1.0);
    (proj * view, ortho_width, ortho_depth)
}

/// The position, target and direction of a light in its parent's space, `rel` frames after its
/// start.
pub(crate) fn light_points(scene: &Scene<'_>, light: &Light3D, rel: f64) -> [[f64; 3]; 3] {
    let point = |base, all, flat, axes| eval_light_vec3(scene, light, rel, base, all, flat, axes);
    [
        point(
            light.position,
            &PropertyId::LightPosition,
            Some(&PropertyId::Position),
            [&PropertyId::X, &PropertyId::Y, &PropertyId::Z],
        ),
        point(
            light.target,
            &PropertyId::LightTarget,
            None,
            [
                &PropertyId::LightTargetX,
                &PropertyId::LightTargetY,
                &PropertyId::LightTargetZ,
            ],
        ),
        point(
            light.direction,
            &PropertyId::LightDirection,
            None,
            [
                &PropertyId::LightDirectionX,
                &PropertyId::LightDirectionY,
                &PropertyId::LightDirectionZ,
            ],
        ),
    ]
}

/// Evaluates all local animatable values of `light` at composition `frame`.
pub fn light_values(scene: &Scene<'_>, light: &Light3D, frame: f64) -> LightValues {
    let rel = frame - light.from as f64;
    let [position, target, direction] = light_points(scene, light, rel);
    let (color, intensity, cone_angle_deg, cone_feather) =
        if let Some(kf) = scene.timeline.keyframes(&light.id) {
            let color = if kf
                .expressions
                .iter()
                .any(|e| e.enabled && e.target == PropertyId::LightColor)
            {
                crate::graph::property_value(
                    scene,
                    &light.id,
                    &PropertyId::LightColor,
                    frame,
                    scene.fps,
                )
                .ok()
                .and_then(|v| {
                    v.as_color_rgba()
                        .map(|c| [f64::from(c[0]), f64::from(c[1]), f64::from(c[2])])
                        .or_else(|| v.as_vec3())
                })
                .unwrap_or_else(|| {
                    eval_color_rgb_lane(kf.lane(&PropertyId::LightColor), rel, light.color)
                })
            } else {
                eval_color_rgb_lane(kf.lane(&PropertyId::LightColor), rel, light.color)
            };
            (
                color,
                eval_light_scalar(
                    scene,
                    &light.id,
                    light.from,
                    frame,
                    &PropertyId::LightIntensity,
                    light.intensity,
                ),
                eval_light_scalar(
                    scene,
                    &light.id,
                    light.from,
                    frame,
                    &PropertyId::LightConeAngle,
                    light.cone_angle_deg,
                ),
                eval_light_scalar(
                    scene,
                    &light.id,
                    light.from,
                    frame,
                    &PropertyId::LightConeFeather,
                    light.cone_feather,
                ),
            )
        } else {
            (
                light.color,
                light.intensity,
                light.cone_angle_deg,
                light.cone_feather,
            )
        };
    LightValues {
        color,
        intensity,
        cone_angle_deg,
        cone_feather,
        position,
        target,
        direction,
    }
}

/// Evaluates one [`Light3D`] at fractional `frame`, including keyframed position, target,
/// direction, color, intensity, cone angle/feather, optional 3D parent inheritance, camera-fitted
/// directional shadow bounds, and PCSS shadow parameters.
pub fn evaluate_light_3d_at(
    scene: &Scene<'_>,
    light: &Light3D,
    frame: f64,
    shadow_extent: f32,
    fit: Option<&ShadowFitContext<'_>>,
) -> ResolvedLight3D {
    let frame_i64 = (frame - scene.subframe_offset).round() as i64;
    let parent_world = light
        .parent_id
        .as_deref()
        .map(|pid| {
            world_matrix_3d(
                &scene.with_subframe(frame - frame_i64 as f64),
                pid,
                frame_i64,
            )
        })
        .unwrap_or(Mat4::IDENTITY);

    let LightValues {
        color: color_arr,
        intensity,
        cone_angle_deg,
        cone_feather,
        position: pos_arr,
        target: target_arr,
        direction: dir_arr,
    } = light_values(scene, light, frame);

    let clamp_w = |x: f64| {
        if x.is_finite() {
            x.clamp(
                crate::scene3d_bounds::WORLD_COORD_MIN,
                crate::scene3d_bounds::WORLD_COORD_MAX,
            ) as f32
        } else {
            0.0
        }
    };
    let local_pos = Vec3::new(
        clamp_w(pos_arr[0]),
        clamp_w(pos_arr[1]),
        clamp_w(pos_arr[2]),
    );
    let local_target = Vec3::new(
        clamp_w(target_arr[0]),
        clamp_w(target_arr[1]),
        clamp_w(target_arr[2]),
    );
    let local_dir = Vec3::new(
        clamp_w(dir_arr[0]),
        clamp_w(dir_arr[1]),
        clamp_w(dir_arr[2]),
    );

    let pos_world = parent_world.transform_point3(local_pos);
    let target_world = parent_world.transform_point3(local_target);

    let raw_dir = match light.kind {
        Light3DKind::Spot => {
            let delta = target_world - pos_world;
            if delta.length_squared() > 1e-8 {
                delta
            } else {
                parent_world.transform_vector3(local_dir)
            }
        }
        Light3DKind::Directional => {
            let transformed = parent_world.transform_vector3(local_dir);
            if transformed.length_squared() > 1e-8 {
                transformed
            } else {
                target_world - pos_world
            }
        }
        Light3DKind::Point | Light3DKind::Ambient => Vec3::Z,
    };
    let dir_world = raw_dir.normalize_or(Vec3::Z);

    let half_angle_rad = (cone_angle_deg.clamp(1.0, 178.0) * 0.5).to_radians() as f32;
    let feather = cone_feather.clamp(0.0, 1.0) as f32;
    let inner_angle_rad = (half_angle_rad * (1.0 - feather)).max(0.001);
    let cone_cos_outer = half_angle_rad.cos();
    let cone_cos_inner = inner_angle_rad.cos().max(cone_cos_outer + 1e-4);

    let casts_shadows = light.casts_shadows && light.kind.supports_shadows();
    let extent = shadow_extent.max(128.0);
    let shadow_resolution = light
        .shadow_resolution
        .unwrap_or(DEFAULT_SHADOW_RESOLUTION)
        .clamp(256, 4096);
    let light_size = light.shadow_light_size.clamp(0.0, 1000.0) as f32;

    let (shadow_view_proj, shadow_pcss_light_size_uv, shadow_near, shadow_far) = if casts_shadows {
        match light.kind {
            Light3DKind::Spot => {
                let dist_to_target = (target_world - pos_world).length().max(extent * 0.25);
                let near = (dist_to_target * 0.02).clamp(2.0, 50.0);
                let far = (dist_to_target + extent * 2.5).max(near + 200.0);
                let up = choose_light_up(dir_world);
                let view = look_at_view_matrix(pos_world, pos_world + dir_world, up);
                let fov_y = (half_angle_rad * 2.0 * 1.08).clamp(0.08, 2.95);
                let proj = perspective_projection_wgpu(fov_y, 1.0, near, far);
                let frustum_w_near = (2.0 * near * (fov_y * 0.5).tan()).max(1.0);
                let pcss_uv = if light_size > 1e-5 {
                    (light_size / (frustum_w_near * 20.0)).clamp(0.0, 0.25)
                } else {
                    0.0
                };
                (proj * view, pcss_uv, near, far)
            }
            Light3DKind::Directional => {
                let (vp, ortho_width, ortho_depth) = if light.shadow_fit_camera
                    && let Some(ctx) = fit
                {
                    fit_directional_shadow_to_camera(dir_world, extent, shadow_resolution, ctx)
                } else {
                    let half_span = extent * 0.85;
                    let dist = extent * 1.5;
                    let eye = target_world - dir_world * dist;
                    let up = choose_light_up(dir_world);
                    let view = look_at_view_matrix(eye, target_world, up);
                    let depth = dist * 3.0;
                    let proj = orthographic_projection_wgpu(half_span, half_span, 1.0, depth + 1.0);
                    (proj * view, half_span * 2.0, depth)
                };
                // Orthographic PCSS factor: penumbra_uv = (ndc_z - blocker_z) * pcss_uv
                // = (blocker_dist_world * (light_size / 400.0)) / ortho_width (invariant to ortho_depth).
                let pcss_uv = if light_size > 1e-5 {
                    ((light_size / 400.0) * (ortho_depth / ortho_width.max(1.0))).clamp(0.0, 2.0)
                } else {
                    0.0
                };
                (vp, pcss_uv, 0.0, ortho_depth)
            }
            Light3DKind::Point | Light3DKind::Ambient => (Mat4::IDENTITY, 0.0, 0.0, 1.0),
        }
    } else {
        (Mat4::IDENTITY, 0.0, 0.0, 1.0)
    };

    ResolvedLight3D {
        kind: light.kind,
        color: [
            color_arr[0].clamp(0.0, crate::scene3d_bounds::COLOR_RGB_MAX) as f32,
            color_arr[1].clamp(0.0, crate::scene3d_bounds::COLOR_RGB_MAX) as f32,
            color_arr[2].clamp(0.0, crate::scene3d_bounds::COLOR_RGB_MAX) as f32,
        ],
        intensity: intensity.clamp(0.0, crate::scene3d_bounds::LIGHT_INTENSITY_MAX) as f32,
        falloff: light.falloff,
        radius: light.radius.clamp(
            crate::scene3d_bounds::LIGHT_DISTANCE_MIN,
            crate::scene3d_bounds::LIGHT_DISTANCE_MAX,
        ) as f32,
        falloff_distance: light
            .falloff_distance
            .clamp(
                crate::scene3d_bounds::LIGHT_DISTANCE_MIN,
                crate::scene3d_bounds::LIGHT_DISTANCE_MAX,
            )
            .max(
                light
                    .radius
                    .clamp(1.0, crate::scene3d_bounds::LIGHT_DISTANCE_MAX)
                    + 1.0,
            ) as f32,
        position: pos_world.to_array(),
        target: target_world.to_array(),
        direction: dir_world.to_array(),
        cone_cos_inner,
        cone_cos_outer,
        casts_shadows,
        shadow_darkness: light.shadow_darkness.clamp(0.0, 1.0) as f32,
        shadow_diffusion: light.shadow_diffusion.clamp(0.0, 16.0) as f32,
        shadow_bias: light.shadow_bias.clamp(0.0, 0.1) as f32,
        shadow_resolution,
        shadow_pcss_light_size_uv,
        shadow_near,
        shadow_far,
        shadow_view_proj: shadow_view_proj.to_cols_array(),
    }
}

/// Evaluates one [`Light3D`] at integer `frame` without camera shadow fitting.
pub fn evaluate_light_3d(
    scene: &Scene<'_>,
    light: &Light3D,
    frame: i64,
    shadow_extent: f32,
) -> ResolvedLight3D {
    evaluate_light_3d_at(scene, light, frame as f64, shadow_extent, None)
}

/// Evaluates all enabled 3D lights covering `frame` in `scene` (capped at [`MAX_SCENE_LIGHTS`]).
pub fn resolve_active_lights(
    scene: &Scene<'_>,
    frame: i64,
    shadow_extent: f32,
) -> Vec<ResolvedLight3D> {
    resolve_active_lights_with_fit(scene, frame as f64, shadow_extent, None)
}

/// Evaluates all enabled 3D lights covering `frame` with optional camera-fitted directional bounds.
pub fn resolve_active_lights_with_fit(
    scene: &Scene<'_>,
    frame: f64,
    shadow_extent: f32,
    fit: Option<&ShadowFitContext<'_>>,
) -> Vec<ResolvedLight3D> {
    let frame_i64 = (frame - scene.subframe_offset).round() as i64;
    scene
        .timeline
        .active_lights(frame_i64)
        .into_iter()
        .take(MAX_SCENE_LIGHTS)
        .map(|light| evaluate_light_3d_at(scene, light, frame, shadow_extent, fit))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Project, SCHEMA_VERSION};

    fn scene_with_light() -> Project {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1280, "height": 720, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [],
                    "transitions": [],
                    "keyframes": []
                }}
            }}"#
        );
        Project::parse(&json).expect("parse")
    }

    #[test]
    fn spotlight_projects_target_to_center_of_shadow_frustum() {
        let project = scene_with_light();
        let scene = Scene::root(&project);
        let mut spot = Light3D::with_defaults("spot-1", "t0", 0, 60, Light3DKind::Spot);
        spot.position = [0.0, -500.0, -400.0];
        spot.target = [0.0, 0.0, 0.0];
        spot.cone_angle_deg = 60.0;
        spot.cone_feather = 0.2;
        spot.casts_shadows = true;

        let resolved = evaluate_light_3d(&scene, &spot, 0, 800.0);
        assert!(resolved.casts_shadows);
        assert!(resolved.cone_cos_inner > resolved.cone_cos_outer);

        let vp = Mat4::from_cols_array(&resolved.shadow_view_proj);
        let clip = vp * Vec4::new(0.0, 0.0, 0.0, 1.0);
        let ndc = clip.truncate() / clip.w;
        assert!(ndc.x.abs() < 1e-4, "expected ndc.x ~ 0, got {}", ndc.x);
        assert!(ndc.y.abs() < 1e-4, "expected ndc.y ~ 0, got {}", ndc.y);
        assert!(
            ndc.z > 0.0 && ndc.z < 1.0,
            "target must lie inside [0, 1] depth range, got {}",
            ndc.z
        );
    }

    #[test]
    fn directional_light_shadow_frustum_maps_target_orthographically() {
        let project = scene_with_light();
        let scene = Scene::root(&project);
        let mut dir = Light3D::with_defaults("dir-1", "t0", 0, 60, Light3DKind::Directional);
        dir.direction = [0.0, 1.0, 0.0];
        dir.target = [10.0, 20.0, 30.0];
        dir.casts_shadows = true;

        let resolved = evaluate_light_3d(&scene, &dir, 0, 600.0);
        let vp = Mat4::from_cols_array(&resolved.shadow_view_proj);
        let clip = vp * Vec4::new(10.0, 20.0, 30.0, 1.0);
        assert!((clip.w - 1.0).abs() < 1e-5, "orthographic clip.w must be 1");
        assert!(clip.x.abs() < 1e-4 && clip.y.abs() < 1e-4);
        assert!(clip.z > 0.0 && clip.z < 1.0);
    }
}
