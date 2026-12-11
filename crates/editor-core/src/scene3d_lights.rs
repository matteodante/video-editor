//! 3D light evaluation, shadow-map light-space frustums, and re-exports of the 3D light,
//! vector/text extrusion, and glTF 2.0 / GLB model reference types.

use crate::compose::Scene;
use crate::scene3d::{
    look_at_view_matrix, orthographic_projection_wgpu, perspective_projection_wgpu, world_matrix_3d,
};
pub use editor_types::scene3d::{
    ExtrusionBevelStyle, ExtrusionMaterial, ExtrusionSettings, GltfModelRef, Light3D, Light3DKind,
    LightFalloff, ResolvedLight3D,
};
use glam::{Mat4, Vec3};

/// Maximum number of active 3D lights uploaded to the GPU PBR shader in a single 3D bin.
pub const MAX_SCENE_LIGHTS: usize = 8;

/// Maximum number of shadow-casting Spot/Directional lights packed into the 2x2 shadow atlas.
pub const MAX_SHADOW_CASTING_LIGHTS: usize = 4;

fn choose_light_up(forward: Vec3) -> Vec3 {
    // AE composition screen-up is -Y; switch to +Z when the light points nearly vertically.
    if forward.y.abs() > 0.96 {
        Vec3::Z
    } else {
        Vec3::NEG_Y
    }
}

/// Evaluates one [`Light3D`] at `frame`, including optional 3D parent inheritance and the light's
/// shadow-map `view_proj` matrix (`wgpu` Z in `[0, 1]`).
pub fn evaluate_light_3d(
    scene: &Scene<'_>,
    light: &Light3D,
    frame: i64,
    shadow_extent: f32,
) -> ResolvedLight3D {
    let parent_world = light
        .parent_id
        .as_deref()
        .map(|pid| world_matrix_3d(scene, pid, frame))
        .unwrap_or(Mat4::IDENTITY);

    let local_pos = Vec3::new(
        light.position[0] as f32,
        light.position[1] as f32,
        light.position[2] as f32,
    );
    let local_target = Vec3::new(
        light.target[0] as f32,
        light.target[1] as f32,
        light.target[2] as f32,
    );
    let local_dir = Vec3::new(
        light.direction[0] as f32,
        light.direction[1] as f32,
        light.direction[2] as f32,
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

    let half_angle_rad = (light.cone_angle_deg.clamp(1.0, 178.0) * 0.5).to_radians() as f32;
    let feather = light.cone_feather.clamp(0.0, 1.0) as f32;
    let inner_angle_rad = (half_angle_rad * (1.0 - feather)).max(0.001);
    let cone_cos_outer = half_angle_rad.cos();
    let cone_cos_inner = inner_angle_rad.cos().max(cone_cos_outer + 1e-4);

    let casts_shadows = light.casts_shadows && light.kind.supports_shadows();
    let extent = shadow_extent.max(128.0);

    let shadow_view_proj = if casts_shadows {
        match light.kind {
            Light3DKind::Spot => {
                let dist_to_target = (target_world - pos_world).length().max(extent * 0.25);
                let near = (dist_to_target * 0.02).clamp(2.0, 50.0);
                let far = (dist_to_target + extent * 2.5).max(near + 200.0);
                let up = choose_light_up(dir_world);
                let view = look_at_view_matrix(pos_world, pos_world + dir_world, up);
                let fov_y = (half_angle_rad * 2.0 * 1.08).clamp(0.08, 2.95);
                let proj = perspective_projection_wgpu(fov_y, 1.0, near, far);
                proj * view
            }
            Light3DKind::Directional => {
                let half_span = extent * 0.85;
                let dist = extent * 1.5;
                let eye = target_world - dir_world * dist;
                let up = choose_light_up(dir_world);
                let view = look_at_view_matrix(eye, target_world, up);
                let proj = orthographic_projection_wgpu(half_span, half_span, 1.0, dist * 3.0);
                proj * view
            }
            Light3DKind::Point | Light3DKind::Ambient => Mat4::IDENTITY,
        }
    } else {
        Mat4::IDENTITY
    };

    ResolvedLight3D {
        kind: light.kind,
        color: [
            light.color[0].clamp(0.0, 16.0) as f32,
            light.color[1].clamp(0.0, 16.0) as f32,
            light.color[2].clamp(0.0, 16.0) as f32,
        ],
        intensity: light.intensity.max(0.0) as f32,
        falloff: light.falloff,
        radius: light.radius.max(1.0) as f32,
        falloff_distance: light.falloff_distance.max(light.radius.max(1.0) + 1.0) as f32,
        position: pos_world.to_array(),
        direction: dir_world.to_array(),
        cone_cos_inner,
        cone_cos_outer,
        casts_shadows,
        shadow_darkness: light.shadow_darkness.clamp(0.0, 1.0) as f32,
        shadow_diffusion: light.shadow_diffusion.clamp(0.0, 16.0) as f32,
        shadow_bias: light.shadow_bias.clamp(0.0, 0.1) as f32,
        shadow_view_proj: shadow_view_proj.to_cols_array(),
    }
}

/// Evaluates all enabled 3D lights covering `frame` in `scene` (capped at [`MAX_SCENE_LIGHTS`]).
pub fn resolve_active_lights(
    scene: &Scene<'_>,
    frame: i64,
    shadow_extent: f32,
) -> Vec<ResolvedLight3D> {
    scene
        .timeline
        .active_lights(frame)
        .into_iter()
        .take(MAX_SCENE_LIGHTS)
        .map(|light| evaluate_light_3d(scene, light, frame, shadow_extent))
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
        let clip = vp * glam::Vec4::new(0.0, 0.0, 0.0, 1.0);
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
        let clip = vp * glam::Vec4::new(10.0, 20.0, 30.0, 1.0);
        assert!((clip.w - 1.0).abs() < 1e-5, "orthographic clip.w must be 1");
        assert!(clip.x.abs() < 1e-4 && clip.y.abs() < 1e-4);
        assert!(clip.z > 0.0 && clip.z < 1.0);
    }
}
