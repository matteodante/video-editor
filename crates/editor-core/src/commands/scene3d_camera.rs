//! Removing a 3D camera (`removeCamera`), with its keyframes, as one undoable step.

use super::scene3d::Scene3dUndo;
use super::{ChangeKind, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::keyframes::ItemKeyframes;
use crate::project::{Camera3D, Project};

/// What [`remove`] took out, so undo puts the camera back in the same place.
#[derive(Clone, Debug)]
pub(crate) struct RemovedCamera {
    composition_id: Option<String>,
    index: usize,
    camera: Camera3D,
    keyframes: Option<ItemKeyframes>,
    old_last_end: i64,
}

pub(super) fn remove(
    project: &mut Project,
    composition_id: Option<&str>,
    camera_id: &str,
    delta: &mut SessionDelta,
) -> Result<InverseOp, SessionError> {
    let tl = timeline_mut(project, composition_id)?;
    let index = tl
        .cameras
        .iter()
        .position(|c| c.id == camera_id)
        .ok_or_else(|| SessionError::NotFound {
            what: format!("camera `{camera_id}`"),
        })?;
    let old_last_end = tl.last_end;
    let camera = tl.cameras.remove(index);
    let keyframes = tl.keyframes.remove(camera_id);
    super::timeline::recompute_timeline_derived(tl);
    delta.changes.extend(changes(keyframes.is_some()));
    delta.affected_item_ids.push(camera_id.to_owned());
    delta
        .affected_frame_ranges
        .push((camera.from, camera.from + camera.duration_in_frames));
    Ok(InverseOp::RestoreScene3d(Box::new(
        Scene3dUndo::ReinsertCamera(Box::new(RemovedCamera {
            composition_id: composition_id.map(str::to_owned),
            index,
            camera,
            keyframes,
            old_last_end,
        })),
    )))
}

fn changes(with_keyframes: bool) -> Vec<ChangeKind> {
    let mut changes = vec![ChangeKind::Items];
    if with_keyframes {
        changes.push(ChangeKind::Keyframes);
    }
    changes
}

pub(super) fn reinsert(
    project: &mut Project,
    removed: &RemovedCamera,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    let tl = timeline_mut(project, removed.composition_id.as_deref())?;
    let camera = removed.camera.clone();
    let span = (camera.from, camera.from + camera.duration_in_frames);
    let id = camera.id.clone();
    if let Some(keyframes) = &removed.keyframes {
        tl.keyframes.insert(id.clone(), keyframes.clone());
    }
    tl.cameras
        .insert(removed.index.min(tl.cameras.len()), camera);
    tl.last_end = removed.old_last_end;
    Ok(SessionDelta {
        affected_frame_ranges: vec![span],
        ..SessionDelta::with_changes(
            delta_command,
            removed.composition_id.clone(),
            changes(removed.keyframes.is_some()),
            vec![id],
        )
    })
}

#[cfg(test)]
mod tests {
    use crate::commands::{ChangeKind, Command};
    use crate::project::{Project, SCHEMA_VERSION};
    use crate::session::Session;

    fn session() -> Session {
        let json = format!(
            r#"{{
                "schemaVersion": "{SCHEMA_VERSION}",
                "metadata": {{"width": 1280, "height": 720, "fps": 30}},
                "timeline": {{
                    "tracks": [{{"id": "t0", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                    "items": [
                        {{"id": "card", "type": "shape", "trackId": "t0", "from": 0, "durationInFrames": 90, "shapeType": "rectangle"}}
                    ],
                    "cameras": [
                        {{"id": "wide", "name": "Wide", "from": 0, "durationInFrames": 90}},
                        {{"id": "eye", "name": "Eye", "from": 0, "durationInFrames": 90}}
                    ],
                    "transitions": [],
                    "keyframes": [
                        {{"itemId": "eye", "lanes": [
                            {{"property": "z", "keyframes": [
                                {{"frame": 0, "value": -900, "easing": "linear"}},
                                {{"frame": 60, "value": -300, "easing": "linear"}}
                            ]}}
                        ]}}
                    ]
                }}
            }}"#
        );
        Session::new(Project::parse(&json).expect("parse"), 0)
    }

    fn remove(id: &str) -> Command {
        Command::RemoveCamera {
            composition_id: None,
            camera_id: id.into(),
        }
    }

    #[test]
    fn removes_the_camera_with_its_keyframes_and_undo_restores_both_in_place() {
        let mut s = session();
        let wide = s.apply(remove("wide"), None).expect("removeCamera");
        let eye = s.apply(remove("eye"), None).expect("removeCamera");
        assert_eq!(wide.changes, [ChangeKind::Items]);
        assert_eq!(eye.changes, [ChangeKind::Items, ChangeKind::Keyframes]);
        assert!(s.project().timeline.cameras().is_empty());
        assert!(s.project().timeline.keyframes("eye").is_none());

        s.undo(None).expect("undo eye");
        s.undo(None).expect("undo wide");
        let ids: Vec<&str> = s
            .project()
            .timeline
            .cameras()
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(ids, ["wide", "eye"]);
        assert_eq!(
            s.project()
                .timeline
                .keyframes("eye")
                .map(|k| k.lanes[0].keyframes.len()),
            Some(2)
        );

        s.redo(None).expect("redo wide");
        s.redo(None).expect("redo eye");
        assert!(s.project().timeline.cameras().is_empty());
        let saved = s.project().to_json().expect("save");
        let reopened = Project::parse(&saved).expect("reopen");
        assert!(reopened.timeline.cameras().is_empty());
        assert!(reopened.timeline.keyframes("eye").is_none());
    }

    #[test]
    fn refuses_an_unknown_camera() {
        let mut s = session();
        assert!(s.apply(remove("card"), None).is_err());
        assert_eq!(s.project().timeline.cameras().len(), 2);
    }
}
