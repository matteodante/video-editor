use std::collections::BTreeSet;

use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError};
use crate::project::{Composition, Project, Timeline};

pub(super) fn exec(
    project: &mut Project,
    cmd: &Command,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    match cmd {
        Command::CreateComposition {
            id,
            fps,
            duration_in_frames,
            width,
            height,
        } => {
            if *fps <= 0.0 || *width <= 0.0 || *height <= 0.0 || *duration_in_frames <= 0 {
                return Err(SessionError::Invalid {
                    reason: "composition requires positive fps, width, height, and duration".into(),
                });
            }
            if project.compositions.contains_key(id) {
                return Err(SessionError::Invalid {
                    reason: format!("composition `{id}` already exists"),
                });
            }
            project.compositions.insert(
                id.clone(),
                Composition {
                    timeline: Timeline::default(),
                    fps: *fps,
                    duration_in_frames: *duration_in_frames,
                    width: *width,
                    height: *height,
                    background: None,
                    bus_audio_eq: None,
                    controls: Vec::new(),
                },
            );
            delta.changes.push(ChangeKind::Composition);
            Ok(InverseOp::RemoveComposition { id: id.clone() })
        }
        Command::DeleteComposition { id } => {
            let comp = project
                .compositions
                .remove(id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("composition `{id}`"),
                })?;
            delta.changes.push(ChangeKind::Composition);
            Ok(InverseOp::RestoreComposition {
                id: id.clone(),
                comp,
            })
        }
        Command::SetProjectMetadata {
            width,
            height,
            fps,
            background,
            master_bus_db,
            working_format,
            color_management,
        } => {
            if let Some(Some(color)) = color_management {
                color
                    .check()
                    .map_err(|reason| SessionError::Invalid { reason })?;
            }
            let working_format = match working_format {
                None => None,
                Some(name) => {
                    Some(crate::project::WorkingFormat::parse(name).ok_or_else(|| {
                        SessionError::Invalid {
                            reason: format!(
                                "workingFormat `{name}` is neither float16 nor float32"
                            ),
                        }
                    })?)
                }
            };
            if let Some(w) = width
                && *w == 0
            {
                return Err(SessionError::Invalid {
                    reason: "width must be positive".into(),
                });
            }
            if let Some(h) = height
                && *h == 0
            {
                return Err(SessionError::Invalid {
                    reason: "height must be positive".into(),
                });
            }
            if let Some(f) = fps
                && (!f.is_finite() || *f <= 0.0)
            {
                return Err(SessionError::Invalid {
                    reason: "fps must be positive".into(),
                });
            }
            if let Some(db) = master_bus_db
                && !db.is_finite()
            {
                return Err(SessionError::Invalid {
                    reason: "masterBusDb must be finite".into(),
                });
            }
            // Scene-linear pictures need the float32 working format, whose passes keep values above 1.0: turning
            // colour management on lifts the project to it, and nothing may take a colour-managed project back.
            let mut next_working = working_format.unwrap_or(project.working_format);
            let next_managed = match color_management {
                Some(color) => color.is_some(),
                None => project.color_management.is_some(),
            };
            if next_managed && next_working != crate::project::WorkingFormat::Float32 {
                if matches!(color_management, Some(Some(_))) && working_format.is_none() {
                    next_working = crate::project::WorkingFormat::Float32;
                } else {
                    return Err(SessionError::Invalid {
                        reason: "a colour-managed project needs the float32 working format".into(),
                    });
                }
            }
            let inv = InverseOp::RestoreProjectMetadata {
                width: project.width,
                height: project.height,
                fps: project.fps,
                background: project.background,
                master_bus_db: project.master_bus_db,
                working_format: project.working_format,
                color_management: project.color_management.clone(),
            };
            if let Some(w) = width {
                project.width = *w;
            }
            if let Some(h) = height {
                project.height = *h;
            }
            if let Some(f) = fps {
                project.fps = *f;
            }
            if let Some(bg) = background {
                project.background = *bg;
            }
            if let Some(db) = master_bus_db {
                project.master_bus_db = *db;
            }
            project.working_format = next_working;
            if let Some(color) = color_management {
                project.color_management = color.clone();
            }
            delta.changes.push(ChangeKind::Metadata);
            Ok(inv)
        }
        Command::SetMediaPath { media_id, path } => {
            let old_path = project.media.insert(media_id.clone(), path.clone());
            delta.changes.push(ChangeKind::Media);
            Ok(InverseOp::RestoreMediaPath {
                media_id: media_id.clone(),
                old_path,
            })
        }
        Command::RemoveMediaPath { media_id } => {
            let old_path = project.media.remove(media_id);
            delta.changes.push(ChangeKind::Media);
            Ok(InverseOp::RestoreMediaPath {
                media_id: media_id.clone(),
                old_path,
            })
        }
        Command::ApplyJsonPatch {
            composition_id,
            patch_json,
        } => {
            let mut touch_meta = false;
            let mut touch_master = false;
            let mut touch_eq = false;
            let mut touch_root_tl = false;
            let mut touched_comps = BTreeSet::new();
            let parsed: serde_json::Value =
                serde_json::from_str(patch_json).map_err(|e| SessionError::Parse {
                    reason: format!("invalid patch JSON: {e}"),
                })?;
            if let Some(ops) = parsed.get("ops").and_then(serde_json::Value::as_array) {
                for op in ops {
                    let kind = op.get("op").and_then(serde_json::Value::as_str);
                    if kind == Some("set") {
                        match op.get("key").and_then(serde_json::Value::as_str) {
                            Some("metadata") => touch_meta = true,
                            Some("masterBusDb") => touch_master = true,
                            Some("busAudioEq") => touch_eq = true,
                            _ => touch_root_tl = true,
                        }
                    } else if let Some(cid) =
                        op.get("composition").and_then(serde_json::Value::as_str)
                    {
                        touched_comps.insert(cid.to_owned());
                    } else if op.get("in").and_then(serde_json::Value::as_str)
                        == Some("compositions")
                    {
                        if let Some(cid) = op
                            .get("id")
                            .or_else(|| op.get("value").and_then(|v| v.get("id")))
                            .and_then(serde_json::Value::as_str)
                        {
                            touched_comps.insert(cid.to_owned());
                        }
                    } else {
                        touch_root_tl = true;
                    }
                }
            }
            let root_metadata = touch_meta.then_some((
                project.width,
                project.height,
                project.fps,
                project.background,
            ));
            let root_master_bus_db = touch_master.then_some(project.master_bus_db);
            let root_bus_audio_eq = touch_eq.then(|| project.bus_audio_eq.clone());
            let root_timeline = touch_root_tl.then(|| project.timeline.clone());
            let compositions = touched_comps
                .into_iter()
                .map(|cid| {
                    let prev = project.compositions.get(&cid).cloned();
                    (cid, prev)
                })
                .collect();

            let (next, _) = crate::project::io::apply_compat_json_patch(project, None, patch_json)
                .map_err(|e| SessionError::Parse { reason: e.0 })?;
            *project = next;
            delta.changes.push(ChangeKind::Items);
            Ok(InverseOp::RestorePatchedSections {
                composition_id: composition_id.clone(),
                root_metadata,
                root_master_bus_db,
                root_bus_audio_eq,
                root_timeline,
                compositions,
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported composition command".into(),
        }),
    }
}

pub(super) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    match inv {
        InverseOp::RemoveComposition { id } => {
            project.compositions.remove(id);
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: Some(id.clone()),
                changes: vec![ChangeKind::Composition],
                affected_item_ids: Vec::new(),
                affected_frame_ranges: Vec::new(),
            })
        }
        InverseOp::RestoreComposition { id, comp } => {
            project.compositions.insert(id.clone(), comp.clone());
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: Some(id.clone()),
                changes: vec![ChangeKind::Composition],
                affected_item_ids: Vec::new(),
                affected_frame_ranges: Vec::new(),
            })
        }
        InverseOp::RestoreProjectMetadata {
            width,
            height,
            fps,
            background,
            master_bus_db,
            working_format,
            color_management,
        } => {
            project.width = *width;
            project.height = *height;
            project.fps = *fps;
            project.background = *background;
            project.master_bus_db = *master_bus_db;
            project.working_format = *working_format;
            project.color_management = color_management.clone();
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: None,
                changes: vec![ChangeKind::Metadata],
                affected_item_ids: Vec::new(),
                affected_frame_ranges: Vec::new(),
            })
        }
        InverseOp::RestoreMediaPath { media_id, old_path } => {
            match old_path {
                Some(p) => {
                    project.media.insert(media_id.clone(), p.clone());
                }
                None => {
                    project.media.remove(media_id);
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: None,
                changes: vec![ChangeKind::Media],
                affected_item_ids: Vec::new(),
                affected_frame_ranges: Vec::new(),
            })
        }
        InverseOp::RestorePatchedSections {
            composition_id,
            root_metadata,
            root_master_bus_db,
            root_bus_audio_eq,
            root_timeline,
            compositions,
        } => {
            if let Some((w, h, fps, bg)) = root_metadata {
                project.width = *w;
                project.height = *h;
                project.fps = *fps;
                project.background = *bg;
            }
            if let Some(db) = root_master_bus_db {
                project.master_bus_db = *db;
            }
            if let Some(eq) = root_bus_audio_eq {
                project.bus_audio_eq = eq.clone();
            }
            if let Some(tl) = root_timeline {
                project.timeline = tl.clone();
            }
            for (cid, prev_comp) in compositions {
                match prev_comp {
                    Some(c) => {
                        project.compositions.insert(cid.clone(), c.clone());
                    }
                    None => {
                        project.compositions.remove(cid);
                    }
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Items],
                affected_item_ids: Vec::new(),
                affected_frame_ranges: Vec::new(),
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported composition inverse op".into(),
        }),
    }
}
