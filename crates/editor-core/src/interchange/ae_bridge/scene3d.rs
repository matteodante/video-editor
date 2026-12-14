use super::AeImportReport;
use super::keyframes::{
    convert_property_keyframes, convert_vector_component_keyframes, import_property_expression,
};
use super::schema::AeLayer;
use super::values::{value_as_bool, value_as_f64, value_as_vec3};
use crate::keyframes::ItemKeyframes;
use crate::project::types::{
    Camera3D, CameraDepthOfField, CameraNodeMode, Light3D, Light3DKind, LightFalloff,
};
use editor_types::property::PropertyId;

#[allow(clippy::too_many_arguments)]
pub(super) fn convert_camera_layer(
    ae_layer: &AeLayer,
    layer_id: &str,
    track_id: &str,
    from: i64,
    duration_in_frames: i64,
    comp_w: f64,
    comp_h: f64,
    fps: f64,
    parent_id: Option<String>,
    item_kf: &mut ItemKeyframes,
    report: &mut AeImportReport,
) -> Camera3D {
    let mut cam = Camera3D::with_defaults(layer_id, track_id, from, duration_in_frames, comp_w);
    if !ae_layer.name.trim().is_empty() {
        cam.name = ae_layer.name.clone();
    }
    cam.enabled = ae_layer.enabled;
    cam.parent_id = parent_id;

    if let Some(pos) = ae_layer
        .transform
        .position
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
    {
        cam.position = [pos[0] - comp_w * 0.5, pos[1] - comp_h * 0.5, pos[2]];
    }
    if let Some(orient) = ae_layer
        .transform
        .orientation
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
    {
        cam.orientation = orient;
    }
    cam.rotation = [
        ae_layer
            .transform
            .x_rotation
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .unwrap_or(0.0),
        ae_layer
            .transform
            .y_rotation
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .unwrap_or(0.0),
        ae_layer
            .transform
            .z_rotation
            .as_ref()
            .or(ae_layer.transform.rotation.as_ref())
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .unwrap_or(0.0),
    ];

    if let Some(c) = &ae_layer.camera {
        cam.mode = CameraNodeMode::from_str_id(&c.mode).unwrap_or(CameraNodeMode::TwoNode);
        if let Some(film) = c.film_size_mm.filter(|v| v.is_finite() && *v > 0.0) {
            cam.film_size_mm = film;
        }
        if let Some(poi) = c
            .point_of_interest
            .as_ref()
            .and_then(|p| value_as_vec3(p.value.as_ref()))
        {
            cam.point_of_interest = [poi[0] - comp_w * 0.5, poi[1] - comp_h * 0.5, poi[2]];
        }
        if let Some(zoom) = c
            .zoom
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .filter(|v| v.is_finite() && *v > 0.0)
        {
            cam.zoom_px = Some(zoom);
            cam.focal_length_mm = (zoom * cam.film_size_mm) / comp_w.max(1.0);
        } else if let Some(fl) = c.focal_length.filter(|v| v.is_finite() && *v > 0.0) {
            cam.focal_length_mm = fl;
        }
        let dof_enabled = c
            .depth_of_field
            .as_ref()
            .and_then(|p| value_as_bool(p.value.as_ref()))
            .unwrap_or(false);
        let focus_distance = c
            .focus_distance
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(cam.dof.focus_distance);
        let aperture = c
            .aperture
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .filter(|v| v.is_finite() && *v >= 0.0)
            .unwrap_or(cam.dof.aperture);
        let blur_level = c
            .blur_level
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
            .map(|v| (v / 100.0).max(0.0))
            .unwrap_or(1.0);
        cam.dof = CameraDepthOfField {
            enabled: dof_enabled,
            focus_distance,
            aperture,
            blur_level,
            f_stop: cam.dof.f_stop,
        };

        if let Some(zoom_prop) = &c.zoom {
            if let Some(lane) =
                convert_property_keyframes(PropertyId::CameraZoom, zoom_prop, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
            import_property_expression(
                PropertyId::CameraZoom,
                zoom_prop,
                layer_id,
                track_id,
                item_kf,
                report,
            );
        }
        if let Some(fd_prop) = &c.focus_distance
            && let Some(lane) = convert_property_keyframes(
                PropertyId::CameraFocusDistance,
                fd_prop,
                from,
                fps,
                None,
                None,
            )
        {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
        if let Some(ap_prop) = &c.aperture
            && let Some(lane) = convert_property_keyframes(
                PropertyId::CameraAperture,
                ap_prop,
                from,
                fps,
                None,
                None,
            )
        {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
    }

    if let Some(pos_prop) = &ae_layer.transform.position {
        for (axis, pid, offset) in [
            (0usize, PropertyId::X, -comp_w * 0.5),
            (1usize, PropertyId::Y, -comp_h * 0.5),
            (2usize, PropertyId::Z, 0.0),
        ] {
            if let Some(lane) =
                convert_vector_component_keyframes(pid, pos_prop, axis, from, fps, offset, 1.0)
            {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
        }
    }

    cam
}

#[allow(clippy::too_many_arguments)]
pub(super) fn convert_light_layer(
    ae_layer: &AeLayer,
    layer_id: &str,
    track_id: &str,
    from: i64,
    duration_in_frames: i64,
    comp_w: f64,
    comp_h: f64,
    fps: f64,
    parent_id: Option<String>,
    item_kf: &mut ItemKeyframes,
    report: &mut AeImportReport,
) -> Light3D {
    let kind = ae_layer
        .light
        .as_ref()
        .and_then(|l| Light3DKind::from_str_id(&l.light_type))
        .unwrap_or(Light3DKind::Spot);
    let mut light = Light3D::with_defaults(layer_id, track_id, from, duration_in_frames, kind);
    if !ae_layer.name.trim().is_empty() {
        light.name = ae_layer.name.clone();
    }
    light.enabled = ae_layer.enabled;
    light.parent_id = parent_id;

    if let Some(pos) = ae_layer
        .transform
        .position
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
    {
        light.position = [pos[0] - comp_w * 0.5, pos[1] - comp_h * 0.5, pos[2]];
    }

    if let Some(l) = &ae_layer.light {
        if let Some(poi) = l
            .point_of_interest
            .as_ref()
            .and_then(|p| value_as_vec3(p.value.as_ref()))
        {
            light.target = [poi[0] - comp_w * 0.5, poi[1] - comp_h * 0.5, poi[2]];
            let dx = light.target[0] - light.position[0];
            let dy = light.target[1] - light.position[1];
            let dz = light.target[2] - light.position[2];
            let len = (dx * dx + dy * dy + dz * dz).sqrt();
            if len > 1e-6 {
                light.direction = [dx / len, dy / len, dz / len];
            }
        }
        if let Some(col) = l
            .color
            .as_ref()
            .and_then(|p| value_as_vec3(p.value.as_ref()))
        {
            light.color = [
                col[0].clamp(0.0, 1.0),
                col[1].clamp(0.0, 1.0),
                col[2].clamp(0.0, 1.0),
            ];
        }
        if let Some(intensity_pct) = l
            .intensity
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.intensity = (intensity_pct / 100.0).max(0.0);
        }
        if let Some(ca) = l
            .cone_angle
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.cone_angle_deg = ca.clamp(1.0, 179.0);
        }
        if let Some(cf) = l
            .cone_feather
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.cone_feather = (cf / 100.0).clamp(0.0, 1.0);
        }
        if let Some(rad) = l
            .radius
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.radius = rad.max(0.0);
        }
        if let Some(fd) = l
            .falloff_distance
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.falloff_distance = fd.max(1.0);
        }
        if let Some(fo_val) = l.falloff.as_ref().and_then(|p| p.value.as_ref()) {
            light.falloff = match fo_val.as_i64() {
                Some(1) => LightFalloff::None,
                Some(2) => LightFalloff::Smooth,
                Some(3) => LightFalloff::InverseSquareClamped,
                _ => fo_val
                    .as_str()
                    .and_then(LightFalloff::from_str_id)
                    .unwrap_or(LightFalloff::Smooth),
            };
        }
        if let Some(cs) = l
            .casts_shadows
            .as_ref()
            .and_then(|p| value_as_bool(p.value.as_ref()))
        {
            light.casts_shadows = cs && kind.supports_shadows();
        }
        if let Some(sd) = l
            .shadow_darkness
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.shadow_darkness = (sd / 100.0).clamp(0.0, 1.0);
        }
        if let Some(sdiff) = l
            .shadow_diffusion
            .as_ref()
            .and_then(|p| value_as_f64(p.value.as_ref()))
        {
            light.shadow_diffusion = sdiff.max(0.0);
        }

        if let Some(int_prop) = &l.intensity {
            if let Some(lane) = convert_property_keyframes(
                PropertyId::LightIntensity,
                int_prop,
                from,
                fps,
                Some(0.01),
                None,
            ) {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
            import_property_expression(
                PropertyId::LightIntensity,
                int_prop,
                layer_id,
                track_id,
                item_kf,
                report,
            );
        }
        if let Some(ca_prop) = &l.cone_angle
            && let Some(lane) = convert_property_keyframes(
                PropertyId::LightConeAngle,
                ca_prop,
                from,
                fps,
                None,
                None,
            )
        {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
    }

    light
}
