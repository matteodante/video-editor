use serde_json::{Map, Value, json};

use super::keyframes::keyframes_to_value;
use super::patch::ShadowRemovalMap;
use super::ui_meta_io::{apply_single_item_extension_overlays, apply_single_item_ui_meta};
use super::write::serialize_item_in_timeline_full;
use crate::commands::{ChangeKind, Command, SessionDelta};
use crate::project::Project;
use crate::ui_meta::{ExtensionOverlayMap, SessionUiMeta};

const MAX_DELTA_PATCH_ITEMS: usize = 64;

/// Exhaustive allowlist of commands whose entire persisted effect fits inside an in-place
/// single-scope item delta patch (`items`, `keyframes`, `separatedVectorProperties`, item display
/// metadata/overlays, and active composition duration). Any structural, cross-scope, track,
/// transition, camera/light, scene3d, audio-mixer, marker, or project-metadata command (including
/// inside a `Batch`) returns `false` so the UI falls back to a full snapshot.
fn command_allows_delta_patch(cmd: &Command) -> bool {
    match cmd {
        Command::MoveItem { .. }
        | Command::TrimItem { .. }
        | Command::MoveItems { .. }
        | Command::PatchItems { .. }
        | Command::SetTransform { .. }
        | Command::SetCrop { .. }
        | Command::SetFit { .. }
        | Command::SetGuide { .. }
        | Command::SetItemEnabled { .. }
        | Command::SetBlendMode { .. }
        | Command::SetMotionBlur { .. }
        | Command::SetKeyframe { .. }
        | Command::RemoveKeyframe { .. }
        | Command::ClearKeyframeLane { .. }
        | Command::SetItemKeyframes { .. }
        | Command::SetPropertyLink { .. }
        | Command::RemovePropertyLink { .. }
        | Command::SetPropertyExpression { .. }
        | Command::RemovePropertyExpression { .. }
        | Command::AddEffect { .. }
        | Command::RemoveEffect { .. }
        | Command::UpdateEffectParam { .. }
        | Command::SetEffectEnabled { .. }
        | Command::ReorderEffects { .. }
        | Command::SetItemEffects { .. }
        | Command::SetMaskExpansion { .. }
        | Command::SetMaskBooleanMode { .. }
        | Command::AddLayerStyle { .. }
        | Command::RemoveLayerStyle { .. }
        | Command::SetTimeRemap { .. }
        | Command::SetExpressionControl { .. }
        | Command::RemoveExpressionControl { .. }
        | Command::SetCompositionControlOverride { .. }
        | Command::RippleTrim { .. }
        | Command::RollTrim { .. }
        | Command::SlipTrim { .. }
        | Command::SlideTrim { .. }
        | Command::EdgeTrim { .. }
        | Command::RateStretch { .. }
        | Command::SetSpeedCurve { .. }
        | Command::ApplyPointTrack { .. }
        | Command::ApplyPlanarTrack { .. }
        | Command::ApplyMaskTrack { .. }
        | Command::AddTextAnimator { .. }
        | Command::RemoveTextAnimator { .. }
        | Command::SetTextAnimators { .. }
        | Command::SetTextPath { .. }
        | Command::SetLayer3d { .. }
        | Command::SetTransform3d { .. }
        | Command::SetExtrusion { .. }
        | Command::SetMaterial3d { .. } => true,

        Command::Batch {
            cross_scope,
            commands,
            ..
        } => !cross_scope && commands.iter().all(command_allows_delta_patch),

        Command::AddTrack { .. }
        | Command::RemoveTrack { .. }
        | Command::UpdateTrack { .. }
        | Command::SetTracks { .. }
        | Command::AddLayer { .. }
        | Command::RemoveItem { .. }
        | Command::SplitClip { .. }
        | Command::RippleDelete { .. }
        | Command::InsertItems { .. }
        | Command::RemoveItems { .. }
        | Command::DuplicateItems { .. }
        | Command::InsertEdit(_)
        | Command::OverwriteEdit(_)
        | Command::SplitItems { .. }
        | Command::InsertFreezeFrame { .. }
        | Command::JoinItems { .. }
        | Command::RippleDeleteItems { .. }
        | Command::CloseGap { .. }
        | Command::DeleteSourceRanges { .. }
        | Command::AddTransition { .. }
        | Command::RemoveTransition { .. }
        | Command::UpdateTransition { .. }
        | Command::CreateComposition { .. }
        | Command::DeleteComposition { .. }
        | Command::UpdateComposition { .. }
        | Command::UpsertComposition { .. }
        | Command::SetCompositionControls { .. }
        | Command::ImportTemplatePackage { .. }
        | Command::SetProjectMetadata { .. }
        | Command::SetMediaPath { .. }
        | Command::RemoveMediaPath { .. }
        | Command::SetMarkers { .. }
        | Command::SetTimelineInOut { .. }
        | Command::SetUiMeta { .. }
        | Command::SetAudioBusState { .. }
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
        | Command::AddCamera { .. }
        | Command::UpdateCamera { .. }
        | Command::RemoveCamera { .. }
        | Command::SteerCamera { .. }
        | Command::AddNull3d { .. }
        | Command::AddLight3d { .. }
        | Command::UpdateLight3d { .. }
        | Command::RemoveLight3d { .. }
        | Command::SetScene3dSettings { .. }
        | Command::AddGltfModel { .. }
        | Command::ApplyCameraSolve { .. }
        | Command::CreateMulticamSequence { .. }
        | Command::SwitchMulticamAngle { .. }
        | Command::FlattenMulticam { .. } => false,
    }
}

/// Builds a compact incremental JSON patch payload for single-scope, in-place item edits
/// (`transforms`, `effects`, `keyframes`, non-structural `items`). Returns `None` for any
/// structural, cross-scope, camera/light, scene3d, track, transition, or metadata mutation so the
/// UI falls back cleanly to a full `projectJson()` snapshot.
pub(crate) fn serialize_session_delta_patch(
    project: &Project,
    shadow_removals: &ShadowRemovalMap,
    ui_meta: &SessionUiMeta,
    extension_overlays: &ExtensionOverlayMap,
    delta: &SessionDelta,
    command: Option<&Command>,
) -> Option<String> {
    if command.is_some_and(|cmd| !command_allows_delta_patch(cmd)) {
        return None;
    }
    if delta.affected_item_ids.is_empty()
        || delta.affected_item_ids.len() > MAX_DELTA_PATCH_ITEMS
        || !delta.transition_breakages.is_empty()
        || !delta.split_origins.is_empty()
    {
        return None;
    }
    if delta.changes.iter().any(|c| {
        !matches!(
            c,
            ChangeKind::Items
                | ChangeKind::Transforms
                | ChangeKind::Effects
                | ChangeKind::Keyframes
        )
    }) {
        return None;
    }
    if matches!(
        delta.command.as_str(),
        "insertItems"
            | "removeItems"
            | "removeItem"
            | "rippleDeleteItems"
            | "rippleDelete"
            | "closeGap"
            | "splitItems"
            | "splitClip"
            | "duplicateItems"
            | "joinItems"
            | "insertFreezeFrame"
            | "insertEdit"
            | "overwriteEdit"
            | "deleteSourceRanges"
            | "addLayer"
            | "addCamera"
            | "updateCamera"
            | "removeCamera"
            | "steerCamera"
            | "addLight3d"
            | "updateLight3d"
            | "removeLight3d"
            | "setScene3dSettings"
            | "addNull3d"
            | "addGltfModel"
            | "applyCameraSolve"
            | "createMulticamSequence"
            | "switchMulticamAngle"
            | "flattenMulticam"
            | "importTemplatePackage"
            | "setTracks"
            | "setMarkers"
            | "setTimelineInOut"
            | "setUiMeta"
            | "mapClipChannels"
    ) {
        return None;
    }

    let comp_id = delta.composition_id.as_deref();
    let (tl, comp_dur) = match comp_id {
        None => (&project.timeline, None),
        Some(cid) => {
            let comp = project.compositions.get(cid)?;
            (&comp.timeline, Some(comp.duration_in_frames))
        }
    };
    let expected_item_count = tl.layers.len()
        + tl.masks.len()
        + tl.controllers.len()
        + tl.adjustments.len()
        + tl.audio.len();

    let mut items_map = Map::with_capacity(delta.affected_item_ids.len());
    let mut keyframes_map = Map::with_capacity(delta.affected_item_ids.len());
    let mut sep_map = Map::with_capacity(delta.affected_item_ids.len());
    let comp_key = comp_id.map(str::to_owned);

    for id in &delta.affected_item_ids {
        if items_map.contains_key(id) {
            continue;
        }
        let mut item_val = serialize_item_in_timeline_full(tl, id)?;
        if let Some(obj) = item_val.as_object_mut() {
            shadow_removals.apply_to_item_object(obj, comp_id, id);
            apply_single_item_ui_meta(obj, comp_id, id, ui_meta);
            apply_single_item_extension_overlays(obj, comp_id, id, extension_overlays);
        }
        items_map.insert(id.clone(), item_val);

        let kf_val = tl
            .keyframes
            .get(id)
            .map_or(Value::Null, |kf| keyframes_to_value(id, kf));
        keyframes_map.insert(id.clone(), kf_val);

        let sep_val = ui_meta
            .separated_vector_properties
            .get(&(comp_key.clone(), id.clone()))
            .filter(|v| !v.is_empty())
            .map_or(Value::Null, |props| {
                Value::Array(props.iter().cloned().map(Value::String).collect())
            });
        sep_map.insert(id.clone(), sep_val);
    }

    let mut patch = Map::new();
    patch.insert("kind".into(), Value::String("items".into()));
    patch.insert(
        "compositionId".into(),
        comp_id.map_or(Value::Null, |s| Value::String(s.to_owned())),
    );
    patch.insert("expectedItemCount".into(), json!(expected_item_count));
    if let Some(dur) = comp_dur {
        patch.insert("compositionDurationInFrames".into(), json!(dur));
    }
    patch.insert("items".into(), Value::Object(items_map));
    patch.insert("keyframes".into(), Value::Object(keyframes_map));
    patch.insert("separatedVectorProperties".into(), Value::Object(sep_map));
    serde_json::to_string(&Value::Object(patch)).ok()
}
