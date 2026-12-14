//! Pure-Rust After Effects ExtendScript bridge JSON importer (`aeBridgeVersion: "1.0"`).
//!
//! Translates compositions exported by `scripts/ae-export-bridge.jsx` into canonical `2.1`
//! [`Project`] documents — including 2D & 3D layers, Nulls, Adjustment layers, Solids, Shapes,
//! Text + stacked Text Animators, nested precompositions with `collapseTransformations`,
//! closed Bezier masks, keyframes with cubic Bezier ease/hold interpolation, 1-node & 2-node
//! `Camera3D`, `Light3D` (Point, Spot, Directional, Ambient), Expression Controls, and
//! AE expressions — while emitting a structured [`AeImportReport`] listing imported counts and
//! explicit warnings for unsupported third-party AE effects/plugins.

mod composition;
mod content;
mod keyframes;
mod scene3d;
mod schema;
#[cfg(test)]
mod tests;
mod transform;
mod values;

use std::collections::{BTreeMap, HashMap};

use crate::interchange::{
    DEFAULT_FPS, DEFAULT_HEIGHT, DEFAULT_WIDTH, ImportedProject, InterchangeError,
    InterchangeFormat, InterchangeOptions, InterchangeResult, InterchangeWarning,
    MAX_INTERCHANGE_INPUT_BYTES, sanitize_fps,
};
use crate::project::WorkingFormat;
use crate::project::types::{Composition, Project};
use composition::convert_composition;
use schema::AeBridgeDoc;
use serde::{Deserialize, Serialize};
use values::rgb_from_unit_vec;

/// Supported After Effects ExtendScript bridge schema version.
pub const AE_BRIDGE_VERSION: &str = "1.0";

const MAX_COMPOSITIONS: usize = 512;

/// One unsupported third-party or unmapped AE effect/plugin recorded during import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AeUnsupportedEffect {
    pub comp_name: String,
    pub layer_id: String,
    pub layer_name: String,
    pub effect_name: String,
    pub match_name: String,
}

/// Structured summary report returned alongside an imported After Effects bridge project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AeImportReport {
    pub project_name: String,
    pub ae_bridge_version: String,
    pub after_effects_version: String,
    pub compositions_imported: usize,
    pub layers_imported: usize,
    pub layers_3d: usize,
    pub null_layers: usize,
    pub text_layers: usize,
    pub shape_layers: usize,
    pub adjustment_layers: usize,
    pub masks_imported: usize,
    pub cameras_imported: usize,
    pub lights_imported: usize,
    pub keyframes_imported: usize,
    pub expressions_imported: usize,
    pub expression_controls_imported: usize,
    pub unsupported_effects: Vec<AeUnsupportedEffect>,
    pub warnings: Vec<InterchangeWarning>,
}

/// Complete output of [`import_ae_bridge_json`], pairing the canonical [`ImportedProject`] with
/// its structured [`AeImportReport`].
#[derive(Clone, Debug, PartialEq)]
pub struct AeImportOutput {
    pub imported: ImportedProject,
    pub report: AeImportReport,
}

/// Imports an After Effects ExtendScript bridge JSON payload (`aeBridgeVersion: "1.0"`)
/// into a canonical `2.1` [`ImportedProject`] plus a structured [`AeImportReport`].
pub fn import_ae_bridge_json(
    json_text: &str,
    options: &InterchangeOptions,
) -> Result<AeImportOutput, InterchangeError> {
    if json_text.len() > MAX_INTERCHANGE_INPUT_BYTES {
        return Err(InterchangeError::new(
            InterchangeFormat::AeBridge,
            format!(
                "input size {} exceeds maximum allowed {} bytes",
                json_text.len(),
                MAX_INTERCHANGE_INPUT_BYTES
            ),
        ));
    }
    let doc: AeBridgeDoc = serde_json::from_str(json_text).map_err(|e| {
        InterchangeError::new(
            InterchangeFormat::AeBridge,
            format!("parse AE bridge JSON: {e}"),
        )
    })?;

    if doc.ae_bridge_version.trim() != AE_BRIDGE_VERSION {
        return Err(InterchangeError::new(
            InterchangeFormat::AeBridge,
            format!(
                "unsupported aeBridgeVersion {:?} (expected {:?})",
                doc.ae_bridge_version, AE_BRIDGE_VERSION
            ),
        ));
    }
    if doc.compositions.is_empty() {
        return Err(InterchangeError::new(
            InterchangeFormat::AeBridge,
            "AE bridge JSON contains no compositions",
        ));
    }
    if doc.compositions.len() > MAX_COMPOSITIONS {
        return Err(InterchangeError::new(
            InterchangeFormat::AeBridge,
            format!(
                "composition count {} exceeds cap {MAX_COMPOSITIONS}",
                doc.compositions.len()
            ),
        ));
    }

    let active_idx = doc
        .active_comp_id
        .as_deref()
        .and_then(|id| doc.compositions.iter().position(|c| c.id == id))
        .unwrap_or(0);
    let active_comp = &doc.compositions[active_idx];

    let project_name = options
        .name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let n = doc.project_name.trim();
            if n.is_empty() {
                None
            } else {
                Some(n.to_owned())
            }
        })
        .unwrap_or_else(|| {
            if active_comp.name.trim().is_empty() {
                "Imported AE Composition".into()
            } else {
                active_comp.name.clone()
            }
        });

    let mut report = AeImportReport {
        project_name: project_name.clone(),
        ae_bridge_version: doc.ae_bridge_version.clone(),
        after_effects_version: doc.after_effects_version.clone(),
        ..AeImportReport::default()
    };

    let mut media: HashMap<String, String> = HashMap::new();
    let mut media_by_path: BTreeMap<String, String> = BTreeMap::new();
    let mut next_media_seq = 1usize;

    let comp_dims: HashMap<&str, (u32, u32, f64)> = doc
        .compositions
        .iter()
        .map(|c| {
            let w = if c.width > 0 {
                c.width.clamp(1, 16384)
            } else {
                options.default_width.unwrap_or(DEFAULT_WIDTH)
            };
            let h = if c.height > 0 {
                c.height.clamp(1, 16384)
            } else {
                options.default_height.unwrap_or(DEFAULT_HEIGHT)
            };
            let fps = if c.fps.is_finite() && c.fps > 0.0 {
                sanitize_fps(c.fps)
            } else {
                sanitize_fps(options.default_fps.unwrap_or(DEFAULT_FPS))
            };
            (c.id.as_str(), (w, h, fps))
        })
        .collect();

    let (root_w, root_h, root_fps) = comp_dims.get(active_comp.id.as_str()).copied().unwrap_or((
        DEFAULT_WIDTH,
        DEFAULT_HEIGHT,
        DEFAULT_FPS,
    ));
    let root_bg = rgb_from_unit_vec(active_comp.background_color.as_deref()).unwrap_or([0, 0, 0]);

    let (root_timeline, root_markers) = convert_composition(
        active_comp,
        root_w,
        root_h,
        root_fps,
        &comp_dims,
        &mut media,
        &mut media_by_path,
        &mut next_media_seq,
        &mut report,
    );
    report.compositions_imported += 1;

    let mut compositions = HashMap::new();
    for (idx, comp) in doc.compositions.iter().enumerate() {
        if idx == active_idx {
            continue;
        }
        let (cw, ch, cfps) = comp_dims
            .get(comp.id.as_str())
            .copied()
            .unwrap_or((root_w, root_h, root_fps));
        let (tl, _markers) = convert_composition(
            comp,
            cw,
            ch,
            cfps,
            &comp_dims,
            &mut media,
            &mut media_by_path,
            &mut next_media_seq,
            &mut report,
        );
        let dur_frames = if comp.duration.is_finite() && comp.duration > 0.0 {
            (comp.duration * cfps).round().max(1.0) as i64
        } else {
            tl.last_end.max(1)
        };
        compositions.insert(
            comp.id.clone(),
            Composition {
                timeline: tl,
                fps: cfps,
                duration_in_frames: dur_frames,
                width: f64::from(cw),
                height: f64::from(ch),
                background: rgb_from_unit_vec(comp.background_color.as_deref()),
                bus_audio_eq: None,
                controls: Vec::new(),
            },
        );
        report.compositions_imported += 1;
    }

    for entry in &doc.unsupported_effects {
        let already = report.unsupported_effects.iter().any(|u| {
            u.comp_name == entry.comp_name
                && u.layer_name == entry.layer_name
                && u.effect_name == entry.effect_name
                && u.match_name == entry.match_name
        });
        if !already && (!entry.effect_name.is_empty() || !entry.match_name.is_empty()) {
            let lid = format!("layer-{}", entry.layer_index);
            report.unsupported_effects.push(AeUnsupportedEffect {
                comp_name: entry.comp_name.clone(),
                layer_id: lid.clone(),
                layer_name: entry.layer_name.clone(),
                effect_name: entry.effect_name.clone(),
                match_name: entry.match_name.clone(),
            });
            report.warnings.push(InterchangeWarning::warning(
                "unsupported_ae_effect",
                None,
                Some(lid),
                format!(
                    "Unsupported After Effects plugin `{}` ({}) on layer `{}` in comp `{}` was skipped",
                    entry.effect_name, entry.match_name, entry.layer_name, entry.comp_name
                ),
            ));
        }
    }

    let project = Project {
        width: root_w,
        height: root_h,
        fps: root_fps,
        master_bus_db: 0.0,
        bus_audio_eq: None,
        background: root_bg,
        working_format: WorkingFormat::Float16,
        color_management: None,
        timeline: root_timeline,
        compositions,
        media,
        warnings: Vec::new(),
    };

    Ok(AeImportOutput {
        imported: ImportedProject {
            name: project_name,
            project,
            markers: root_markers,
        },
        report,
    })
}

/// Interchange adapter matching `import_project_bytes` for [`InterchangeFormat::AeBridge`].
pub fn import_ae_bridge(
    json_text: &str,
    options: &InterchangeOptions,
) -> Result<InterchangeResult<ImportedProject>, InterchangeError> {
    let out = import_ae_bridge_json(json_text, options)?;
    Ok(InterchangeResult::new(out.imported, out.report.warnings))
}
