use crate::commands::{Command, InverseOp, TrackKind};
use crate::project::Project;
use crate::project::io::{
    ShadowRemovalMap, apply_set_ui_meta, update_ui_meta_from_composition_json,
    update_ui_meta_from_imported_template, update_ui_meta_from_insert_items_json,
    update_ui_meta_from_item_keyframes_json, update_ui_meta_from_patch_items_json,
    update_ui_meta_from_tracks_json,
};
use crate::ui_meta::{ExtensionOverlayMap, ItemDisplayMeta, SessionUiMeta, TrackDisplayMeta};

pub(crate) fn command_can_add_shadow_removals(cmd: &Command) -> bool {
    match cmd {
        Command::InsertItems { .. }
        | Command::PatchItems { .. }
        | Command::UpsertComposition { .. }
        | Command::ImportTemplatePackage { .. } => true,
        Command::Batch { commands, .. } => commands.iter().any(command_can_add_shadow_removals),
        _ => false,
    }
}

pub(crate) fn command_can_add_ui_meta(cmd: &Command) -> bool {
    match cmd {
        Command::AddTrack { .. }
        | Command::AddNull3d { name: Some(_), .. }
        | Command::SetTimelineInOut { .. }
        | Command::SetUiMeta { .. }
        | Command::SetTracks { .. }
        | Command::InsertItems { .. }
        | Command::PatchItems { .. }
        | Command::UpdateComposition { fps: Some(_), .. }
        | Command::UpsertComposition { .. }
        | Command::ImportTemplatePackage { .. } => true,
        Command::InsertEdit(args) | Command::OverwriteEdit(args) => !args.new_tracks.is_empty(),
        Command::Batch { commands, .. } => commands.iter().any(command_can_add_ui_meta),
        _ => false,
    }
}

fn insert_track_display_meta(
    ui_meta: &mut SessionUiMeta,
    composition_id: &Option<String>,
    id: &str,
    kind: Option<TrackKind>,
    name: Option<&str>,
) {
    let meta = TrackDisplayMeta {
        name: name.map(str::to_owned),
        kind: kind.map(|k| k.as_str().to_owned()),
        ..TrackDisplayMeta::default()
    };
    if !meta.is_empty() {
        ui_meta
            .tracks
            .insert((composition_id.clone(), id.to_owned()), meta);
    }
}

pub(crate) fn apply_ui_meta_step(
    ui_meta: &mut SessionUiMeta,
    overlays: &mut ExtensionOverlayMap,
    cmd: &Command,
    undo_op: &InverseOp,
    project: &Project,
) {
    if let (Command::Batch { commands, .. }, InverseOp::RestoreBatch { steps, .. }) = (cmd, undo_op)
    {
        for (sub_cmd, (sub_undo, _)) in commands.iter().zip(steps.iter()) {
            apply_ui_meta_step(ui_meta, overlays, sub_cmd, sub_undo, project);
        }
        return;
    }
    match cmd {
        Command::AddTrack {
            composition_id,
            id,
            kind,
            name,
            ..
        } => {
            insert_track_display_meta(ui_meta, composition_id, id, *kind, name.as_deref());
        }
        Command::AddNull3d {
            composition_id,
            id,
            name: Some(name),
            ..
        } => {
            let meta = ItemDisplayMeta {
                label: Some(name.clone()),
                ..ItemDisplayMeta::default()
            };
            ui_meta
                .items
                .insert((composition_id.clone(), id.clone()), meta);
        }
        Command::InsertEdit(args) | Command::OverwriteEdit(args) => {
            for track in &args.new_tracks {
                let kind = track.kind.or_else(|| {
                    (args.audio_track_id.as_deref() == Some(track.id.as_str()))
                        .then_some(TrackKind::Audio)
                });
                insert_track_display_meta(
                    ui_meta,
                    &args.composition_id,
                    &track.id,
                    kind,
                    track.name.as_deref(),
                );
            }
        }
        Command::SetTimelineInOut {
            composition_id,
            in_point,
            out_point,
            auto_mark,
        } => {
            ui_meta.set_in_out(
                composition_id.as_deref(),
                *in_point,
                *out_point,
                auto_mark.clone(),
            );
        }
        Command::SetUiMeta {
            composition_id,
            tracks_json,
            items_json,
            composition_json,
            separated_vector_properties_json,
        } => {
            apply_set_ui_meta(
                ui_meta,
                composition_id.as_deref(),
                tracks_json.as_deref(),
                items_json.as_deref(),
                composition_json.as_deref(),
                separated_vector_properties_json.as_deref(),
            );
        }
        Command::SetTracks {
            composition_id,
            tracks_json,
            ..
        } => {
            update_ui_meta_from_tracks_json(ui_meta, composition_id.as_deref(), tracks_json);
        }
        Command::InsertItems {
            composition_id,
            items_json,
            ..
        } => {
            update_ui_meta_from_insert_items_json(ui_meta, composition_id.as_deref(), items_json);
        }
        Command::PatchItems {
            composition_id,
            patches_json,
            ..
        } => {
            update_ui_meta_from_patch_items_json(
                ui_meta,
                overlays,
                composition_id.as_deref(),
                patches_json,
            );
        }
        Command::UpdateComposition {
            id,
            fps: Some(new_fps),
            ..
        } => {
            if let InverseOp::RestoreCompositionMeta { fps: old_fps, .. } = undo_op
                && (*new_fps - *old_fps).abs() > 1e-6
                && *old_fps > 0.0
            {
                let ratio = *new_fps / *old_fps;
                if let Some(cmeta) = ui_meta.compositions.get_mut(id) {
                    if let Some(p) = &mut cmeta.in_out.in_point {
                        *p = ((*p as f64) * ratio).round().max(0.0) as i64;
                    }
                    if let Some(p) = &mut cmeta.in_out.out_point {
                        *p = ((*p as f64) * ratio).round().max(0.0) as i64;
                    }
                }
                if let Some(comp) = project.compositions.get(id) {
                    let dur = comp.duration_in_frames as f64;
                    let mut sync_wrappers =
                        |scope: Option<String>, tl: &crate::project::Timeline| {
                            for layer in &tl.layers {
                                if matches!(&layer.content, crate::project::Content::Composition { id: cid, .. } if cid == id)
                                {
                                    ui_meta
                                        .items
                                        .entry((scope.clone(), layer.id.clone()))
                                        .or_default()
                                        .source_duration = Some(dur);
                                }
                            }
                            for aud in &tl.audio {
                                if aud.composition_id.as_deref() == Some(id.as_str()) {
                                    ui_meta
                                        .items
                                        .entry((scope.clone(), aud.id.clone()))
                                        .or_default()
                                        .source_duration = Some(dur);
                                }
                            }
                        };
                    sync_wrappers(None, &project.timeline);
                    for (parent_id, parent_comp) in &project.compositions {
                        if parent_id != id {
                            sync_wrappers(Some(parent_id.clone()), &parent_comp.timeline);
                        }
                    }
                }
            }
        }
        Command::UpsertComposition {
            composition_json, ..
        } => {
            update_ui_meta_from_composition_json(ui_meta, composition_json);
        }
        Command::ImportTemplatePackage { package_json } => {
            if let InverseOp::RemoveImportedTemplate { compositions, .. } = undo_op {
                update_ui_meta_from_imported_template(ui_meta, package_json, compositions);
            }
        }
        Command::SetItemKeyframes {
            composition_id,
            item_id,
            keyframes_json,
        } => {
            update_ui_meta_from_item_keyframes_json(
                ui_meta,
                composition_id.as_deref(),
                item_id,
                keyframes_json.as_deref(),
            );
        }
        Command::SetKeyframe {
            composition_id,
            item_id,
            property,
            ..
        } => {
            if matches!(property.as_str(), "position" | "scale" | "anchor") {
                ui_meta.clear_separated_vector_property(
                    composition_id.as_deref(),
                    item_id,
                    property,
                );
            }
        }
        Command::DuplicateItems {
            composition_id,
            copies,
            ..
        } => {
            for copy in copies {
                ui_meta.clone_for_duplicate(
                    composition_id.as_deref(),
                    &copy.source_id,
                    &copy.new_id,
                );
            }
        }
        Command::DeleteSourceRanges { composition_id, .. } => {
            ui_meta.inherit_by_origin(composition_id.as_deref(), project);
        }
        _ => {}
    }
    match undo_op {
        InverseOp::RestoreSplit {
            composition_id,
            left_item_id,
            right_item_id,
            ..
        } => ui_meta.clone_for_split(composition_id.as_deref(), left_item_id, right_item_id),
        InverseOp::RestoreNleEdit {
            composition_id,
            undo,
        } => {
            for (src_id, new_id) in &undo.split_origins {
                ui_meta.clone_for_split(composition_id.as_deref(), src_id, new_id);
            }
        }
        _ => {}
    }
}

pub(crate) fn sync_extension_overlays_on_command(
    overlays: &mut ExtensionOverlayMap,
    cmd: &Command,
) {
    match cmd {
        Command::Batch { commands, .. } => {
            for sub in commands {
                sync_extension_overlays_on_command(overlays, sub);
            }
        }
        Command::PatchItems {
            composition_id,
            patches_json,
            ..
        } => {
            let mut scratch = SessionUiMeta::default();
            update_ui_meta_from_patch_items_json(
                &mut scratch,
                overlays,
                composition_id.as_deref(),
                patches_json,
            );
        }
        _ => {}
    }
}

pub(crate) fn apply_shadow_removals_step(
    map: &mut ShadowRemovalMap,
    cmd: &Command,
    undo_op: &InverseOp,
    project: &Project,
    overlaid_comp_ids: &[String],
) {
    if let (Command::Batch { commands, .. }, InverseOp::RestoreBatch { steps, .. }) = (cmd, undo_op)
    {
        for (sub_cmd, (sub_undo, _)) in commands.iter().zip(steps.iter()) {
            apply_shadow_removals_step(map, sub_cmd, sub_undo, project, overlaid_comp_ids);
        }
        return;
    }
    match cmd {
        Command::InsertItems {
            composition_id,
            items_json,
            ..
        } => map.update_from_items_json(composition_id.as_deref(), items_json),
        Command::PatchItems {
            composition_id,
            patches_json,
            ..
        } => map.update_from_patch_items_json(composition_id.as_deref(), patches_json),
        Command::UpsertComposition {
            composition_json, ..
        } => {
            let is_overlaid = matches!(
                undo_op,
                InverseOp::RestoreUpsertedComposition { id, .. }
                    if overlaid_comp_ids.iter().any(|oid| oid == id)
            );
            if !is_overlaid {
                map.update_from_composition_json(composition_json);
            }
        }
        Command::DuplicateItems {
            composition_id,
            copies,
            ..
        } => {
            for copy in copies {
                map.clone_for_split(composition_id.as_deref(), &copy.source_id, &copy.new_id);
            }
        }
        Command::DeleteSourceRanges { composition_id, .. } => {
            map.inherit_by_origin(composition_id.as_deref(), project);
        }
        _ => {}
    }
    match undo_op {
        InverseOp::RestoreSplit {
            composition_id,
            left_item_id,
            right_item_id,
            ..
        } => map.clone_for_split(composition_id.as_deref(), left_item_id, right_item_id),
        InverseOp::RestoreNleEdit {
            composition_id,
            undo,
        } => {
            for (src_id, new_id) in &undo.split_origins {
                map.clone_for_split(composition_id.as_deref(), src_id, new_id);
            }
            if !undo.join_merges.is_empty() {
                map.merge_for_join(composition_id.as_deref(), &undo.join_merges);
            }
        }
        _ => {}
    }
}
