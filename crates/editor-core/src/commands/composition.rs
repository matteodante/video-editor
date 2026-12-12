use super::{ChangeKind, Command, InverseOp, SessionDelta, SessionError, timeline_mut};
use crate::project::{Composition, Content, Project, Timeline};
use crate::timeline::precomp::{natural_time_seconds, nested_duration_seconds};
use editor_types::property::PropertyId;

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
        Command::DeleteComposition { id, composition_id } => {
            if !project.compositions.contains_key(id) {
                return Err(SessionError::NotFound {
                    what: format!("composition `{id}`"),
                });
            }
            let referenced_by = |tl: &Timeline| -> bool {
                tl.layers.iter().any(
                    |l| matches!(&l.content, Content::Composition { id: cid, .. } if cid == id),
                ) || tl
                    .audio
                    .iter()
                    .any(|a| a.composition_id.as_deref() == Some(id.as_str()))
            };
            if referenced_by(&project.timeline)
                || project
                    .compositions
                    .iter()
                    .any(|(other_id, c)| other_id != id && referenced_by(&c.timeline))
            {
                return Err(SessionError::Invalid {
                    reason: format!("composition `{id}` is still referenced by a layer"),
                });
            }
            let comp = project
                .compositions
                .remove(id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("composition `{id}`"),
                })?;
            delta.changes.push(ChangeKind::Composition);
            Ok(InverseOp::RestoreComposition {
                id: id.clone(),
                scope_composition_id: composition_id.clone(),
                comp,
            })
        }
        Command::UpdateComposition {
            id,
            composition_id,
            fps,
            duration_in_frames,
            width,
            height,
            background,
        } => {
            if let Some(f) = fps
                && (!f.is_finite() || *f <= 0.0)
            {
                return Err(SessionError::Invalid {
                    reason: "composition fps must be positive".into(),
                });
            }
            if let Some(d) = duration_in_frames
                && *d < 0
            {
                return Err(SessionError::Invalid {
                    reason: "composition durationInFrames must be non-negative".into(),
                });
            }
            if let Some(w) = width
                && (!w.is_finite() || *w <= 0.0)
            {
                return Err(SessionError::Invalid {
                    reason: "composition width must be positive".into(),
                });
            }
            if let Some(h) = height
                && (!h.is_finite() || *h <= 0.0)
            {
                return Err(SessionError::Invalid {
                    reason: "composition height must be positive".into(),
                });
            }
            let comp = project
                .compositions
                .get_mut(id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("composition `{id}`"),
                })?;
            let inv = InverseOp::RestoreCompositionMeta {
                id: id.clone(),
                composition_id: composition_id.clone(),
                fps: comp.fps,
                duration_in_frames: comp.duration_in_frames,
                width: comp.width,
                height: comp.height,
                background: comp.background,
            };
            if let Some(f) = fps {
                comp.fps = *f;
            }
            if let Some(d) = duration_in_frames {
                comp.duration_in_frames = *d;
            }
            if let Some(w) = width {
                comp.width = *w;
            }
            if let Some(h) = height {
                comp.height = *h;
            }
            if let Some(bg) = background {
                comp.background = *bg;
            }
            delta.changes.push(ChangeKind::Composition);
            delta.affected_item_ids.push(id.clone());
            Ok(inv)
        }
        Command::UpsertComposition {
            composition_json,
            composition_id,
        } => {
            let (id, mut next_comp) = crate::project::io::parse_composition_json(composition_json)
                .map_err(|e| SessionError::Parse { reason: e.0 })?;
            if id.is_empty()
                || !next_comp.fps.is_finite()
                || next_comp.fps <= 0.0
                || !next_comp.width.is_finite()
                || next_comp.width <= 0.0
                || !next_comp.height.is_finite()
                || next_comp.height <= 0.0
                || next_comp.duration_in_frames < 0
            {
                return Err(SessionError::Invalid {
                    reason: "composition requires non-empty id, positive fps/width/height, and non-negative duration".into(),
                });
            }
            let prev = project.compositions.get(&id).cloned();
            if let Some(prev_comp) = prev.as_ref() {
                crate::project::io::keep_engine_owned_composition(Some(prev_comp), &mut next_comp);
            }
            project.compositions.insert(id.clone(), next_comp);
            if let Err(e) = project.refuse_cycles() {
                match prev {
                    Some(c) => {
                        project.compositions.insert(id, c);
                    }
                    None => {
                        project.compositions.remove(&id);
                    }
                }
                return Err(SessionError::Invalid { reason: e.0 });
            }
            delta.changes.push(ChangeKind::Composition);
            delta.affected_item_ids.push(id.clone());
            Ok(InverseOp::RestoreUpsertedComposition {
                id,
                composition_id: composition_id.clone(),
                old: prev,
            })
        }
        Command::SetAudioBusState {
            composition_id,
            master_bus_db,
            bus_audio_eq_json,
        } => {
            if let Some(db) = master_bus_db
                && !db.is_finite()
            {
                return Err(SessionError::Invalid {
                    reason: "masterBusDb must be finite".into(),
                });
            }
            let parsed_eq = match bus_audio_eq_json {
                None => None,
                Some(None) => Some(None),
                Some(Some(raw)) => Some(Some(
                    crate::project::io::parse_audio_eq_json(raw)
                        .map_err(|e| SessionError::Parse { reason: e.0 })?,
                )),
            };
            let old_master_bus_db = master_bus_db.map(|_| project.master_bus_db);
            let old_bus_audio_eq = if parsed_eq.is_some() {
                Some(match composition_id.as_deref() {
                    None => project.bus_audio_eq.clone(),
                    Some(cid) => {
                        let comp = project.compositions.get(cid).ok_or_else(|| {
                            SessionError::NotFound {
                                what: format!("composition `{cid}`"),
                            }
                        })?;
                        comp.bus_audio_eq.clone()
                    }
                })
            } else {
                // Validate composition_id exists even when only setting master_bus_db in a sub-comp scope.
                if let Some(cid) = composition_id.as_deref()
                    && !project.compositions.contains_key(cid)
                {
                    return Err(SessionError::NotFound {
                        what: format!("composition `{cid}`"),
                    });
                }
                None
            };
            if let Some(db) = master_bus_db {
                project.master_bus_db = *db;
            }
            if let Some(eq_opt) = parsed_eq {
                match composition_id.as_deref() {
                    None => project.bus_audio_eq = eq_opt,
                    Some(cid) => {
                        if let Some(comp) = project.compositions.get_mut(cid) {
                            comp.bus_audio_eq = eq_opt;
                        }
                    }
                }
            }
            delta.changes.push(ChangeKind::Metadata);
            Ok(InverseOp::RestoreAudioBusState {
                composition_id: composition_id.clone(),
                old_master_bus_db,
                old_bus_audio_eq,
            })
        }
        Command::SetTimeRemap {
            composition_id,
            item_id,
            enabled,
            seconds,
            frame,
        } => {
            let scene_fps = match composition_id.as_deref() {
                None => project.fps,
                Some(cid) => {
                    project
                        .compositions
                        .get(cid)
                        .ok_or_else(|| SessionError::NotFound {
                            what: format!("composition `{cid}`"),
                        })?
                        .fps
                }
            };
            let (nested_comp_id, layer_clone) = {
                let tl = match composition_id.as_deref() {
                    None => &project.timeline,
                    Some(cid) => {
                        &project
                            .compositions
                            .get(cid)
                            .ok_or_else(|| SessionError::NotFound {
                                what: format!("composition `{cid}`"),
                            })?
                            .timeline
                    }
                };
                let layer = tl.layers.iter().find(|l| l.id == *item_id).ok_or_else(|| {
                    SessionError::NotFound {
                        what: format!("layer `{item_id}`"),
                    }
                })?;
                let Content::Composition { id, .. } = &layer.content else {
                    return Err(SessionError::Invalid {
                        reason: format!("layer `{item_id}` is not a composition"),
                    });
                };
                (id.clone(), layer.clone())
            };
            let nested_comp = project.compositions.get(&nested_comp_id).ok_or_else(|| {
                SessionError::NotFound {
                    what: format!("composition `{nested_comp_id}`"),
                }
            })?;
            let next_remap = if *enabled {
                if let Some(s) = *seconds {
                    if !s.is_finite() {
                        return Err(SessionError::Invalid {
                            reason: "timeRemap seconds must be finite".into(),
                        });
                    }
                    let max_sec = nested_duration_seconds(nested_comp);
                    Some(s.clamp(0.0, max_sec))
                } else {
                    let at_frame = frame.unwrap_or(layer_clone.from);
                    let natural = natural_time_seconds(scene_fps, &layer_clone, nested_comp, at_frame)
                        .ok_or_else(|| SessionError::Invalid {
                            reason: format!(
                                "composition `{nested_comp_id}` has invalid fps or duration for time remap"
                            ),
                        })?;
                    Some(natural)
                }
            } else {
                None
            };

            let tl = timeline_mut(project, composition_id.as_deref())?;
            let old_keyframes = tl.keyframes.get(item_id).cloned();
            let layer = tl
                .layers
                .iter_mut()
                .find(|l| l.id == *item_id)
                .ok_or_else(|| SessionError::NotFound {
                    what: format!("layer `{item_id}`"),
                })?;
            let old_time_remap = layer.time_remap;
            layer.time_remap = next_remap;
            if !*enabled && let Some(entry) = tl.keyframes.get_mut(item_id) {
                let before_len = entry.lanes.len();
                entry.lanes.retain(|l| l.property != PropertyId::TimeRemap);
                if entry.lanes.len() != before_len {
                    delta.changes.push(ChangeKind::Keyframes);
                }
                if entry.lanes.is_empty()
                    && entry.links.is_empty()
                    && entry.expressions.is_empty()
                    && entry.controls.is_empty()
                {
                    tl.keyframes.remove(item_id);
                }
            }
            delta.changes.push(ChangeKind::Items);
            delta.affected_item_ids.push(item_id.clone());
            Ok(InverseOp::RestoreTimeRemap {
                composition_id: composition_id.clone(),
                item_id: item_id.clone(),
                old_time_remap,
                old_keyframes,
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
            let targets = crate::project::io::patch_targets(patch_json)
                .map_err(|reason| SessionError::Parse { reason })?;
            let root_metadata = targets.metadata.then_some((
                project.width,
                project.height,
                project.fps,
                project.background,
            ));
            let root_master_bus_db = targets.master_bus_db.then_some(project.master_bus_db);
            let root_bus_audio_eq = targets.bus_audio_eq.then(|| project.bus_audio_eq.clone());
            let root_timeline = targets.root_timeline.then(|| project.timeline.clone());
            let compositions = targets
                .compositions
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
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        InverseOp::RestoreComposition {
            id,
            scope_composition_id,
            comp,
        } => {
            project.compositions.insert(id.clone(), comp.clone());
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: scope_composition_id.clone(),
                changes: vec![ChangeKind::Composition],
                affected_item_ids: vec![id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        InverseOp::RestoreCompositionMeta {
            id,
            composition_id,
            fps,
            duration_in_frames,
            width,
            height,
            background,
        } => {
            if let Some(comp) = project.compositions.get_mut(id) {
                comp.fps = *fps;
                comp.duration_in_frames = *duration_in_frames;
                comp.width = *width;
                comp.height = *height;
                comp.background = *background;
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Composition],
                affected_item_ids: vec![id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        InverseOp::RestoreUpsertedComposition {
            id,
            composition_id,
            old,
        } => {
            match old {
                Some(comp) => {
                    project.compositions.insert(id.clone(), comp.clone());
                }
                None => {
                    project.compositions.remove(id);
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Composition],
                affected_item_ids: vec![id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        InverseOp::RestoreAudioBusState {
            composition_id,
            old_master_bus_db,
            old_bus_audio_eq,
        } => {
            if let Some(db) = old_master_bus_db {
                project.master_bus_db = *db;
            }
            if let Some(prev_eq) = old_bus_audio_eq {
                match composition_id.as_deref() {
                    None => project.bus_audio_eq = prev_eq.clone(),
                    Some(cid) => {
                        if let Some(comp) = project.compositions.get_mut(cid) {
                            comp.bus_audio_eq = prev_eq.clone();
                        }
                    }
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Metadata],
                affected_item_ids: Vec::new(),
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        InverseOp::RestoreTimeRemap {
            composition_id,
            item_id,
            old_time_remap,
            old_keyframes,
        } => {
            let tl = timeline_mut(project, composition_id.as_deref())?;
            if let Some(layer) = tl.layers.iter_mut().find(|l| l.id == *item_id) {
                layer.time_remap = *old_time_remap;
            }
            match old_keyframes {
                Some(kf) => {
                    tl.keyframes.insert(item_id.clone(), kf.clone());
                }
                None => {
                    tl.keyframes.remove(item_id);
                }
            }
            Ok(SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: vec![ChangeKind::Items, ChangeKind::Keyframes],
                affected_item_ids: vec![item_id.clone()],
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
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
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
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
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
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
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            })
        }
        _ => Err(SessionError::Invalid {
            reason: "unsupported composition inverse op".into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::SCHEMA_VERSION;
    use crate::session::Session;

    fn precomp_project(source_fps: Option<f64>, with_lane: bool) -> String {
        let source_fps_field = source_fps
            .map(|fps| format!(r#", "sourceFps": {fps}"#))
            .unwrap_or_default();
        let keyframes = if with_lane {
            r#"{"itemId": "c1", "lanes": [{"property": "timeRemap", "keyframes": [{"id": "k0", "frame": 0, "value": 0.5, "easing": "linear"}]}]}"#
        } else {
            ""
        };
        format!(
            r##"{{
              "schemaVersion": "{SCHEMA_VERSION}",
              "metadata": {{"width": 256, "height": 144, "fps": 60}},
              "timeline": {{
                "tracks": [{{"id": "t1", "name": "V1", "kind": "video", "order": 0, "items": []}}],
                "items": [{{
                  "id": "c1", "type": "composition", "trackId": "t1", "compositionId": "sub",
                  "from": 100, "durationInFrames": 120, "compositionWidth": 128, "compositionHeight": 72,
                  "sourceStart": 12, "speed": 1{source_fps_field},
                  "transform": {{"x": 0, "y": 0, "width": 128, "height": 72, "rotation": 0, "opacity": 1}}
                }}],
                "transitions": [],
                "keyframes": [{keyframes}],
                "compositions": [{{
                  "id": "sub", "name": "sub", "fps": 24, "width": 128, "height": 72, "durationInFrames": 240,
                  "tracks": [], "items": [], "transitions": [], "keyframes": []
                }}]
              }}
            }}"##
        )
    }

    #[test]
    fn set_time_remap_computes_natural_time_with_composition_fps_and_undoes() {
        let mut session = Session::from_json(&precomp_project(Some(48.0), false), 0)
            .unwrap_or_else(|e| panic!("open: {e}"));
        session
            .apply(
                Command::SetTimeRemap {
                    composition_id: None,
                    item_id: "c1".into(),
                    enabled: true,
                    seconds: None,
                    frame: Some(160),
                },
                None,
            )
            .unwrap_or_else(|e| panic!("enable: {e}"));
        // 60 parent frames at 60 fps = 48 frames at source_fps 48; + sourceStart 12 = frame 60.
        // At composition.fps = 24, frame 60 is 2.5 s (NOT 60 / 48 = 1.25 s).
        let layer = session.project().timeline.layer("c1").expect("layer");
        assert!((layer.time_remap.expect("enabled") - 2.5).abs() < 1e-9);

        session.undo(None).unwrap_or_else(|e| panic!("undo: {e}"));
        assert_eq!(
            session
                .project()
                .timeline
                .layer("c1")
                .expect("layer")
                .time_remap,
            None
        );
    }

    #[test]
    fn set_time_remap_disable_clears_value_and_keyframe_lane_and_undoes_both() {
        let mut session = Session::from_json(&precomp_project(None, true), 0)
            .unwrap_or_else(|e| panic!("open: {e}"));
        session
            .apply(
                Command::SetTimeRemap {
                    composition_id: None,
                    item_id: "c1".into(),
                    enabled: true,
                    seconds: Some(999.0),
                    frame: None,
                },
                None,
            )
            .unwrap_or_else(|e| panic!("set clamped: {e}"));
        // Clamped to (240 - 1) / 24 = 239 / 24.
        let clamped = session
            .project()
            .timeline
            .layer("c1")
            .expect("layer")
            .time_remap
            .expect("set");
        assert!((clamped - 239.0 / 24.0).abs() < 1e-9);

        session
            .apply(
                Command::SetTimeRemap {
                    composition_id: None,
                    item_id: "c1".into(),
                    enabled: false,
                    seconds: None,
                    frame: None,
                },
                None,
            )
            .unwrap_or_else(|e| panic!("disable: {e}"));
        assert_eq!(
            session
                .project()
                .timeline
                .layer("c1")
                .expect("layer")
                .time_remap,
            None
        );
        assert!(session.project().timeline.keyframes("c1").is_none());

        session.undo(None).unwrap_or_else(|e| panic!("undo: {e}"));
        let restored = session
            .project()
            .timeline
            .layer("c1")
            .expect("layer")
            .time_remap
            .expect("restored");
        assert!((restored - 239.0 / 24.0).abs() < 1e-9);
        assert_eq!(
            session
                .project()
                .timeline
                .keyframes("c1")
                .expect("restored lane")
                .lane(&PropertyId::TimeRemap)
                .len(),
            1
        );
    }
}
