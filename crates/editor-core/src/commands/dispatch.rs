use super::{
    Command, InverseOp, SessionDelta, SessionError, audio, camera_track, composition, effects,
    keyframes, multicam, nle_trim, scene3d, scene3d_lights, structure, templates, text, timeline,
    track, transcript,
};
use crate::project::Project;

const MAX_BATCH_DEPTH: usize = 8;

pub(crate) fn execute(
    project: &mut Project,
    cmd: &Command,
) -> Result<(InverseOp, SessionDelta), SessionError> {
    execute_with_depth(project, cmd, 0)
}

fn execute_with_depth(
    project: &mut Project,
    cmd: &Command,
    depth: usize,
) -> Result<(InverseOp, SessionDelta), SessionError> {
    let mut delta = SessionDelta {
        revision: 0,
        command: cmd.catalog_name().to_owned(),
        composition_id: cmd.composition_id().map(str::to_owned),
        changes: Vec::new(),
        affected_item_ids: Vec::new(),
        affected_frame_ranges: Vec::new(),
        transition_breakages: Vec::new(),
        split_origins: Vec::new(),
    };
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
                match execute_with_depth(project, sub, depth + 1) {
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
                    }
                    Err(err) => {
                        *project = project_snapshot;
                        return Err(err);
                    }
                }
            }
            InverseOp::RestoreBatch {
                composition_id: composition_id.clone(),
                steps,
            }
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
        | Command::SetGuide { .. }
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
        | Command::AddNull3d { .. } => scene3d::exec(project, cmd, &mut delta)?,
        Command::AddLight3d { .. }
        | Command::UpdateLight3d { .. }
        | Command::RemoveLight3d { .. }
        | Command::SetExtrusion { .. }
        | Command::AddGltfModel { .. } => scene3d_lights::exec(project, cmd, &mut delta)?,
        Command::ApplyCameraSolve { .. } => camera_track::exec(project, cmd, &mut delta)?,
        Command::CreateMulticamSequence { .. }
        | Command::SwitchMulticamAngle { .. }
        | Command::FlattenMulticam { .. } => multicam::exec(project, cmd, &mut delta)?,
    };
    Ok((inv, delta))
}

pub(in crate::commands) fn validate_timeline_invariants(
    tl: &crate::project::Timeline,
    composition_id: Option<&str>,
) -> Result<(), SessionError> {
    let what = composition_id.map_or_else(
        || "the timeline".to_owned(),
        |id| format!("composition `{id}`"),
    );
    crate::project::validate_timeline(tl, &what).map_err(|e| SessionError::Invalid { reason: e.0 })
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
        | InverseOp::RestoreGuide { .. }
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
            let mut delta = SessionDelta {
                revision: 0,
                command: delta_command.to_owned(),
                composition_id: composition_id.clone(),
                changes: Vec::new(),
                affected_item_ids: Vec::new(),
                affected_frame_ranges: Vec::new(),
                transition_breakages: Vec::new(),
                split_origins: Vec::new(),
            };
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
