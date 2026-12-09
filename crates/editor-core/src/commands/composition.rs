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
        } => {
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
            let inv = InverseOp::RestoreProjectMetadata {
                width: project.width,
                height: project.height,
                fps: project.fps,
                background: project.background,
                master_bus_db: project.master_bus_db,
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
            let snapshot = project.clone();
            let (next, _) = crate::project::io::apply_compat_json_patch(project, None, patch_json)
                .map_err(|e| SessionError::Parse { reason: e.0 })?;
            *project = next;
            delta.changes.push(ChangeKind::Items);
            Ok(InverseOp::RestoreProjectSnapshot {
                composition_id: composition_id.clone(),
                project: Box::new(snapshot),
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
        } => {
            project.width = *width;
            project.height = *height;
            project.fps = *fps;
            project.background = *background;
            project.master_bus_db = *master_bus_db;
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
        InverseOp::RestoreProjectSnapshot {
            composition_id,
            project: old,
        } => {
            if let Some(cid) = composition_id
                && let Some(old_comp) = old.compositions.get(cid)
            {
                project.compositions.insert(cid.clone(), old_comp.clone());
            } else {
                *project = (**old).clone();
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
