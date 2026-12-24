//! Stored values of the properties only the 3D scene has: a layer's depth, scale and rotation, and
//! a camera's rotation, lens and depth of field. `graph` lays their keyframes on top.

use crate::graph::Scope;
use crate::project::{Camera3D, Layer, Light3D};
use editor_types::property::PropertyId;

/// The value `property` has without keyframes on the layer, camera or light `id`, if it is a 3D one.
pub(crate) fn stored(scope: &Scope<'_>, id: &str, property: &PropertyId) -> Option<f64> {
    if let Some(camera) = scope.timeline.camera(id) {
        return camera_value(camera, property, scope.logical.0);
    }
    if let Some(light) = scope.timeline.light(id) {
        return light_value(light, property);
    }
    layer_value(scope.timeline.layer(id)?, property)
}

fn light_value(light: &Light3D, property: &PropertyId) -> Option<f64> {
    Some(match property {
        PropertyId::Z => light.position[2],
        PropertyId::LightIntensity => light.intensity,
        PropertyId::LightConeAngle => light.cone_angle_deg,
        PropertyId::LightConeFeather => light.cone_feather,
        PropertyId::LightTargetX => light.target[0],
        PropertyId::LightTargetY => light.target[1],
        PropertyId::LightTargetZ => light.target[2],
        PropertyId::LightDirectionX => light.direction[0],
        PropertyId::LightDirectionY => light.direction[1],
        PropertyId::LightDirectionZ => light.direction[2],
        _ => return None,
    })
}

fn layer_value(layer: &Layer, property: &PropertyId) -> Option<f64> {
    let t = &layer.transform_3d;
    Some(match property {
        PropertyId::Z => t.position[2],
        PropertyId::ScaleX => t.scale[0],
        PropertyId::ScaleY => t.scale[1],
        PropertyId::ScaleZ => t.scale[2],
        PropertyId::AnchorZ => t.anchor[2],
        PropertyId::RotationX => t.rotation[0],
        PropertyId::RotationY => t.rotation[1],
        // The renderer turns by the flat rotation where the 3D one is zero.
        PropertyId::RotationZ if t.rotation[2] == 0.0 => layer
            .transform
            .and_then(|flat| flat.rotation)
            .unwrap_or(0.0),
        PropertyId::RotationZ => t.rotation[2],
        _ => return None,
    })
}

fn camera_value(camera: &Camera3D, property: &PropertyId, canvas_width: f64) -> Option<f64> {
    Some(match property {
        PropertyId::Z => camera.position[2],
        PropertyId::RotationX => camera.rotation[0],
        PropertyId::RotationY => camera.rotation[1],
        PropertyId::RotationZ => camera.rotation[2],
        PropertyId::CameraZoom => crate::scene3d_camera::camera_zoom_px(camera, canvas_width),
        PropertyId::CameraFocusDistance => camera.dof.focus_distance,
        PropertyId::CameraAperture => camera.dof.aperture,
        PropertyId::CameraBlurLevel => camera.dof.blur_level,
        PropertyId::PointOfInterestX => camera.point_of_interest[0],
        PropertyId::PointOfInterestY => camera.point_of_interest[1],
        PropertyId::PointOfInterestZ => camera.point_of_interest[2],
        _ => return None,
    })
}

/// Stores a value of a camera that no keyframe holds.
pub(crate) fn store_camera_value(
    camera: &mut Camera3D,
    property: &PropertyId,
    value: f64,
    canvas_width: f64,
) {
    match property {
        PropertyId::X => camera.position[0] = value,
        PropertyId::Y => camera.position[1] = value,
        PropertyId::Z => camera.position[2] = value,
        PropertyId::RotationX => camera.rotation[0] = value,
        PropertyId::RotationY => camera.rotation[1] = value,
        PropertyId::RotationZ => camera.rotation[2] = value,
        PropertyId::PointOfInterestX => camera.point_of_interest[0] = value,
        PropertyId::PointOfInterestY => camera.point_of_interest[1] = value,
        PropertyId::PointOfInterestZ => camera.point_of_interest[2] = value,
        PropertyId::CameraFocusDistance => camera.dof.focus_distance = value,
        PropertyId::CameraAperture => camera.dof.aperture = value,
        PropertyId::CameraBlurLevel => camera.dof.blur_level = value,
        PropertyId::CameraZoom => {
            // A camera without a zoom of its own keeps one that follows its lens and the canvas.
            let lens = value * camera.film_size_mm / canvas_width.max(1.0);
            if camera.zoom_px.is_some() || lens < 1.0 {
                camera.zoom_px = Some(value);
            }
            camera.focal_length_mm = lens;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use crate::compose::Scene;
    use crate::graph;
    use crate::project::{Project, SCHEMA_VERSION};
    use crate::property_registry::PropertyRegistry;

    fn value(project: &Project, id: &str, property: &str, frame: f64) -> Option<f64> {
        let scene = Scene::root(project);
        let property = PropertyRegistry::parse_id(property).expect("known property");
        graph::property_value(&scene, id, &property, frame, scene.fps)
            .ok()?
            .as_scalar()
    }

    #[test]
    fn three_d_properties_answer_with_the_stored_value_and_with_eased_keyframes() {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1800, "height": 1000, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [
                        {{"id": "card", "type": "shape", "trackId": "t0", "from": 10, "durationInFrames": 90, "shapeType": "rectangle",
                          "transform3d": {{"is3d": true, "position": [0, 0, 40], "scale": [100, 50, 100], "rotation": [0, 15, 0]}}}}
                    ],
                    "cameras": [{{"id": "eye", "from": 0, "durationInFrames": 100, "position": [0, -120, -900], "focalLengthMm": 36, "filmSizeMm": 36}}],
                    "transitions": [],
                    "keyframes": [
                        {{"itemId": "eye", "lanes": [{{"property": "z", "keyframes": [
                            {{"frame": 0, "value": -900, "easing": "linear"}},
                            {{"frame": 60, "value": -300, "easing": "linear"}}
                        ]}}]}},
                        {{"itemId": "card", "lanes": [{{"property": "scaleY", "keyframes": [
                            {{"frame": 0, "value": 0, "easing": "linear"}},
                            {{"frame": 20, "value": 100, "easing": "linear"}}
                        ]}}]}}
                    ]
                }}
            }}"#
        );
        let project = Project::parse(&json).expect("parse");
        assert_eq!(value(&project, "eye", "z", 30.0), Some(-600.0));
        assert_eq!(value(&project, "eye", "y", 30.0), Some(-120.0));
        assert_eq!(value(&project, "eye", "cameraZoom", 30.0), Some(1800.0));
        assert_eq!(value(&project, "eye", "rotationX", 30.0), Some(0.0));
        assert_eq!(value(&project, "card", "z", 0.0), Some(40.0));
        assert_eq!(value(&project, "card", "rotationY", 0.0), Some(15.0));
        // Lane frames count from the layer's start.
        assert_eq!(value(&project, "card", "scaleY", 20.0), Some(50.0));
        assert_eq!(value(&project, "card", "cameraZoom", 0.0), None);
    }
}
