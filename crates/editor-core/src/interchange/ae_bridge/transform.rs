use super::AeImportReport;
use super::keyframes::{
    convert_property_keyframes, convert_vector_component_keyframes, import_property_expression,
};
use super::schema::AeLayer;
use super::values::{value_as_f64, value_as_vec3};
use crate::keyframes::ItemKeyframes;
use crate::project::types::Transform3D;
use crate::transforms::TransformProperties;
use editor_types::property::PropertyId;

#[allow(clippy::too_many_arguments)]
pub(super) fn convert_transform(
    ae_layer: &AeLayer,
    comp_w: f64,
    comp_h: f64,
    src_w: f64,
    src_h: f64,
    from: i64,
    fps: f64,
    layer_id: &str,
    track_id: &str,
    item_kf: &mut ItemKeyframes,
    report: &mut AeImportReport,
) -> (TransformProperties, Transform3D) {
    let pos = ae_layer
        .transform
        .position
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
        .unwrap_or([comp_w * 0.5, comp_h * 0.5, 0.0]);
    let anchor = ae_layer
        .transform
        .anchor_point
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
        .unwrap_or([src_w * 0.5, src_h * 0.5, 0.0]);
    let scale = ae_layer
        .transform
        .scale
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
        .unwrap_or([100.0, 100.0, 100.0]);
    let rot_z = ae_layer
        .transform
        .z_rotation
        .as_ref()
        .or(ae_layer.transform.rotation.as_ref())
        .and_then(|p| value_as_f64(p.value.as_ref()))
        .unwrap_or(0.0);
    let rot_x = ae_layer
        .transform
        .x_rotation
        .as_ref()
        .and_then(|p| value_as_f64(p.value.as_ref()))
        .unwrap_or(0.0);
    let rot_y = ae_layer
        .transform
        .y_rotation
        .as_ref()
        .and_then(|p| value_as_f64(p.value.as_ref()))
        .unwrap_or(0.0);
    let orient = ae_layer
        .transform
        .orientation
        .as_ref()
        .and_then(|p| value_as_vec3(p.value.as_ref()))
        .unwrap_or([0.0, 0.0, 0.0]);
    let opacity = ae_layer
        .transform
        .opacity
        .as_ref()
        .and_then(|p| value_as_f64(p.value.as_ref()))
        .map(|v| (v / 100.0).clamp(0.0, 1.0))
        .unwrap_or(1.0);

    // AE position is top-left `[0..comp_w, 0..comp_h]`; video-editor is comp-centered.
    let centered_x = pos[0] - comp_w * 0.5;
    let centered_y = pos[1] - comp_h * 0.5;
    let scaled_w = (src_w * (scale[0] / 100.0).abs()).max(1.0);
    let scaled_h = (src_h * (scale[1] / 100.0).abs()).max(1.0);

    let transform_2d = TransformProperties {
        x: Some(centered_x),
        y: Some(centered_y),
        width: Some(scaled_w),
        height: Some(scaled_h),
        anchor_x: Some(anchor[0]),
        anchor_y: Some(anchor[1]),
        rotation: Some(rot_z),
        flip_horizontal: scale[0] < 0.0,
        flip_vertical: scale[1] < 0.0,
        opacity: Some(opacity),
        corner_radius: None,
        aspect_ratio_locked: None,
    };

    // `Transform3D.anchor` is center-relative (`[0, 0, 0]` = layer center), whereas AE anchorPoint
    // is layer top-left (`[src_w * 0.5, src_h * 0.5, 0]` = layer center).
    let anchor_3d = [anchor[0] - src_w * 0.5, anchor[1] - src_h * 0.5, anchor[2]];
    let transform_3d = if ae_layer.three_d_layer {
        Transform3D {
            position: [centered_x, centered_y, pos[2]],
            scale,
            anchor: anchor_3d,
            rotation: [rot_x, rot_y, rot_z],
            orientation: orient,
            is_3d: true,
        }
    } else {
        Transform3D::default()
    };

    if let Some(prop) = &ae_layer.transform.position {
        if let Some(lane_x) = convert_vector_component_keyframes(
            PropertyId::X,
            prop,
            0,
            from,
            fps,
            -comp_w * 0.5,
            1.0,
        ) {
            report.keyframes_imported += lane_x.keyframes.len();
            item_kf.lanes.push(lane_x);
        }
        if let Some(lane_y) = convert_vector_component_keyframes(
            PropertyId::Y,
            prop,
            1,
            from,
            fps,
            -comp_h * 0.5,
            1.0,
        ) {
            report.keyframes_imported += lane_y.keyframes.len();
            item_kf.lanes.push(lane_y);
        }
        if ae_layer.three_d_layer
            && let Some(lane_z) =
                convert_vector_component_keyframes(PropertyId::Z, prop, 2, from, fps, 0.0, 1.0)
        {
            report.keyframes_imported += lane_z.keyframes.len();
            item_kf.lanes.push(lane_z);
        }
        import_property_expression(
            PropertyId::Position,
            prop,
            layer_id,
            track_id,
            item_kf,
            report,
        );
    }

    if let Some(prop) = &ae_layer.transform.scale {
        if let Some(lx) =
            convert_vector_component_keyframes(PropertyId::ScaleX, prop, 0, from, fps, 0.0, 1.0)
        {
            report.keyframes_imported += lx.keyframes.len();
            item_kf.lanes.push(lx);
        }
        if let Some(ly) =
            convert_vector_component_keyframes(PropertyId::ScaleY, prop, 1, from, fps, 0.0, 1.0)
        {
            report.keyframes_imported += ly.keyframes.len();
            item_kf.lanes.push(ly);
        }
        if ae_layer.three_d_layer
            && let Some(lz) =
                convert_vector_component_keyframes(PropertyId::ScaleZ, prop, 2, from, fps, 0.0, 1.0)
        {
            report.keyframes_imported += lz.keyframes.len();
            item_kf.lanes.push(lz);
        }
        import_property_expression(PropertyId::Scale, prop, layer_id, track_id, item_kf, report);
    }

    if let Some(prop) = ae_layer
        .transform
        .z_rotation
        .as_ref()
        .or(ae_layer.transform.rotation.as_ref())
    {
        let pid = if ae_layer.three_d_layer {
            PropertyId::RotationZ
        } else {
            PropertyId::Rotation
        };
        if let Some(lane) = convert_property_keyframes(pid.clone(), prop, from, fps, None, None) {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
        import_property_expression(pid, prop, layer_id, track_id, item_kf, report);
    }
    if ae_layer.three_d_layer {
        if let Some(prop) = &ae_layer.transform.x_rotation {
            if let Some(lane) =
                convert_property_keyframes(PropertyId::RotationX, prop, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
            import_property_expression(
                PropertyId::RotationX,
                prop,
                layer_id,
                track_id,
                item_kf,
                report,
            );
        }
        if let Some(prop) = &ae_layer.transform.y_rotation {
            if let Some(lane) =
                convert_property_keyframes(PropertyId::RotationY, prop, from, fps, None, None)
            {
                report.keyframes_imported += lane.keyframes.len();
                item_kf.lanes.push(lane);
            }
            import_property_expression(
                PropertyId::RotationY,
                prop,
                layer_id,
                track_id,
                item_kf,
                report,
            );
        }
    }

    if let Some(prop) = &ae_layer.transform.opacity {
        if let Some(lane) =
            convert_property_keyframes(PropertyId::Opacity, prop, from, fps, Some(0.01), None)
        {
            report.keyframes_imported += lane.keyframes.len();
            item_kf.lanes.push(lane);
        }
        import_property_expression(
            PropertyId::Opacity,
            prop,
            layer_id,
            track_id,
            item_kf,
            report,
        );
    }

    (transform_2d, transform_3d)
}
