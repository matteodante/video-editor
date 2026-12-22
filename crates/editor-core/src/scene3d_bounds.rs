//! Shared safe-`f32` numeric bounds for 3D scene settings, lights, materials,
//! extrusions, and glTF models. Commands use the `check_*` helpers to refuse
//! out-of-range values; the project JSON reader uses the `clamp_*_warn` helpers
//! with the exact same limits so hostile files never overflow `as f32` into
//! `inf`/`NaN` in GPU shaders.

use crate::commands::SessionError;

/// RGB colour channel bounds (`[0, 100]`): allows HDR light/sky/fog/emissive values
/// while staying strictly finite in `f16` (`65504`) and `f32` shader math.
pub(crate) const COLOR_RGB_MIN: f64 = 0.0;
pub(crate) const COLOR_RGB_MAX: f64 = 100.0;

/// Alpha channel bounds (`[0, 1]`).
pub(crate) const ALPHA_MIN: f64 = 0.0;
pub(crate) const ALPHA_MAX: f64 = 1.0;

/// Sky intensity (`[0, 8]`).
pub(crate) const SKY_INTENSITY_MIN: f64 = 0.0;
pub(crate) const SKY_INTENSITY_MAX: f64 = 8.0;

/// Rotation degrees (`[-360_000, 360_000]` = +/- 1000 full turns, accurate in `f32` trig).
pub(crate) const ROTATION_DEG_MIN: f64 = -360_000.0;
pub(crate) const ROTATION_DEG_MAX: f64 = 360_000.0;

/// Distance fog start/end bounds (`[0, 1e7]`).
pub(crate) const FOG_DISTANCE_MIN: f64 = 0.0;
pub(crate) const FOG_DISTANCE_MAX: f64 = 1.0e7;

/// Exponential fog density upper bound (`(0, 100]`).
pub(crate) const FOG_DENSITY_MAX: f64 = 100.0;

/// Extrusion depth (`[0, 100_000]`) and bevel depth (`[0, 10_000]`).
pub(crate) const EXTRUSION_DEPTH_MIN: f64 = 0.0;
pub(crate) const EXTRUSION_DEPTH_MAX: f64 = 100_000.0;
pub(crate) const EXTRUSION_BEVEL_DEPTH_MIN: f64 = 0.0;
pub(crate) const EXTRUSION_BEVEL_DEPTH_MAX: f64 = 10_000.0;

/// Light intensity (`[0, 1000]`), attenuation distances (`[1, 1e7]`), and spatial coordinates (`[-1e7, 1e7]`).
pub(crate) const LIGHT_INTENSITY_MIN: f64 = 0.0;
pub(crate) const LIGHT_INTENSITY_MAX: f64 = 1000.0;
pub(crate) const LIGHT_DISTANCE_MIN: f64 = 1.0;
pub(crate) const LIGHT_DISTANCE_MAX: f64 = 1.0e7;
pub(crate) const WORLD_COORD_MIN: f64 = -1.0e7;
pub(crate) const WORLD_COORD_MAX: f64 = 1.0e7;

/// glTF scale (`[1e-4, 1e5]`) and IBL intensity (`[0, 100]`).
pub(crate) const GLTF_SCALE_MIN: f64 = 1.0e-4;
pub(crate) const GLTF_SCALE_MAX: f64 = 1.0e5;
pub(crate) const GLTF_IBL_MIN: f64 = 0.0;
pub(crate) const GLTF_IBL_MAX: f64 = 100.0;

pub(crate) fn check_range(v: f64, min: f64, max: f64, field: &str) -> Result<f64, SessionError> {
    if !v.is_finite() || !(min..=max).contains(&v) {
        return Err(SessionError::Invalid {
            reason: format!("`{field}` must be finite in [{min}, {max}]"),
        });
    }
    Ok(v)
}

pub(crate) fn check_gt_up_to(
    v: f64,
    min_excl: f64,
    max: f64,
    field: &str,
) -> Result<f64, SessionError> {
    if !v.is_finite() || v <= min_excl || v > max {
        return Err(SessionError::Invalid {
            reason: format!("`{field}` must be finite in ({min_excl}, {max}]"),
        });
    }
    Ok(v)
}

pub(crate) fn check_rgb(rgb: [f64; 3], field: &str) -> Result<[f64; 3], SessionError> {
    for (i, c) in rgb.into_iter().enumerate() {
        check_range(c, COLOR_RGB_MIN, COLOR_RGB_MAX, &format!("{field}[{i}]"))?;
    }
    Ok(rgb)
}

pub(crate) fn check_rgba(rgba: [f64; 4], field: &str) -> Result<[f64; 4], SessionError> {
    for (i, c) in rgba[..3].iter().copied().enumerate() {
        check_range(c, COLOR_RGB_MIN, COLOR_RGB_MAX, &format!("{field}[{i}]"))?;
    }
    check_range(rgba[3], ALPHA_MIN, ALPHA_MAX, &format!("{field}[3]"))?;
    Ok(rgba)
}

pub(crate) fn check_vec3_range(
    v: [f64; 3],
    min: f64,
    max: f64,
    field: &str,
) -> Result<[f64; 3], SessionError> {
    for (i, c) in v.into_iter().enumerate() {
        check_range(c, min, max, &format!("{field}[{i}]"))?;
    }
    Ok(v)
}

pub(crate) fn clamp_warn(
    v: f64,
    min: f64,
    max: f64,
    what: &str,
    warnings: &mut Vec<String>,
) -> f64 {
    if !v.is_finite() {
        warnings.push(format!(
            "{what} is not finite ({v}); clamped to safe f32 range [{min}, {max}]"
        ));
        return min;
    }
    if v < min || v > max {
        let clamped = v.clamp(min, max);
        warnings.push(format!(
            "{what} ({v}) is outside safe range [{min}, {max}]; clamped to {clamped}"
        ));
        return clamped;
    }
    v
}

pub(crate) fn clamp_rgb_warn(rgb: [f64; 3], what: &str, warnings: &mut Vec<String>) -> [f64; 3] {
    [
        clamp_warn(rgb[0], COLOR_RGB_MIN, COLOR_RGB_MAX, what, warnings),
        clamp_warn(rgb[1], COLOR_RGB_MIN, COLOR_RGB_MAX, what, warnings),
        clamp_warn(rgb[2], COLOR_RGB_MIN, COLOR_RGB_MAX, what, warnings),
    ]
}

pub(crate) fn clamp_rgba_warn(rgba: [f64; 4], what: &str, warnings: &mut Vec<String>) -> [f64; 4] {
    [
        clamp_warn(rgba[0], COLOR_RGB_MIN, COLOR_RGB_MAX, what, warnings),
        clamp_warn(rgba[1], COLOR_RGB_MIN, COLOR_RGB_MAX, what, warnings),
        clamp_warn(rgba[2], COLOR_RGB_MIN, COLOR_RGB_MAX, what, warnings),
        clamp_warn(rgba[3], ALPHA_MIN, ALPHA_MAX, what, warnings),
    ]
}

pub(crate) fn clamp_vec3_warn(
    v: [f64; 3],
    min: f64,
    max: f64,
    what: &str,
    warnings: &mut Vec<String>,
) -> [f64; 3] {
    [
        clamp_warn(v[0], min, max, what, warnings),
        clamp_warn(v[1], min, max, what, warnings),
        clamp_warn(v[2], min, max, what, warnings),
    ]
}

pub(crate) fn clamp_light_3d_warn(
    light: &mut editor_types::scene3d::Light3D,
    what: &str,
    warnings: &mut Vec<String>,
) {
    light.color = clamp_rgb_warn(light.color, &format!("{what}.color"), warnings);
    light.intensity = clamp_warn(
        light.intensity,
        LIGHT_INTENSITY_MIN,
        LIGHT_INTENSITY_MAX,
        &format!("{what}.intensity"),
        warnings,
    );
    light.radius = clamp_warn(
        light.radius,
        LIGHT_DISTANCE_MIN,
        LIGHT_DISTANCE_MAX,
        &format!("{what}.radius"),
        warnings,
    );
    light.falloff_distance = clamp_warn(
        light.falloff_distance,
        LIGHT_DISTANCE_MIN,
        LIGHT_DISTANCE_MAX,
        &format!("{what}.falloffDistance"),
        warnings,
    );
    light.position = clamp_vec3_warn(
        light.position,
        WORLD_COORD_MIN,
        WORLD_COORD_MAX,
        &format!("{what}.position"),
        warnings,
    );
    light.target = clamp_vec3_warn(
        light.target,
        WORLD_COORD_MIN,
        WORLD_COORD_MAX,
        &format!("{what}.target"),
        warnings,
    );
    light.direction = clamp_vec3_warn(
        light.direction,
        WORLD_COORD_MIN,
        WORLD_COORD_MAX,
        &format!("{what}.direction"),
        warnings,
    );
}

pub(crate) fn clamp_shadow_resolution_warn(
    v: f64,
    what: &str,
    warnings: &mut Vec<String>,
) -> Option<u32> {
    if !v.is_finite() || v < 0.0 {
        warnings.push(format!(
            "{what}.shadowResolution ({v}) is invalid; using automatic (1024)"
        ));
        return None;
    }
    if v == 0.0 {
        return None;
    }
    let clamped = clamp_warn(
        v,
        256.0,
        4096.0,
        &format!("{what}.shadowResolution"),
        warnings,
    );
    Some(clamped.round() as u32)
}
