use std::collections::HashSet;

use crate::commands::{Command, InverseOp, RemovedItemSnapshot, TrackKind};
use crate::project::io::{
    ShadowRemovalMap, apply_set_ui_meta, update_ui_meta_from_composition_json,
    update_ui_meta_from_imported_template, update_ui_meta_from_insert_items_json,
    update_ui_meta_from_item_keyframes_json, update_ui_meta_from_patch_items_json,
    update_ui_meta_from_tracks_json,
};
use crate::project::{Content, Project};
use crate::ui_meta::{ExtensionOverlayMap, ItemDisplayMeta, SessionUiMeta, TrackDisplayMeta};

fn text_style_plain_text(ts: &crate::text::TextStyle) -> String {
    if !ts.spans.is_empty() {
        ts.spans
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        ts.text.clone()
    }
}

/// Matches `buildTextItemLabelFromText` in `editor-ui/src/shared/utils/text-item-spans.ts`.
fn build_text_item_label_from_text(text: &str) -> String {
    let first_line = text.split('\n').next().unwrap_or("").trim();
    if first_line.is_empty() {
        "Text".to_owned()
    } else {
        first_line.to_owned()
    }
}

fn mark_present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let _ = <serde::de::IgnoredAny as serde::Deserialize>::deserialize(d)?;
    Ok(true)
}

#[derive(serde::Deserialize)]
struct ExplicitLabelProbe {
    id: Option<String>,
    #[serde(default, rename = "label", deserialize_with = "mark_present")]
    has_label: bool,
}

fn explicit_label_ids_in_patches(patches_json: &str) -> HashSet<String> {
    let Ok(list) = serde_json::from_str::<Vec<ExplicitLabelProbe>>(patches_json) else {
        return HashSet::new();
    };
    list.into_iter()
        .filter(|e| e.has_label)
        .filter_map(|e| e.id)
        .collect()
}

fn sync_auto_text_labels_for_patch(
    ui_meta: &mut SessionUiMeta,
    composition_id: &Option<String>,
    patches_json: &str,
    undo_op: &InverseOp,
    project: &Project,
) {
    let InverseOp::RestoreItems(undo) = undo_op else {
        return;
    };
    let tl = match composition_id.as_deref() {
        None => &project.timeline,
        Some(cid) => match project.compositions.get(cid) {
            Some(c) => &c.timeline,
            None => return,
        },
    };
    let explicit_labels = explicit_label_ids_in_patches(patches_json);
    for (item_id, old_snapshot) in &undo.items {
        if explicit_labels.contains(item_id) {
            continue;
        }
        let Some(RemovedItemSnapshot::Layer(_, old_layer)) = old_snapshot else {
            continue;
        };
        let Content::Text(old_ts) = &old_layer.content else {
            continue;
        };
        let Some(Content::Text(new_ts)) = tl.layer(item_id).map(|l| &l.content) else {
            continue;
        };
        let old_text = text_style_plain_text(old_ts);
        let new_text = text_style_plain_text(new_ts);
        if old_text == new_text {
            continue;
        }
        let old_auto = build_text_item_label_from_text(&old_text);
        let new_auto = build_text_item_label_from_text(&new_text);
        let key = (composition_id.clone(), item_id.clone());
        let current_label = ui_meta.items.get(&key).and_then(|m| m.label.as_deref());
        let should_follow = match current_label {
            None => true,
            Some(lbl) => lbl == old_auto || lbl == old_text,
        };
        if should_follow {
            ui_meta.items.entry(key).or_default().label = Some(new_auto);
        }
    }
}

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

/// Returns `true` if `cmd` can remove or replace any track, item, or composition (requiring
/// `prune_missing` on sidecar maps). Exhaustive so new destructive commands default safely.
pub(crate) fn command_may_remove_entities(cmd: &Command) -> bool {
    match cmd {
        Command::RemoveTrack { .. }
        | Command::RemoveItem { .. }
        | Command::RippleDelete { .. }
        | Command::SetTracks { .. }
        | Command::PatchItems { .. }
        | Command::RemoveItems { .. }
        | Command::DeleteComposition { .. }
        | Command::UpsertComposition { .. }
        | Command::DeleteSourceRanges { .. }
        | Command::InsertEdit(_)
        | Command::OverwriteEdit(_)
        | Command::RippleTrim { .. }
        | Command::RollTrim { .. }
        | Command::SlipTrim { .. }
        | Command::SlideTrim { .. }
        | Command::SplitItems { .. }
        | Command::EdgeTrim { .. }
        | Command::InsertFreezeFrame { .. }
        | Command::JoinItems { .. }
        | Command::RateStretch { .. }
        | Command::SetSpeedCurve { .. }
        | Command::RippleDeleteItems { .. }
        | Command::CloseGap { .. }
        | Command::CreateMulticamSequence { .. }
        | Command::FlattenMulticam { .. } => true,
        Command::Batch { commands, .. } => commands.iter().any(command_may_remove_entities),
        Command::AddTrack { .. }
        | Command::UpdateTrack { .. }
        | Command::AddLayer { .. }
        | Command::MoveItem { .. }
        | Command::TrimItem { .. }
        | Command::SplitClip { .. }
        | Command::SetTransform { .. }
        | Command::SetCrop { .. }
        | Command::SetFit { .. }
        | Command::SetGuide { .. }
        | Command::SetItemEnabled { .. }
        | Command::SetBlendMode { .. }
        | Command::SetMotionBlur { .. }
        | Command::AddTransition { .. }
        | Command::RemoveTransition { .. }
        | Command::SetKeyframe { .. }
        | Command::RemoveKeyframe { .. }
        | Command::ClearKeyframeLane { .. }
        | Command::SetPropertyLink { .. }
        | Command::RemovePropertyLink { .. }
        | Command::SetPropertyExpression { .. }
        | Command::RemovePropertyExpression { .. }
        | Command::AddEffect { .. }
        | Command::RemoveEffect { .. }
        | Command::UpdateEffectParam { .. }
        | Command::SetEffectEnabled { .. }
        | Command::ReorderEffects { .. }
        | Command::SetMaskExpansion { .. }
        | Command::SetMaskBooleanMode { .. }
        | Command::AddLayerStyle { .. }
        | Command::RemoveLayerStyle { .. }
        | Command::CreateComposition { .. }
        | Command::UpdateComposition { .. }
        | Command::SetAudioBusState { .. }
        | Command::InsertItems { .. }
        | Command::MoveItems { .. }
        | Command::DuplicateItems { .. }
        | Command::UpdateTransition { .. }
        | Command::SetItemKeyframes { .. }
        | Command::SetItemEffects { .. }
        | Command::SetTimeRemap { .. }
        | Command::SetProjectMetadata { .. }
        | Command::SetMediaPath { .. }
        | Command::RemoveMediaPath { .. }
        | Command::SetMarkers { .. }
        | Command::SetTimelineInOut { .. }
        | Command::SetUiMeta { .. }
        | Command::AddAudioBus { .. }
        | Command::RemoveAudioBus { .. }
        | Command::UpdateMixerStrip { .. }
        | Command::SetAudioSend { .. }
        | Command::RemoveAudioSend { .. }
        | Command::SetAutomation { .. }
        | Command::RecordAutomation { .. }
        | Command::MapClipChannels { .. }
        | Command::SetStripDsp { .. }
        | Command::UpdateStripDsp { .. }
        | Command::BypassStripDsp { .. }
        | Command::ReorderStripDsp { .. }
        | Command::NormalizeStripLoudness { .. }
        | Command::AddAudioPlugin { .. }
        | Command::RemoveAudioPlugin { .. }
        | Command::BypassAudioPlugin { .. }
        | Command::SetAudioPluginParam { .. }
        | Command::ReorderAudioPlugins { .. }
        | Command::SetExpressionControl { .. }
        | Command::RemoveExpressionControl { .. }
        | Command::SetCompositionControls { .. }
        | Command::SetCompositionControlOverride { .. }
        | Command::ImportTemplatePackage { .. }
        | Command::ApplyPointTrack { .. }
        | Command::ApplyPlanarTrack { .. }
        | Command::ApplyMaskTrack { .. }
        | Command::AddTextAnimator { .. }
        | Command::RemoveTextAnimator { .. }
        | Command::SetTextAnimators { .. }
        | Command::SetTextPath { .. }
        | Command::SetLayer3d { .. }
        | Command::SetTransform3d { .. }
        | Command::AddCamera { .. }
        | Command::UpdateCamera { .. }
        | Command::SteerCamera { .. }
        | Command::AddNull3d { .. }
        | Command::AddLight3d { .. }
        | Command::RemoveCamera { .. }
        | Command::UpdateLight3d { .. }
        | Command::RemoveLight3d { .. }
        | Command::SetExtrusion { .. }
        | Command::SetScene3dSettings { .. }
        | Command::SetMaterial3d { .. }
        | Command::AddGltfModel { .. }
        | Command::ApplyCameraSolve { .. }
        | Command::SwitchMulticamAngle { .. } => false,
    }
}

fn undo_op_splits_or_joins(undo_op: &InverseOp) -> bool {
    match undo_op {
        InverseOp::RestoreSplit { .. } | InverseOp::RestoreNleEdit { .. } => true,
        InverseOp::RestoreBatch { steps, .. } => {
            steps.iter().any(|(sub, _)| undo_op_splits_or_joins(sub))
        }
        _ => false,
    }
}

pub(crate) fn command_touches_ui_meta(cmd: &Command, undo_op: &InverseOp) -> bool {
    if command_can_add_ui_meta(cmd)
        || command_may_remove_entities(cmd)
        || undo_op_splits_or_joins(undo_op)
    {
        return true;
    }
    match cmd {
        Command::SetItemKeyframes { .. }
        | Command::DuplicateItems { .. }
        | Command::DeleteSourceRanges { .. } => true,
        Command::SetKeyframe { property, .. } => {
            matches!(property.as_str(), "position" | "scale" | "anchor")
        }
        Command::Batch { commands, .. } => {
            if let InverseOp::RestoreBatch { steps, .. } = undo_op {
                commands
                    .iter()
                    .zip(steps.iter())
                    .any(|(c, (u, _))| command_touches_ui_meta(c, u))
            } else {
                true
            }
        }
        _ => false,
    }
}

pub(crate) fn command_touches_shadow_removals(cmd: &Command, undo_op: &InverseOp) -> bool {
    if command_can_add_shadow_removals(cmd)
        || command_may_remove_entities(cmd)
        || undo_op_splits_or_joins(undo_op)
    {
        return true;
    }
    match cmd {
        Command::DuplicateItems { .. } | Command::DeleteSourceRanges { .. } => true,
        Command::Batch { commands, .. } => {
            if let InverseOp::RestoreBatch { steps, .. } = undo_op {
                commands
                    .iter()
                    .zip(steps.iter())
                    .any(|(c, (u, _))| command_touches_shadow_removals(c, u))
            } else {
                true
            }
        }
        _ => false,
    }
}

pub(crate) fn command_touches_extension_overlays(cmd: &Command) -> bool {
    match cmd {
        Command::PatchItems { .. } => true,
        Command::Batch { commands, .. } => commands.iter().any(command_touches_extension_overlays),
        _ => false,
    }
}

/// Returns `true` if applying `inv` during `Session::undo` can remove any track, item, or
/// composition (requiring `prune_missing` on sidecars). Exhaustive so new inverses stay safe.
pub(crate) fn inverse_may_remove_entities(inv: &InverseOp) -> bool {
    match inv {
        InverseOp::RemoveTrack { .. }
        | InverseOp::RemoveAddedLayer { .. }
        | InverseOp::RestoreSplit { .. }
        | InverseOp::RemoveComposition { .. }
        | InverseOp::RestoreUpsertedComposition { .. }
        | InverseOp::RestoreTracksAndOrphans(_)
        | InverseOp::RestoreItems(_)
        | InverseOp::RemoveDuplicatedItems(_)
        | InverseOp::RestorePatchedSections { .. }
        | InverseOp::RestoreChannelMap { .. }
        | InverseOp::RemoveImportedTemplate { .. }
        | InverseOp::RestoreNleEdit { .. }
        | InverseOp::RestoreScene3d(_)
        | InverseOp::RestoreScene3dLights(_)
        | InverseOp::RestoreCameraSolve(_)
        | InverseOp::RestoreMulticam(_)
        | InverseOp::RestoreMulticamSwitch(_) => true,
        InverseOp::RestoreBatch { steps, .. } => steps
            .iter()
            .any(|(sub, _)| inverse_may_remove_entities(sub)),
        InverseOp::RestoreTrack { .. }
        | InverseOp::RestoreTrackProps { .. }
        | InverseOp::RestoreRemovedItem { .. }
        | InverseOp::RestoreMove { .. }
        | InverseOp::RestoreTrim { .. }
        | InverseOp::RestoreRippleDelete { .. }
        | InverseOp::RestoreTransform { .. }
        | InverseOp::RestoreCrop { .. }
        | InverseOp::RestoreFit { .. }
        | InverseOp::RestoreGuide { .. }
        | InverseOp::RestoreItemEnabled { .. }
        | InverseOp::RestoreBlendMode { .. }
        | InverseOp::RestoreMotionBlur { .. }
        | InverseOp::RemoveTransition { .. }
        | InverseOp::RestoreTransition { .. }
        | InverseOp::RestoreKeyframes { .. }
        | InverseOp::RestoreEffects { .. }
        | InverseOp::RestoreEffectParam { .. }
        | InverseOp::RestoreEffectEnabled { .. }
        | InverseOp::RestoreMaskExpansion { .. }
        | InverseOp::RestoreMaskBooleanMode { .. }
        | InverseOp::RestoreLayerStyles { .. }
        | InverseOp::RestoreComposition { .. }
        | InverseOp::RestoreCompositionMeta { .. }
        | InverseOp::RestoreAudioBusState { .. }
        | InverseOp::RestoreRemovedItems(_)
        | InverseOp::RestoreMovedItems(_)
        | InverseOp::RestoreUpdatedTransition { .. }
        | InverseOp::RestoreTimeRemap { .. }
        | InverseOp::RestoreProjectMetadata { .. }
        | InverseOp::RestoreMediaPath { .. }
        | InverseOp::RestoreMarkers { .. }
        | InverseOp::RestoreUiMeta { .. }
        | InverseOp::RestoreMixer { .. }
        | InverseOp::RestoreControlOverride { .. }
        | InverseOp::RestoreTrackBinding(_)
        | InverseOp::RestoreTextAnimators { .. }
        | InverseOp::RestoreTextPath { .. }
        | InverseOp::RestoreScene3dSettings(_) => false,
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
            sync_auto_text_labels_for_patch(
                ui_meta,
                composition_id,
                patches_json,
                undo_op,
                project,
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
                let max_dur = project
                    .compositions
                    .get(id)
                    .map(|c| c.duration_in_frames)
                    .filter(|&d| d > 0);
                if let Some(cmeta) = ui_meta.compositions.get_mut(id) {
                    let old_pair = (cmeta.in_out.in_point, cmeta.in_out.out_point);
                    if let Some(p) = &mut cmeta.in_out.in_point {
                        *p = crate::commands::composition_fps::scale_frame_i64(*p, ratio);
                    }
                    if let Some(p) = &mut cmeta.in_out.out_point {
                        *p = crate::commands::composition_fps::scale_frame_i64(*p, ratio);
                    }
                    if let Some(dur) = max_dur {
                        if let Some(p) = &mut cmeta.in_out.in_point {
                            *p = (*p).min(dur.saturating_sub(1));
                        }
                        if let Some(p) = &mut cmeta.in_out.out_point {
                            *p = (*p).min(dur);
                        }
                    }
                    if let (Some(old_in), Some(old_out)) = old_pair
                        && old_out > old_in
                        && let (Some(new_in), Some(new_out)) =
                            (&mut cmeta.in_out.in_point, &mut cmeta.in_out.out_point)
                        && *new_out <= *new_in
                    {
                        if let Some(dur) = max_dur {
                            if *new_in < dur {
                                *new_out = (*new_in).saturating_add(1).min(dur);
                            } else {
                                *new_out = dur;
                                *new_in = dur.saturating_sub(1);
                            }
                        } else {
                            *new_out = (*new_in).saturating_add(1);
                        }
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
