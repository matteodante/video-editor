use super::{
    Command, InverseOp, SessionDelta, SessionError, audio, camera_track, composition, effects,
    keyframes, multicam, nle_trim, scene3d, scene3d_lights, scene3d_settings, scene3d_steer,
    structure, templates, text, timeline, track, transcript,
};
use crate::compose::SceneLookups;
use crate::project::Project;

const MAX_BATCH_DEPTH: usize = 8;

pub(crate) fn execute(
    project: &mut Project,
    cmd: &Command,
) -> Result<(InverseOp, SessionDelta), SessionError> {
    execute_with_depth(project, cmd, SceneLookups::default(), 0)
}

pub(crate) fn execute_with_lookups(
    project: &mut Project,
    cmd: &Command,
    lookups: SceneLookups<'_>,
) -> Result<(InverseOp, SessionDelta), SessionError> {
    execute_with_depth(project, cmd, lookups, 0)
}

fn execute_with_depth(
    project: &mut Project,
    cmd: &Command,
    lookups: SceneLookups<'_>,
    depth: usize,
) -> Result<(InverseOp, SessionDelta), SessionError> {
    let mut delta =
        SessionDelta::for_command(cmd.catalog_name(), cmd.composition_id().map(str::to_owned));
    let inv = match cmd {
        Command::Batch {
            composition_id,
            cross_scope,
            commands,
        } => {
            if depth >= MAX_BATCH_DEPTH {
                return Err(SessionError::Invalid {
                    reason: "batch command nesting exceeds maximum depth".into(),
                });
            }
            if commands.is_empty() {
                return Err(SessionError::Invalid {
                    reason: "batch requires at least one command".into(),
                });
            }
            if !*cross_scope {
                check_batch_scope(composition_id.as_deref(), commands, depth + 1)?;
            }
            let project_snapshot = project.clone();
            let mut steps: Vec<(InverseOp, String)> = Vec::with_capacity(commands.len());
            for sub in commands {
                match execute_with_depth(project, sub, lookups, depth + 1) {
                    Ok((sub_inv, sub_delta)) => {
                        steps.push((sub_inv, sub_delta.command));
                        for kind in sub_delta.changes {
                            if !delta.changes.contains(&kind) {
                                delta.changes.push(kind);
                            }
                        }
                        for id in sub_delta.affected_item_ids {
                            if !delta.affected_item_ids.contains(&id) {
                                delta.affected_item_ids.push(id);
                            }
                        }
                        delta
                            .affected_frame_ranges
                            .extend(sub_delta.affected_frame_ranges);
                        delta
                            .transition_breakages
                            .extend(sub_delta.transition_breakages);
                        delta.split_origins.extend(sub_delta.split_origins);
                        for warning in sub_delta.warnings {
                            if !delta.warnings.contains(&warning) {
                                delta.warnings.push(warning);
                            }
                        }
                    }
                    Err(err) => {
                        *project = project_snapshot;
                        return Err(err);
                    }
                }
            }
            let inv = InverseOp::RestoreBatch {
                composition_id: composition_id.clone(),
                steps,
            };
            if depth == 0
                && command_needs_timeline_validation(cmd)
                && let Err(err) = validate_command_result(project, cmd, &inv)
            {
                *project = project_snapshot;
                return Err(err);
            }
            return Ok((inv, delta));
        }
        Command::AddTrack { .. }
        | Command::RemoveTrack { .. }
        | Command::UpdateTrack { .. }
        | Command::AddLayer { .. }
        | Command::RemoveItem { .. }
        | Command::MoveItem { .. }
        | Command::TrimItem { .. }
        | Command::SplitClip { .. }
        | Command::RippleDelete { .. }
        | Command::SetTransform { .. }
        | Command::SetCrop { .. }
        | Command::SetFit { .. }
        | Command::SetGuide { .. }
        | Command::SetItemEnabled { .. }
        | Command::SetBlendMode { .. }
        | Command::SetMotionBlur { .. }
        | Command::AddTransition { .. }
        | Command::RemoveTransition { .. }
        | Command::SetMarkers { .. }
        | Command::SetTimelineInOut { .. }
        | Command::SetUiMeta { .. } => timeline::exec(project, cmd, &mut delta)?,
        Command::SetTracks { .. }
        | Command::InsertItems { .. }
        | Command::PatchItems { .. }
        | Command::RemoveItems { .. }
        | Command::MoveItems { .. }
        | Command::DuplicateItems { .. }
        | Command::UpdateTransition { .. } => structure::exec(project, cmd, &mut delta)?,
        Command::SetKeyframe { .. }
        | Command::RemoveKeyframe { .. }
        | Command::ClearKeyframeLane { .. }
        | Command::SetItemKeyframes { .. }
        | Command::SetPropertyLink { .. }
        | Command::RemovePropertyLink { .. }
        | Command::SetPropertyExpression { .. }
        | Command::RemovePropertyExpression { .. } => keyframes::exec(project, cmd, &mut delta)?,
        Command::AddEffect { .. }
        | Command::RemoveEffect { .. }
        | Command::UpdateEffectParam { .. }
        | Command::SetEffectEnabled { .. }
        | Command::ReorderEffects { .. }
        | Command::SetItemEffects { .. }
        | Command::SetMaskExpansion { .. }
        | Command::SetMaskBooleanMode { .. }
        | Command::AddLayerStyle { .. }
        | Command::RemoveLayerStyle { .. } => effects::exec(project, cmd, &mut delta)?,
        Command::CreateComposition { .. }
        | Command::DeleteComposition { .. }
        | Command::UpdateComposition { .. }
        | Command::UpsertComposition { .. }
        | Command::SetAudioBusState { .. }
        | Command::SetTimeRemap { .. }
        | Command::SetProjectMetadata { .. }
        | Command::SetMediaPath { .. }
        | Command::RemoveMediaPath { .. } => composition::exec(project, cmd, &mut delta)?,
        Command::AddAudioBus { .. }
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
        | Command::ReorderAudioPlugins { .. } => audio::exec(project, cmd, &mut delta)?,
        Command::DeleteSourceRanges { .. } => transcript::exec(project, cmd, &mut delta)?,
        Command::SetExpressionControl { .. }
        | Command::RemoveExpressionControl { .. }
        | Command::SetCompositionControls { .. }
        | Command::SetCompositionControlOverride { .. }
        | Command::ImportTemplatePackage { .. } => templates::exec(project, cmd, &mut delta)?,
        Command::InsertEdit(_)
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
        | Command::CloseGap { .. } => nle_trim::exec(project, cmd, &mut delta)?,
        Command::ApplyPointTrack { .. }
        | Command::ApplyPlanarTrack { .. }
        | Command::ApplyMaskTrack { .. } => track::exec(project, cmd, &mut delta)?,
        Command::AddTextAnimator { .. }
        | Command::RemoveTextAnimator { .. }
        | Command::SetTextAnimators { .. }
        | Command::SetTextPath { .. } => text::exec(project, cmd, &mut delta)?,
        Command::SetLayer3d { .. }
        | Command::SetTransform3d { .. }
        | Command::AddCamera { .. }
        | Command::UpdateCamera { .. }
        | Command::RemoveCamera { .. }
        | Command::AddNull3d { .. } => scene3d::exec(project, cmd, &mut delta)?,
        Command::SteerCamera { .. } => scene3d_steer::exec(project, cmd, lookups, &mut delta)?,
        Command::AddLight3d { .. }
        | Command::UpdateLight3d { .. }
        | Command::RemoveLight3d { .. }
        | Command::SetExtrusion { .. }
        | Command::AddGltfModel { .. } => scene3d_lights::exec(project, cmd, &mut delta)?,
        Command::SetScene3dSettings { .. } | Command::SetMaterial3d { .. } => {
            scene3d_settings::exec(project, cmd, &mut delta)?
        }
        Command::ApplyCameraSolve { .. } => camera_track::exec(project, cmd, &mut delta)?,
        Command::CreateMulticamSequence { .. }
        | Command::SwitchMulticamAngle { .. }
        | Command::FlattenMulticam { .. } => multicam::exec(project, cmd, &mut delta)?,
    };
    if depth == 0
        && command_needs_timeline_validation(cmd)
        && let Err(err) = validate_command_result(project, cmd, &inv)
    {
        let _ = apply_inverse(project, &inv, &delta.command);
        return Err(err);
    }
    Ok((inv, delta))
}

/// Returns `false` only for strictly parametric commands proven incapable of violating any
/// invariant enforced by `validate_timeline` or `refuse_cycles` (item/track/bus/camera/light ID
/// uniqueness, valid `track_id`, orphan 3D extrusions, untracked parent/link/expression targets,
/// unmuted `speedCurve` audio, non-negative non-empty markers, and composition acyclicity).
///
/// Uses an exhaustive `match` (no wildcard) so any future `Command` variant must be classified
/// explicitly.
pub(crate) fn command_needs_timeline_validation(cmd: &Command) -> bool {
    match cmd {
        // Strictly parametric per-item visual / effect / style / transition / 3D / text / mixer
        // tweaks that cannot add/remove/re-ID entities, alter track membership, change parent or
        // link/expression targets, modify `speedCurve` or mute/volume audio state, or touch markers.
        Command::SetTransform { .. }
        | Command::SetCrop { .. }
        | Command::SetFit { .. }
        | Command::SetGuide { .. }
        | Command::SetItemEnabled { .. }
        | Command::SetBlendMode { .. }
        | Command::SetMotionBlur { .. }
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
        | Command::UpdateTransition { .. }
        | Command::RemovePropertyLink { .. }
        | Command::RemovePropertyExpression { .. }
        | Command::SetTimeRemap { .. }
        | Command::SetProjectMetadata { .. }
        | Command::SetAudioBusState { .. }
        | Command::SetMediaPath { .. }
        | Command::RemoveMediaPath { .. }
        | Command::SetTimelineInOut { .. }
        | Command::SetUiMeta { .. }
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
        | Command::SetExpressionControl { .. }
        | Command::RemoveExpressionControl { .. }
        | Command::SetCompositionControls { .. }
        | Command::SetCompositionControlOverride { .. }
        | Command::AddTextAnimator { .. }
        | Command::RemoveTextAnimator { .. }
        | Command::SetTextAnimators { .. }
        | Command::SetTextPath { .. }
        | Command::SetLayer3d { .. }
        | Command::SetTransform3d { .. }
        | Command::UpdateCamera { .. }
        | Command::SteerCamera { .. }
        | Command::UpdateLight3d { .. }
        | Command::SetScene3dSettings { .. }
        | Command::SetMaterial3d { .. } => false,

        // Volume keyframes and track/strip mute/volume affect the speedCurve unmuted-audio invariant.
        Command::SetKeyframe { property, .. }
        | Command::RemoveKeyframe { property, .. }
        | Command::ClearKeyframeLane { property, .. } => property.eq_ignore_ascii_case("volume"),
        Command::UpdateTrack { muted, volume, .. }
        | Command::UpdateMixerStrip { muted, volume, .. } => muted.is_some() || volume.is_some(),

        Command::Batch { commands, .. } => commands.iter().any(command_needs_timeline_validation),

        // All structural, topology, parent/link/expression, marker, extrusion, speed-curve,
        // editorial, tracking, composition, and multicam commands run full invariant validation.
        Command::AddTrack { .. }
        | Command::RemoveTrack { .. }
        | Command::AddLayer { .. }
        | Command::RemoveItem { .. }
        | Command::MoveItem { .. }
        | Command::TrimItem { .. }
        | Command::SplitClip { .. }
        | Command::RippleDelete { .. }
        | Command::AddTransition { .. }
        | Command::RemoveTransition { .. }
        | Command::SetTracks { .. }
        | Command::InsertItems { .. }
        | Command::PatchItems { .. }
        | Command::RemoveItems { .. }
        | Command::MoveItems { .. }
        | Command::DuplicateItems { .. }
        | Command::SetItemKeyframes { .. }
        | Command::SetPropertyLink { .. }
        | Command::SetPropertyExpression { .. }
        | Command::CreateComposition { .. }
        | Command::DeleteComposition { .. }
        | Command::UpdateComposition { .. }
        | Command::UpsertComposition { .. }
        | Command::SetMarkers { .. }
        | Command::AddAudioBus { .. }
        | Command::RemoveAudioBus { .. }
        | Command::MapClipChannels { .. }
        | Command::DeleteSourceRanges { .. }
        | Command::ImportTemplatePackage { .. }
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
        | Command::ApplyPointTrack { .. }
        | Command::ApplyPlanarTrack { .. }
        | Command::ApplyMaskTrack { .. }
        | Command::AddCamera { .. }
        | Command::RemoveCamera { .. }
        | Command::AddNull3d { .. }
        | Command::AddLight3d { .. }
        | Command::RemoveLight3d { .. }
        | Command::SetExtrusion { .. }
        | Command::AddGltfModel { .. }
        | Command::ApplyCameraSolve { .. }
        | Command::CreateMulticamSequence { .. }
        | Command::SwitchMulticamAngle { .. }
        | Command::FlattenMulticam { .. } => true,
    }
}

fn push_unique_scope(scopes: &mut Vec<Option<String>>, scope: Option<&str>) {
    let owned = scope.map(str::to_owned);
    if !scopes.contains(&owned) {
        scopes.push(owned);
    }
}

fn collect_validation_targets(
    cmd: &Command,
    inv: &InverseOp,
    scopes: &mut Vec<Option<String>>,
    check_cycles: &mut bool,
) {
    if let (Command::Batch { commands, .. }, InverseOp::RestoreBatch { steps, .. }) = (cmd, inv) {
        for (sub_cmd, (sub_inv, _)) in commands.iter().zip(steps.iter()) {
            collect_validation_targets(sub_cmd, sub_inv, scopes, check_cycles);
        }
        return;
    }
    push_unique_scope(scopes, cmd.composition_id());
    match cmd {
        Command::CreateComposition { id, .. } => {
            push_unique_scope(scopes, Some(id));
            *check_cycles = true;
        }
        Command::UpdateComposition { id, .. } => {
            push_unique_scope(scopes, Some(id));
            if let InverseOp::RestoreCompositionMeta {
                wrappers,
                timing_wrappers,
                ..
            } = inv
            {
                for w in wrappers {
                    push_unique_scope(scopes, w.scope.as_deref());
                }
                for w in timing_wrappers {
                    push_unique_scope(scopes, w.scope.as_deref());
                }
            }
        }
        Command::UpsertComposition { .. } => {
            if let InverseOp::RestoreUpsertedComposition { id, .. } = inv {
                push_unique_scope(scopes, Some(id));
            }
            *check_cycles = true;
        }
        Command::ImportTemplatePackage { .. } => {
            if let InverseOp::RemoveImportedTemplate { compositions, .. } = inv {
                for cid in compositions {
                    push_unique_scope(scopes, Some(cid));
                }
            }
            *check_cycles = true;
        }
        Command::CreateMulticamSequence { sequence_id, .. } => {
            push_unique_scope(scopes, Some(sequence_id));
            *check_cycles = true;
        }
        Command::FlattenMulticam { .. } => {
            *check_cycles = true;
        }
        Command::DeleteSourceRanges { .. } => {
            if let InverseOp::RestorePatchedSections {
                root_timeline,
                compositions,
                ..
            } = inv
            {
                if root_timeline.is_some() {
                    push_unique_scope(scopes, None);
                }
                for (cid, _) in compositions {
                    push_unique_scope(scopes, Some(cid));
                }
            }
        }
        Command::AddLayer { spec, .. } => {
            if matches!(spec.payload, super::NewLayerKind::Composition { .. }) {
                *check_cycles = true;
            }
        }
        Command::InsertItems { .. }
        | Command::PatchItems { .. }
        | Command::DuplicateItems { .. }
        | Command::InsertEdit(_)
        | Command::OverwriteEdit(_) => {
            *check_cycles = true;
        }
        _ => {}
    }
}

fn validate_command_result(
    project: &Project,
    cmd: &Command,
    inv: &InverseOp,
) -> Result<(), SessionError> {
    let mut scopes: Vec<Option<String>> = Vec::new();
    let mut check_cycles = false;
    collect_validation_targets(cmd, inv, &mut scopes, &mut check_cycles);
    for scope in scopes {
        match scope.as_deref() {
            None => validate_timeline_invariants(&project.timeline, None)?,
            Some(cid) => {
                if let Some(comp) = project.compositions.get(cid) {
                    validate_timeline_invariants(&comp.timeline, Some(cid))?;
                }
            }
        }
    }
    if check_cycles {
        project
            .refuse_cycles()
            .map_err(|e| SessionError::Invalid { reason: e.0 })?;
    }
    Ok(())
}

pub(crate) fn validate_timeline_invariants(
    tl: &crate::project::Timeline,
    composition_id: Option<&str>,
) -> Result<(), SessionError> {
    let what = composition_id.map_or_else(
        || "the timeline".to_owned(),
        |id| format!("composition `{id}`"),
    );
    crate::project::validate_timeline(tl, &what).map_err(|e| SessionError::Invalid { reason: e.0 })
}

pub(crate) fn collect_undo_replaced_compositions(inv: &InverseOp, out: &mut Vec<String>) {
    let mut push_unique = |id: &str| {
        if !out.iter().any(|existing| existing == id) {
            out.push(id.to_owned());
        }
    };
    match inv {
        InverseOp::RemoveComposition { id }
        | InverseOp::RestoreUpsertedComposition { id, .. }
        | InverseOp::RestoreComposition { id, .. } => push_unique(id),
        InverseOp::RemoveImportedTemplate { compositions, .. } => {
            for id in compositions {
                push_unique(id);
            }
        }
        InverseOp::RestoreMulticam(snap) => {
            for (id, _) in &snap.removed_compositions {
                push_unique(id);
            }
        }
        InverseOp::RestorePatchedSections { compositions, .. } => {
            for (id, _) in compositions {
                push_unique(id);
            }
        }
        InverseOp::RestoreBatch { steps, .. } => {
            for (sub, _) in steps {
                collect_undo_replaced_compositions(sub, out);
            }
        }
        _ => {}
    }
}

pub(crate) fn collect_undo_removed_compositions(inv: &InverseOp, out: &mut Vec<String>) {
    let mut push_unique = |id: &str| {
        if !out.iter().any(|existing| existing == id) {
            out.push(id.to_owned());
        }
    };
    match inv {
        InverseOp::RemoveComposition { id }
        | InverseOp::RestoreUpsertedComposition { id, old: None, .. } => push_unique(id),
        InverseOp::RemoveImportedTemplate { compositions, .. } => {
            for id in compositions {
                push_unique(id);
            }
        }
        InverseOp::RestorePatchedSections { compositions, .. } => {
            for (id, prev) in compositions {
                if prev.is_none() {
                    push_unique(id);
                }
            }
        }
        InverseOp::RestoreBatch { steps, .. } => {
            for (sub, _) in steps {
                collect_undo_removed_compositions(sub, out);
            }
        }
        _ => {}
    }
}

pub(crate) fn collect_existing_replaced_compositions(inv: &InverseOp, out: &mut Vec<String>) {
    let mut push_unique = |id: &str| {
        if !out.iter().any(|existing| existing == id) {
            out.push(id.to_owned());
        }
    };
    match inv {
        InverseOp::RestoreUpsertedComposition {
            id, old: Some(_), ..
        } => push_unique(id),
        InverseOp::RestoreMulticam(snap) => {
            for (id, prev) in &snap.removed_compositions {
                if prev.is_some() {
                    push_unique(id);
                }
            }
        }
        InverseOp::RestorePatchedSections { compositions, .. } => {
            for (id, prev) in compositions {
                if prev.is_some() {
                    push_unique(id);
                }
            }
        }
        InverseOp::RestoreBatch { steps, .. } => {
            for (sub, _) in steps {
                collect_existing_replaced_compositions(sub, out);
            }
        }
        _ => {}
    }
}

pub(crate) fn collect_command_scopes(
    cmd: &Command,
    undo: &InverseOp,
    touched: &mut Vec<Option<String>>,
    deleted: &mut Vec<String>,
) {
    touched.push(cmd.composition_id().map(str::to_owned));
    match cmd {
        Command::Batch { commands, .. } => {
            if let InverseOp::RestoreBatch { steps, .. } = undo {
                for (sub_cmd, (sub_undo, _)) in commands.iter().zip(steps.iter()) {
                    collect_command_scopes(sub_cmd, sub_undo, touched, deleted);
                }
            } else {
                for sub_cmd in commands {
                    collect_command_scopes(sub_cmd, undo, touched, deleted);
                }
            }
        }
        Command::UpdateComposition { id, .. } => {
            touched.push(Some(id.clone()));
            if let InverseOp::RestoreCompositionMeta {
                wrappers,
                timing_wrappers,
                ..
            } = undo
            {
                for w in wrappers {
                    if !touched.contains(&w.scope) {
                        touched.push(w.scope.clone());
                    }
                }
                for w in timing_wrappers {
                    if !touched.contains(&w.scope) {
                        touched.push(w.scope.clone());
                    }
                }
            }
        }
        Command::DeleteComposition { id, .. } => {
            touched.push(Some(id.clone()));
            deleted.push(id.clone());
        }
        Command::UpsertComposition { .. } => {
            if let InverseOp::RestoreUpsertedComposition { id, .. } = undo {
                touched.push(Some(id.clone()));
            }
        }
        _ => {}
    }
}

pub(crate) fn collect_direct_item_scopes(cmd: &Command, out: &mut Vec<Option<String>>) {
    match cmd {
        Command::Batch { commands, .. } => {
            for sub in commands {
                collect_direct_item_scopes(sub, out);
            }
        }
        Command::UpdateComposition { .. }
        | Command::UpsertComposition { .. }
        | Command::DeleteComposition { .. } => {}
        _ => {
            let scope = cmd.composition_id().map(str::to_owned);
            if !out.contains(&scope) {
                out.push(scope);
            }
        }
    }
}

pub fn apply_compat_json_patch_preview(
    project: &Project,
    patch_json: &str,
) -> Result<Project, SessionError> {
    let (next, _) = crate::project::io::apply_compat_json_patch(project, None, patch_json)
        .map_err(|e| SessionError::Parse { reason: e.0 })?;
    Ok(next)
}

pub(crate) fn apply_inverse(
    project: &mut Project,
    inv: &InverseOp,
    delta_command: &str,
) -> Result<SessionDelta, SessionError> {
    match inv {
        InverseOp::RemoveTrack { .. }
        | InverseOp::RestoreTrack { .. }
        | InverseOp::RestoreTrackProps { .. }
        | InverseOp::RemoveAddedLayer { .. }
        | InverseOp::RestoreRemovedItem { .. }
        | InverseOp::RestoreMove { .. }
        | InverseOp::RestoreTrim { .. }
        | InverseOp::RestoreSplit { .. }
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
        | InverseOp::RestoreMarkers { .. }
        | InverseOp::RestoreUiMeta { .. } => timeline::apply_inverse(project, inv, delta_command),
        InverseOp::RestoreKeyframes { .. } => keyframes::apply_inverse(project, inv, delta_command),
        InverseOp::RestoreEffects { .. }
        | InverseOp::RestoreEffectParam { .. }
        | InverseOp::RestoreEffectEnabled { .. }
        | InverseOp::RestoreMaskExpansion { .. }
        | InverseOp::RestoreMaskBooleanMode { .. }
        | InverseOp::RestoreLayerStyles { .. } => {
            effects::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RestoreTracksAndOrphans(_)
        | InverseOp::RestoreItems(_)
        | InverseOp::RestoreRemovedItems(_)
        | InverseOp::RestoreMovedItems(_)
        | InverseOp::RemoveDuplicatedItems(_)
        | InverseOp::RestoreUpdatedTransition { .. } => {
            structure::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RemoveComposition { .. }
        | InverseOp::RestoreComposition { .. }
        | InverseOp::RestoreCompositionMeta { .. }
        | InverseOp::RestoreUpsertedComposition { .. }
        | InverseOp::RestoreAudioBusState { .. }
        | InverseOp::RestoreTimeRemap { .. }
        | InverseOp::RestoreProjectMetadata { .. }
        | InverseOp::RestoreMediaPath { .. }
        | InverseOp::RestorePatchedSections { .. } => {
            composition::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RestoreMixer { .. } | InverseOp::RestoreChannelMap { .. } => {
            audio::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RestoreControlOverride { .. } | InverseOp::RemoveImportedTemplate { .. } => {
            templates::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RestoreNleEdit { .. } => nle_trim::apply_inverse(project, inv, delta_command),
        InverseOp::RestoreTrackBinding(_) => track::apply_inverse(project, inv, delta_command),
        InverseOp::RestoreTextAnimators { .. } | InverseOp::RestoreTextPath { .. } => {
            text::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RestoreScene3d(_) => scene3d::apply_inverse(project, inv, delta_command),
        InverseOp::RestoreScene3dLights(_) => {
            scene3d_lights::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RestoreScene3dSettings(_) => {
            scene3d_settings::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RestoreCameraSolve(_) => {
            camera_track::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RestoreMulticam(_) | InverseOp::RestoreMulticamSwitch(_) => {
            multicam::apply_inverse(project, inv, delta_command)
        }
        InverseOp::RestoreBatch {
            composition_id,
            steps,
        } => {
            let project_snapshot = project.clone();
            let mut delta = SessionDelta::for_command(delta_command, composition_id.clone());
            let mut step_ids: Vec<Vec<String>> = Vec::with_capacity(steps.len());
            for (sub_inv, sub_name) in steps.iter().rev() {
                let sub_delta = match apply_inverse(project, sub_inv, sub_name) {
                    Ok(d) => d,
                    Err(err) => {
                        *project = project_snapshot;
                        return Err(err);
                    }
                };
                for kind in sub_delta.changes {
                    if !delta.changes.contains(&kind) {
                        delta.changes.push(kind);
                    }
                }
                step_ids.push(sub_delta.affected_item_ids);
                delta
                    .affected_frame_ranges
                    .extend(sub_delta.affected_frame_ranges);
            }
            for id in step_ids.into_iter().rev().flatten() {
                if !delta.affected_item_ids.contains(&id) {
                    delta.affected_item_ids.push(id);
                }
            }
            Ok(delta)
        }
    }
}

fn check_batch_scope(
    expected_comp: Option<&str>,
    commands: &[Command],
    depth: usize,
) -> Result<(), SessionError> {
    if depth > MAX_BATCH_DEPTH {
        return Err(SessionError::Invalid {
            reason: "batch command nesting exceeds maximum depth".into(),
        });
    }
    for sub in commands {
        if sub.composition_id() != expected_comp {
            return Err(SessionError::Invalid {
                reason: format!(
                    "batch subcommand `{}` targets composition {:?}, expected {:?}",
                    sub.catalog_name(),
                    sub.composition_id(),
                    expected_comp
                ),
            });
        }
        if let Command::Batch {
            commands: inner, ..
        } = sub
        {
            check_batch_scope(expected_comp, inner, depth + 1)?;
        }
    }
    Ok(())
}

#[path = "sidecars.rs"]
pub(crate) mod sidecars;

#[cfg(test)]
#[path = "invariants_tests.rs"]
mod invariants_tests;
