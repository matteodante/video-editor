//! Typed entity-ID extraction from [`Command`] and cross-scope lookup hints for `NotFound`.

use editor_core::commands::Command;
use editor_core::project::Project;
use serde_json::Value;

/// A scope-aware entity ID referenced by a parsed [`Command`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopedIdRef {
    pub requested_scope: Option<String>,
    pub id: String,
}

/// Where a missing ID was actually found in another scope of the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeHint {
    pub message_suffix: String,
    /// `Some(comp_id)` when the ID lives in a composition; `None` when it lives in the main timeline.
    pub composition_id: Option<String>,
}

/// Collects every scoped entity ID referenced by `cmd` without parsing error prose.
pub fn command_id_refs(cmd: &Command) -> Vec<ScopedIdRef> {
    let mut out = Vec::new();
    collect_command_id_refs(cmd, None, &mut out);
    out
}

fn scope_of<'a>(c: &'a Option<String>, inherited: Option<&'a str>) -> Option<&'a str> {
    c.as_deref().or(inherited)
}

fn push_ref(out: &mut Vec<ScopedIdRef>, scope: Option<&str>, id: &str) {
    if !id.is_empty() {
        out.push(ScopedIdRef {
            requested_scope: scope.map(str::to_owned),
            id: id.to_owned(),
        });
    }
}

fn push_opt_ref(out: &mut Vec<ScopedIdRef>, scope: Option<&str>, id: Option<&str>) {
    if let Some(id) = id {
        push_ref(out, scope, id);
    }
}

fn collect_command_id_refs(cmd: &Command, inherited: Option<&str>, out: &mut Vec<ScopedIdRef>) {
    match cmd {
        Command::RemoveTrack { composition_id, id }
        | Command::UpdateTrack {
            composition_id, id, ..
        } => {
            push_ref(out, scope_of(composition_id, inherited), id);
        }
        Command::AddLayer {
            composition_id,
            spec,
        } => {
            push_ref(out, scope_of(composition_id, inherited), &spec.track_id);
        }
        Command::RemoveItem {
            composition_id,
            item_id,
        }
        | Command::TrimItem {
            composition_id,
            item_id,
            ..
        }
        | Command::SplitClip {
            composition_id,
            item_id,
            ..
        }
        | Command::RippleDelete {
            composition_id,
            item_id,
        }
        | Command::SetTransform {
            composition_id,
            item_id,
            ..
        }
        | Command::SetCrop {
            composition_id,
            item_id,
            ..
        }
        | Command::SetFit {
            composition_id,
            item_id,
            ..
        }
        | Command::SetGuide {
            composition_id,
            item_id,
            ..
        }
        | Command::SetItemEnabled {
            composition_id,
            item_id,
            ..
        }
        | Command::SetBlendMode {
            composition_id,
            item_id,
            ..
        }
        | Command::SetMotionBlur {
            composition_id,
            item_id,
            ..
        }
        | Command::SetKeyframe {
            composition_id,
            item_id,
            ..
        }
        | Command::RemoveKeyframe {
            composition_id,
            item_id,
            ..
        }
        | Command::ClearKeyframeLane {
            composition_id,
            item_id,
            ..
        }
        | Command::RemovePropertyLink {
            composition_id,
            item_id,
            ..
        }
        | Command::SetPropertyExpression {
            composition_id,
            item_id,
            ..
        }
        | Command::RemovePropertyExpression {
            composition_id,
            item_id,
            ..
        }
        | Command::AddEffect {
            composition_id,
            item_id,
            ..
        }
        | Command::RemoveEffect {
            composition_id,
            item_id,
            ..
        }
        | Command::UpdateEffectParam {
            composition_id,
            item_id,
            ..
        }
        | Command::SetEffectEnabled {
            composition_id,
            item_id,
            ..
        }
        | Command::ReorderEffects {
            composition_id,
            item_id,
            ..
        }
        | Command::SetMaskExpansion {
            composition_id,
            item_id,
            ..
        }
        | Command::SetMaskBooleanMode {
            composition_id,
            item_id,
            ..
        }
        | Command::AddLayerStyle {
            composition_id,
            item_id,
            ..
        }
        | Command::RemoveLayerStyle {
            composition_id,
            item_id,
            ..
        }
        | Command::SetItemKeyframes {
            composition_id,
            item_id,
            ..
        }
        | Command::SetItemEffects {
            composition_id,
            item_id,
            ..
        }
        | Command::SetTimeRemap {
            composition_id,
            item_id,
            ..
        }
        | Command::MapClipChannels {
            composition_id,
            item_id,
            ..
        }
        | Command::SetExpressionControl {
            composition_id,
            item_id,
            ..
        }
        | Command::RemoveExpressionControl {
            composition_id,
            item_id,
            ..
        }
        | Command::SetCompositionControlOverride {
            composition_id,
            item_id,
            ..
        }
        | Command::ApplyPointTrack {
            composition_id,
            item_id,
            ..
        }
        | Command::ApplyPlanarTrack {
            composition_id,
            item_id,
            ..
        }
        | Command::ApplyMaskTrack {
            composition_id,
            item_id,
            ..
        }
        | Command::AddTextAnimator {
            composition_id,
            item_id,
            ..
        }
        | Command::RemoveTextAnimator {
            composition_id,
            item_id,
            ..
        }
        | Command::SetTextAnimators {
            composition_id,
            item_id,
            ..
        }
        | Command::SetTextPath {
            composition_id,
            item_id,
            ..
        }
        | Command::SetLayer3d {
            composition_id,
            item_id,
            ..
        }
        | Command::SetTransform3d {
            composition_id,
            item_id,
            ..
        }
        | Command::SetExtrusion {
            composition_id,
            item_id,
            ..
        }
        | Command::SetMaterial3d {
            composition_id,
            item_id,
            ..
        }
        | Command::InsertFreezeFrame {
            composition_id,
            item_id,
            ..
        }
        | Command::SwitchMulticamAngle {
            composition_id,
            item_id,
            ..
        } => {
            push_ref(out, scope_of(composition_id, inherited), item_id);
        }
        Command::MoveItem {
            composition_id,
            item_id,
            new_track_id,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            push_ref(out, s, item_id);
            push_opt_ref(out, s, new_track_id.as_deref());
        }
        Command::SetPropertyLink {
            composition_id,
            item_id,
            source_item_id,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            push_ref(out, s, item_id);
            push_ref(out, s, source_item_id);
        }
        Command::AddTransition {
            composition_id,
            transition,
        } => {
            let s = scope_of(composition_id, inherited);
            push_ref(out, s, &transition.left_clip_id);
            push_ref(out, s, &transition.right_clip_id);
            push_ref(out, s, &transition.track_id);
        }
        Command::RemoveTransition {
            composition_id,
            transition_id,
        }
        | Command::UpdateTransition {
            composition_id,
            transition_id,
            ..
        } => {
            push_ref(out, scope_of(composition_id, inherited), transition_id);
        }
        Command::PatchItems {
            composition_id,
            patches_json,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            if let Ok(Value::Array(patches)) = serde_json::from_str::<Value>(patches_json) {
                for patch in patches {
                    if let Some(id) = patch.get("id").and_then(Value::as_str) {
                        push_ref(out, s, id);
                    }
                    if let Some(tid) = patch.get("trackId").and_then(Value::as_str) {
                        push_ref(out, s, tid);
                    }
                }
            }
        }
        Command::RemoveItems {
            composition_id,
            item_ids,
            ..
        }
        | Command::RippleDeleteItems {
            composition_id,
            item_ids,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            for id in item_ids {
                push_ref(out, s, id);
            }
        }
        Command::MoveItems {
            composition_id,
            moves,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            for m in moves {
                push_ref(out, s, &m.item_id);
                push_opt_ref(out, s, m.new_track_id.as_deref());
            }
        }
        Command::DuplicateItems {
            composition_id,
            copies,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            for c in copies {
                push_ref(out, s, &c.source_id);
                push_ref(out, s, &c.new_track_id);
            }
        }
        Command::DeleteSourceRanges {
            composition_id,
            item_id,
            cuts,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            push_ref(out, s, item_id);
            for cut in cuts {
                push_ref(out, s, &cut.item_id);
            }
        }
        Command::InsertEdit(args) | Command::OverwriteEdit(args) => {
            let s = scope_of(&args.composition_id, inherited);
            push_opt_ref(out, s, args.video_track_id.as_deref());
            push_opt_ref(out, s, args.audio_track_id.as_deref());
        }
        Command::RippleTrim {
            composition_id,
            item_id,
            linked_item_ids,
            ..
        }
        | Command::SlipTrim {
            composition_id,
            item_id,
            linked_item_ids,
            ..
        }
        | Command::SlideTrim {
            composition_id,
            item_id,
            linked_item_ids,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            push_ref(out, s, item_id);
            for id in linked_item_ids {
                push_ref(out, s, id);
            }
        }
        Command::RollTrim {
            composition_id,
            left_item_id,
            right_item_id,
            linked_edits,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            push_ref(out, s, left_item_id);
            push_ref(out, s, right_item_id);
            for pair in linked_edits {
                push_ref(out, s, &pair.left_item_id);
                push_ref(out, s, &pair.right_item_id);
            }
        }
        Command::SplitItems {
            composition_id,
            cuts,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            for cut in cuts {
                push_ref(out, s, &cut.item_id);
            }
        }
        Command::EdgeTrim {
            composition_id,
            item_id,
            linked_item_ids,
            ..
        }
        | Command::SetSpeedCurve {
            composition_id,
            item_id,
            linked_item_ids,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            push_ref(out, s, item_id);
            if let Some(ids) = linked_item_ids {
                for id in ids {
                    push_ref(out, s, id);
                }
            }
        }
        Command::JoinItems {
            composition_id,
            groups,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            for group in groups {
                for id in group {
                    push_ref(out, s, id);
                }
            }
        }
        Command::RateStretch {
            composition_id,
            targets,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            for t in targets {
                push_ref(out, s, &t.item_id);
            }
        }
        Command::CloseGap {
            composition_id,
            track_id,
            ..
        }
        | Command::AddNull3d {
            composition_id,
            track_id,
            ..
        }
        | Command::AddGltfModel {
            composition_id,
            track_id,
            ..
        } => {
            push_ref(out, scope_of(composition_id, inherited), track_id);
        }
        Command::AddCamera {
            composition_id,
            track_id,
            ..
        }
        | Command::AddLight3d {
            composition_id,
            track_id,
            ..
        }
        | Command::ApplyCameraSolve {
            composition_id,
            track_id,
            ..
        } => {
            push_opt_ref(
                out,
                scope_of(composition_id, inherited),
                track_id.as_deref(),
            );
        }
        Command::UpdateCamera {
            composition_id,
            camera_id,
            ..
        }
        | Command::SteerCamera {
            composition_id,
            camera_id,
            ..
        }
        | Command::RemoveCamera {
            composition_id,
            camera_id,
        } => {
            push_ref(out, scope_of(composition_id, inherited), camera_id);
        }
        Command::UpdateLight3d {
            composition_id,
            light_id,
            ..
        }
        | Command::RemoveLight3d {
            composition_id,
            light_id,
        } => {
            push_ref(out, scope_of(composition_id, inherited), light_id);
        }
        Command::CreateMulticamSequence {
            composition_id,
            track_id,
            replace_item_ids,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            push_ref(out, s, track_id);
            for id in replace_item_ids {
                push_ref(out, s, id);
            }
        }
        Command::FlattenMulticam {
            composition_id,
            item_id,
            video_track_id,
            audio_track_id,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            push_ref(out, s, item_id);
            push_opt_ref(out, s, video_track_id.as_deref());
            push_opt_ref(out, s, audio_track_id.as_deref());
        }
        Command::Batch {
            composition_id,
            commands,
            ..
        } => {
            let s = scope_of(composition_id, inherited);
            for sub in commands {
                collect_command_id_refs(sub, s, out);
            }
        }
        Command::AddTrack { .. }
        | Command::CreateComposition { .. }
        | Command::DeleteComposition { .. }
        | Command::UpdateComposition { .. }
        | Command::UpsertComposition { .. }
        | Command::SetAudioBusState { .. }
        | Command::SetTracks { .. }
        | Command::InsertItems { .. }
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
        | Command::SetCompositionControls { .. }
        | Command::ImportTemplatePackage { .. }
        | Command::SetScene3dSettings { .. } => {}
    }
}

/// Looks up any missing ID from `refs` across the project's other scopes (compositions and main
/// timeline) and returns a human-readable hint plus the owning `compositionId`.
pub fn find_not_found_scope_hint(
    what: &str,
    refs: &[ScopedIdRef],
    project: &Project,
) -> Option<ScopeHint> {
    let missing: Vec<&ScopedIdRef> = refs
        .iter()
        .filter(|r| {
            let in_requested = match r.requested_scope.as_deref() {
                None => project.timeline.contains_id(&r.id),
                Some(cid) => project
                    .compositions
                    .get(cid)
                    .is_some_and(|c| c.timeline.contains_id(&r.id)),
            };
            !in_requested
        })
        .collect();

    // Prefer a missing ID mentioned in `what` when a command references multiple IDs.
    let ordered = missing
        .iter()
        .filter(|r| what.contains(&r.id))
        .chain(missing.iter().filter(|r| !what.contains(&r.id)));

    let mut comp_ids: Vec<&str> = project.compositions.keys().map(String::as_str).collect();
    comp_ids.sort();

    for r in ordered {
        if r.requested_scope.is_some() && project.timeline.contains_id(&r.id) {
            return Some(ScopeHint {
                message_suffix: "it is in the main timeline: omit `compositionId`".into(),
                composition_id: None,
            });
        }
        for &cid in &comp_ids {
            if r.requested_scope.as_deref() != Some(cid)
                && project.compositions[cid].timeline.contains_id(&r.id)
            {
                return Some(ScopeHint {
                    message_suffix: format!("it is in composition `{cid}`: pass `compositionId`"),
                    composition_id: Some(cid.to_owned()),
                });
            }
        }
    }
    None
}
