use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeBridgeDoc {
    pub(super) ae_bridge_version: String,
    #[serde(default)]
    pub(super) after_effects_version: String,
    #[serde(default)]
    pub(super) project_name: String,
    #[serde(default)]
    pub(super) active_comp_id: Option<String>,
    #[serde(default)]
    pub(super) compositions: Vec<AeComp>,
    #[serde(default)]
    pub(super) unsupported_effects: Vec<AeTopLevelUnsupportedEffect>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeTopLevelUnsupportedEffect {
    #[serde(default)]
    pub(super) comp_name: String,
    #[serde(default)]
    pub(super) layer_index: i64,
    #[serde(default)]
    pub(super) layer_name: String,
    #[serde(default)]
    pub(super) effect_name: String,
    #[serde(default)]
    pub(super) match_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeComp {
    pub(super) id: String,
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) width: u32,
    #[serde(default)]
    pub(super) height: u32,
    #[serde(default)]
    pub(super) fps: f64,
    #[serde(default)]
    pub(super) duration: f64,
    #[serde(default)]
    pub(super) background_color: Option<Vec<f64>>,
    #[serde(default)]
    pub(super) markers: Vec<AeMarker>,
    #[serde(default)]
    pub(super) layers: Vec<AeLayer>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeMarker {
    #[serde(default)]
    pub(super) time: f64,
    #[serde(default)]
    pub(super) duration: f64,
    #[serde(default)]
    pub(super) comment: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeLayer {
    #[serde(default)]
    pub(super) id: String,
    #[serde(default)]
    pub(super) index: i64,
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) kind: String,
    #[serde(default = "default_true")]
    pub(super) enabled: bool,
    #[serde(default)]
    pub(super) three_d_layer: bool,
    #[serde(default)]
    pub(super) guide_layer: bool,
    #[serde(default)]
    pub(super) collapse_transformations: bool,
    #[serde(default)]
    pub(super) blending_mode: String,
    #[serde(default)]
    pub(super) in_point: f64,
    #[serde(default)]
    pub(super) out_point: f64,
    #[serde(default)]
    pub(super) start_time: f64,
    #[serde(default = "default_stretch")]
    pub(super) stretch: f64,
    #[serde(default)]
    pub(super) parent_index: Option<i64>,
    #[serde(default)]
    pub(super) track_matte_type: String,
    #[serde(default)]
    pub(super) auto_orient: String,
    #[serde(default)]
    pub(super) source: AeSource,
    #[serde(default)]
    pub(super) transform: AeTransform,
    #[serde(default)]
    pub(super) masks: Vec<AeMask>,
    #[serde(default)]
    pub(super) text: Option<AeTextData>,
    #[serde(default)]
    pub(super) shape: Option<AeShapeData>,
    #[serde(default)]
    pub(super) camera: Option<AeCameraData>,
    #[serde(default)]
    pub(super) light: Option<AeLightData>,
    #[serde(default)]
    pub(super) effects: Vec<AeEffectRecord>,
    #[serde(default)]
    pub(super) expression_controls: Vec<AeExpressionControl>,
}

fn default_true() -> bool {
    true
}

fn default_stretch() -> f64 {
    100.0
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeSource {
    #[serde(default)]
    pub(super) footage_path: String,
    #[serde(default)]
    pub(super) is_still: bool,
    #[serde(default)]
    pub(super) precomp_id: Option<String>,
    #[serde(default)]
    pub(super) solid_color: Option<Vec<f64>>,
    #[serde(default)]
    pub(super) width: Option<f64>,
    #[serde(default)]
    pub(super) height: Option<f64>,
    #[serde(default)]
    pub(super) has_video: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeTransform {
    #[serde(default)]
    pub(super) anchor_point: Option<AeProperty>,
    #[serde(default)]
    pub(super) position: Option<AeProperty>,
    #[serde(default)]
    pub(super) scale: Option<AeProperty>,
    #[serde(default)]
    pub(super) rotation: Option<AeProperty>,
    #[serde(default)]
    pub(super) x_rotation: Option<AeProperty>,
    #[serde(default)]
    pub(super) y_rotation: Option<AeProperty>,
    #[serde(default)]
    pub(super) z_rotation: Option<AeProperty>,
    #[serde(default)]
    pub(super) orientation: Option<AeProperty>,
    #[serde(default)]
    pub(super) opacity: Option<AeProperty>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeProperty {
    #[serde(default)]
    pub(super) value: Option<Value>,
    #[serde(default)]
    pub(super) expression: Option<String>,
    #[serde(default)]
    pub(super) expression_enabled: bool,
    #[serde(default)]
    pub(super) keyframes: Vec<AeKeyframe>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeKeyframe {
    #[serde(default)]
    pub(super) time: f64,
    #[serde(default)]
    pub(super) value: Value,
    #[serde(default)]
    pub(super) in_type: String,
    #[serde(default)]
    pub(super) out_type: String,
    #[serde(default)]
    pub(super) in_ease: Vec<AeEase>,
    #[serde(default)]
    pub(super) out_ease: Vec<AeEase>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeEase {
    #[serde(default)]
    pub(super) speed: f64,
    #[serde(default)]
    pub(super) influence: f64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AePath {
    #[serde(default)]
    pub(super) vertices: Vec<Vec<f64>>,
    #[serde(default)]
    pub(super) in_tangents: Vec<Vec<f64>>,
    #[serde(default)]
    pub(super) out_tangents: Vec<Vec<f64>>,
    #[serde(default = "default_true")]
    pub(super) closed: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeMask {
    #[serde(default)]
    pub(super) mode: String,
    #[serde(default)]
    pub(super) inverted: bool,
    #[serde(default)]
    pub(super) path: Option<AePath>,
    #[serde(default)]
    pub(super) opacity: Option<AeProperty>,
    #[serde(default)]
    pub(super) feather: Option<AeProperty>,
    #[serde(default)]
    pub(super) expansion: Option<AeProperty>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeTextData {
    #[serde(default)]
    pub(super) source_text: AeSourceText,
    #[serde(default)]
    pub(super) animators: Vec<AeTextAnimator>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeSourceText {
    #[serde(default)]
    pub(super) text: String,
    #[serde(default)]
    pub(super) font: String,
    #[serde(default)]
    pub(super) font_size: f64,
    #[serde(default)]
    pub(super) fill_color: Option<Vec<f64>>,
    #[serde(default)]
    pub(super) stroke_color: Option<Vec<f64>>,
    #[serde(default)]
    pub(super) stroke_width: f64,
    #[serde(default)]
    pub(super) justification: String,
    #[serde(default)]
    pub(super) tracking: f64,
    #[serde(default)]
    pub(super) leading: Option<f64>,
    #[serde(default)]
    pub(super) expression: Option<String>,
    #[serde(default)]
    pub(super) expression_enabled: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeTextAnimator {
    #[serde(default)]
    pub(super) name: String,
    #[serde(default = "default_true")]
    pub(super) enabled: bool,
    #[serde(default)]
    pub(super) properties: AeTextAnimatorProps,
    #[serde(default)]
    pub(super) selectors: Vec<AeTextRangeSelector>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeTextAnimatorProps {
    #[serde(default)]
    pub(super) position: Option<AeProperty>,
    #[serde(default)]
    pub(super) scale: Option<AeProperty>,
    #[serde(default)]
    pub(super) rotation: Option<AeProperty>,
    #[serde(default)]
    pub(super) tracking: Option<AeProperty>,
    #[serde(default)]
    pub(super) opacity: Option<AeProperty>,
    #[serde(default)]
    pub(super) fill_color: Option<AeProperty>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeTextRangeSelector {
    #[serde(default)]
    pub(super) start: Option<AeProperty>,
    #[serde(default)]
    pub(super) end: Option<AeProperty>,
    #[serde(default)]
    pub(super) offset: Option<AeProperty>,
    #[serde(default)]
    pub(super) units: String,
    #[serde(default)]
    pub(super) based_on: String,
    #[serde(default)]
    pub(super) shape: String,
    #[serde(default)]
    pub(super) smoothness: Option<f64>,
    #[serde(default)]
    pub(super) ease_high: Option<f64>,
    #[serde(default)]
    pub(super) ease_low: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeShapeData {
    #[serde(default)]
    pub(super) shape_kind: String,
    #[serde(default)]
    pub(super) fill_color: Option<Vec<f64>>,
    #[serde(default)]
    pub(super) stroke_color: Option<Vec<f64>>,
    #[serde(default)]
    pub(super) stroke_width: f64,
    #[serde(default)]
    pub(super) corner_radius: f64,
    #[serde(default)]
    pub(super) size: Option<Vec<f64>>,
    #[serde(default)]
    pub(super) path: Option<AePath>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeCameraData {
    #[serde(default)]
    pub(super) mode: String,
    #[serde(default)]
    pub(super) point_of_interest: Option<AeProperty>,
    #[serde(default)]
    pub(super) zoom: Option<AeProperty>,
    #[serde(default)]
    pub(super) focal_length: Option<f64>,
    #[serde(default)]
    pub(super) depth_of_field: Option<AeProperty>,
    #[serde(default)]
    pub(super) focus_distance: Option<AeProperty>,
    #[serde(default)]
    pub(super) aperture: Option<AeProperty>,
    #[serde(default)]
    pub(super) blur_level: Option<AeProperty>,
    #[serde(default)]
    pub(super) film_size_mm: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeLightData {
    #[serde(default)]
    pub(super) light_type: String,
    #[serde(default)]
    pub(super) point_of_interest: Option<AeProperty>,
    #[serde(default)]
    pub(super) intensity: Option<AeProperty>,
    #[serde(default)]
    pub(super) color: Option<AeProperty>,
    #[serde(default)]
    pub(super) cone_angle: Option<AeProperty>,
    #[serde(default)]
    pub(super) cone_feather: Option<AeProperty>,
    #[serde(default)]
    pub(super) falloff: Option<AeProperty>,
    #[serde(default)]
    pub(super) radius: Option<AeProperty>,
    #[serde(default)]
    pub(super) falloff_distance: Option<AeProperty>,
    #[serde(default)]
    pub(super) casts_shadows: Option<AeProperty>,
    #[serde(default)]
    pub(super) shadow_darkness: Option<AeProperty>,
    #[serde(default)]
    pub(super) shadow_diffusion: Option<AeProperty>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeEffectRecord {
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) match_name: String,
    #[serde(default = "default_true")]
    pub(super) enabled: bool,
    #[serde(default)]
    pub(super) is_expression_control: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AeExpressionControl {
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) kind: String,
    #[serde(default = "default_true")]
    pub(super) enabled: bool,
    #[serde(default)]
    pub(super) property: Option<AeProperty>,
}
