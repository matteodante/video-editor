//! Undoable composition-wide 3D scene settings command (`setScene3dSettings`).

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::project::{Project, Scene3dSettings};
use serde::{Deserialize, Serialize};

/// Typed partial patch for [`Scene3dSettings`] (`setScene3dSettings`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene3dSettingsPatch {
    #[serde(default)]
    pub linear_shading: Option<bool>,
}

/// Snapshot used to undo `setScene3dSettings`.
#[derive(Clone, Debug)]
pub(crate) struct Scene3dSettingsUndo {
    pub composition_id: Option<String>,
    pub old_settings: Scene3dSettings,
}

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let Command::SetScene3dSettings {
        composition_id,
        patch,
    } = cmd
    else {
        return Err(SessionError::Invalid {
            reason: "unexpected command routed to scene3d_settings executor".into(),
        });
    };
    let tl = timeline_mut(project, composition_id.as_deref())?;
    let old_settings = tl.scene_3d.clone();
    if let Some(linear) = patch.linear_shading {
        tl.scene_3d.linear_shading = linear;
    }
    delta.changes.push(ChangeKind::Effects);
    Ok(InverseOp::RestoreScene3dSettings(Box::new(
        Scene3dSettingsUndo {
            composition_id: composition_id.clone(),
            old_settings,
        },
    )))
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let InverseOp::RestoreScene3dSettings(undo) = inv else {
        return Err(SessionError::Invalid {
            reason: "unexpected inverse routed to scene3d_settings".into(),
        });
    };
    let tl = timeline_mut(project, undo.composition_id.as_deref())?;
    tl.scene_3d = undo.old_settings.clone();
    Ok(SessionDelta::with_changes(
        delta_command,
        undo.composition_id.clone(),
        vec![ChangeKind::Effects],
        Vec::new(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::COMMAND_CATALOG;
    use crate::project::{Project, SCHEMA_VERSION};
    use crate::session::Session;

    fn base_session() -> Session {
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
        Session::new(Project::parse(&json).expect("parse"), 0)
    }

    #[test]
    fn set_scene3d_settings_round_trips_save_reload_and_undo() {
        assert!(
            COMMAND_CATALOG
                .iter()
                .any(|c| c.name == "setScene3dSettings"),
            "missing setScene3dSettings from COMMAND_CATALOG"
        );
        let mut s = base_session();
        assert!(!s.project().timeline.scene_3d().linear_shading);
        let before_json = s.to_json().expect("json");
        assert!(
            !before_json.contains("scene3d"),
            "default scene3d settings must be omitted from JSON"
        );

        s.apply(
            Command::SetScene3dSettings {
                composition_id: None,
                patch: Box::new(Scene3dSettingsPatch {
                    linear_shading: Some(true),
                }),
            },
            None,
        )
        .expect("apply");
        assert!(s.project().timeline.scene_3d().linear_shading);

        let saved = s.to_json().expect("save");
        let reloaded = Project::parse(&saved).expect("reload");
        assert!(reloaded.warnings.is_empty(), "{:?}", reloaded.warnings);
        assert!(reloaded.timeline.scene_3d().linear_shading);

        s.undo(None).expect("undo");
        assert!(!s.project().timeline.scene_3d().linear_shading);
        s.redo(None).expect("redo");
        assert!(s.project().timeline.scene_3d().linear_shading);
    }
}
