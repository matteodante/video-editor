use super::{Command, SessionError};
use crate::project::Project;
use editor_types::property::PropertyId;

impl Command {
    pub fn catalog_name(&self) -> &'static str {
        match self {
            Self::AddTrack { .. } => "addTrack",
            Self::RemoveTrack { .. } => "removeTrack",
            Self::UpdateTrack { .. } => "updateTrack",
            Self::AddLayer { .. } => "addLayer",
            Self::RemoveItem { .. } => "removeItem",
            Self::MoveItem { .. } => "moveItem",
            Self::TrimItem { .. } => "trimItem",
            Self::SplitClip { .. } => "splitClip",
            Self::RippleDelete { .. } => "rippleDelete",
            Self::SetTransform { .. } => "setTransform",
            Self::SetCrop { .. } => "setCrop",
            Self::SetFit { .. } => "setFit",
            Self::SetGuide { .. } => "setGuide",
            Self::SetItemEnabled { .. } => "setItemEnabled",
            Self::SetBlendMode { .. } => "setBlendMode",
            Self::SetMotionBlur { .. } => "setMotionBlur",
            Self::AddTransition { .. } => "addTransition",
            Self::RemoveTransition { .. } => "removeTransition",
            Self::SetKeyframe { .. } => "setKeyframe",
            Self::RemoveKeyframe { .. } => "removeKeyframe",
            Self::ClearKeyframeLane { .. } => "clearKeyframeLane",
            Self::SetPropertyLink { .. } => "setPropertyLink",
            Self::RemovePropertyLink { .. } => "removePropertyLink",
            Self::SetPropertyExpression { .. } => "setPropertyExpression",
            Self::RemovePropertyExpression { .. } => "removePropertyExpression",
            Self::AddEffect { .. } => "addEffect",
            Self::RemoveEffect { .. } => "removeEffect",
            Self::UpdateEffectParam { .. } => "updateEffectParam",
            Self::SetEffectEnabled { .. } => "setEffectEnabled",
            Self::ReorderEffects { .. } => "reorderEffects",
            Self::SetMaskExpansion { .. } => "setMaskExpansion",
            Self::SetMaskBooleanMode { .. } => "setMaskBooleanMode",
            Self::AddLayerStyle { .. } => "addLayerStyle",
            Self::RemoveLayerStyle { .. } => "removeLayerStyle",
            Self::CreateComposition { .. } => "createComposition",
            Self::DeleteComposition { .. } => "deleteComposition",
            Self::UpdateComposition { .. } => "updateComposition",
            Self::UpsertComposition { .. } => "upsertComposition",
            Self::SetAudioBusState { .. } => "setAudioBusState",
            Self::SetTracks { .. } => "setTracks",
            Self::InsertItems { .. } => "insertItems",
            Self::PatchItems { .. } => "patchItems",
            Self::RemoveItems { .. } => "removeItems",
            Self::MoveItems { .. } => "moveItems",
            Self::DuplicateItems { .. } => "duplicateItems",
            Self::UpdateTransition { .. } => "updateTransition",
            Self::SetItemKeyframes { .. } => "setItemKeyframes",
            Self::SetItemEffects { .. } => "setItemEffects",
            Self::SetTimeRemap { .. } => "setTimeRemap",
            Self::SetProjectMetadata { .. } => "setProjectMetadata",
            Self::SetMediaPath { .. } => "setMediaPath",
            Self::RemoveMediaPath { .. } => "removeMediaPath",
            Self::SetMarkers { .. } => "setMarkers",
            Self::SetTimelineInOut { .. } => "setTimelineInOut",
            Self::SetUiMeta { .. } => "setUiMeta",
            Self::AddAudioBus { .. } => "addAudioBus",
            Self::RemoveAudioBus { .. } => "removeAudioBus",
            Self::UpdateMixerStrip { .. } => "updateMixerStrip",
            Self::SetAudioSend { .. } => "setAudioSend",
            Self::RemoveAudioSend { .. } => "removeAudioSend",
            Self::SetAutomation { .. } => "setAutomation",
            Self::RecordAutomation { .. } => "recordAutomation",
            Self::MapClipChannels { .. } => "mapClipChannels",
            Self::SetStripDsp { .. } => "setStripDsp",
            Self::UpdateStripDsp { .. } => "updateStripDsp",
            Self::BypassStripDsp { .. } => "bypassStripDsp",
            Self::ReorderStripDsp { .. } => "reorderStripDsp",
            Self::NormalizeStripLoudness { .. } => "normalizeStripLoudness",
            Self::AddAudioPlugin { .. } => "addAudioPlugin",
            Self::RemoveAudioPlugin { .. } => "removeAudioPlugin",
            Self::BypassAudioPlugin { .. } => "bypassAudioPlugin",
            Self::SetAudioPluginParam { .. } => "setAudioPluginParam",
            Self::ReorderAudioPlugins { .. } => "reorderAudioPlugins",
            Self::DeleteSourceRanges { .. } => "deleteSourceRanges",
            Self::SetExpressionControl { .. } => "setExpressionControl",
            Self::RemoveExpressionControl { .. } => "removeExpressionControl",
            Self::SetCompositionControls { .. } => "setCompositionControls",
            Self::SetCompositionControlOverride { .. } => "setCompositionControlOverride",
            Self::ImportTemplatePackage { .. } => "importTemplatePackage",
            Self::InsertEdit(_) => "insertEdit",
            Self::OverwriteEdit(_) => "overwriteEdit",
            Self::RippleTrim { .. } => "rippleTrim",
            Self::RollTrim { .. } => "rollTrim",
            Self::SlipTrim { .. } => "slipTrim",
            Self::SlideTrim { .. } => "slideTrim",
            Self::SplitItems { .. } => "splitItems",
            Self::EdgeTrim { .. } => "edgeTrim",
            Self::InsertFreezeFrame { .. } => "insertFreezeFrame",
            Self::JoinItems { .. } => "joinItems",
            Self::RateStretch { .. } => "rateStretch",
            Self::SetSpeedCurve { .. } => "setSpeedCurve",
            Self::RippleDeleteItems { .. } => "rippleDeleteItems",
            Self::CloseGap { .. } => "closeGap",
            Self::Batch { .. } => "batch",
            Self::ApplyPointTrack { .. } => "applyPointTrack",
            Self::ApplyPlanarTrack { .. } => "applyPlanarTrack",
            Self::ApplyMaskTrack { .. } => "applyMaskTrack",
            Self::AddTextAnimator { .. } => "addTextAnimator",
            Self::RemoveTextAnimator { .. } => "removeTextAnimator",
            Self::SetTextAnimators { .. } => "setTextAnimators",
            Self::SetTextPath { .. } => "setTextPath",
            Self::SetLayer3d { .. } => "setLayer3d",
            Self::SetTransform3d { .. } => "setTransform3d",
            Self::AddCamera { .. } => "addCamera",
            Self::UpdateCamera { .. } => "updateCamera",
            Self::RemoveCamera { .. } => "removeCamera",
            Self::SteerCamera { .. } => "steerCamera",
            Self::AddNull3d { .. } => "addNull3d",
            Self::AddLight3d { .. } => "addLight3d",
            Self::UpdateLight3d { .. } => "updateLight3d",
            Self::RemoveLight3d { .. } => "removeLight3d",
            Self::SetExtrusion { .. } => "setExtrusion",
            Self::SetScene3dSettings { .. } => "setScene3dSettings",
            Self::SetMaterial3d { .. } => "setMaterial3d",
            Self::AddGltfModel { .. } => "addGltfModel",
            Self::ApplyCameraSolve { .. } => "applyCameraSolve",
            Self::CreateMulticamSequence { .. } => "createMulticamSequence",
            Self::SwitchMulticamAngle { .. } => "switchMulticamAngle",
            Self::FlattenMulticam { .. } => "flattenMulticam",
        }
    }

    pub fn composition_id(&self) -> Option<&str> {
        match self {
            Self::AddTrack { composition_id, .. }
            | Self::RemoveTrack { composition_id, .. }
            | Self::UpdateTrack { composition_id, .. }
            | Self::AddLayer { composition_id, .. }
            | Self::RemoveItem { composition_id, .. }
            | Self::MoveItem { composition_id, .. }
            | Self::TrimItem { composition_id, .. }
            | Self::SplitClip { composition_id, .. }
            | Self::RippleDelete { composition_id, .. }
            | Self::SetTransform { composition_id, .. }
            | Self::SetCrop { composition_id, .. }
            | Self::SetFit { composition_id, .. }
            | Self::SetGuide { composition_id, .. }
            | Self::SetItemEnabled { composition_id, .. }
            | Self::SetBlendMode { composition_id, .. }
            | Self::SetMotionBlur { composition_id, .. }
            | Self::AddTransition { composition_id, .. }
            | Self::RemoveTransition { composition_id, .. }
            | Self::SetKeyframe { composition_id, .. }
            | Self::RemoveKeyframe { composition_id, .. }
            | Self::ClearKeyframeLane { composition_id, .. }
            | Self::SetPropertyLink { composition_id, .. }
            | Self::RemovePropertyLink { composition_id, .. }
            | Self::SetPropertyExpression { composition_id, .. }
            | Self::RemovePropertyExpression { composition_id, .. }
            | Self::AddEffect { composition_id, .. }
            | Self::RemoveEffect { composition_id, .. }
            | Self::UpdateEffectParam { composition_id, .. }
            | Self::SetEffectEnabled { composition_id, .. }
            | Self::ReorderEffects { composition_id, .. }
            | Self::SetMaskExpansion { composition_id, .. }
            | Self::SetMaskBooleanMode { composition_id, .. }
            | Self::AddLayerStyle { composition_id, .. }
            | Self::RemoveLayerStyle { composition_id, .. } => composition_id.as_deref(),
            Self::CreateComposition { .. } => None,
            Self::DeleteComposition { composition_id, .. }
            | Self::UpdateComposition { composition_id, .. }
            | Self::UpsertComposition { composition_id, .. }
            | Self::SetAudioBusState { composition_id, .. }
            | Self::SetTracks { composition_id, .. }
            | Self::InsertItems { composition_id, .. }
            | Self::PatchItems { composition_id, .. }
            | Self::RemoveItems { composition_id, .. }
            | Self::MoveItems { composition_id, .. }
            | Self::DuplicateItems { composition_id, .. }
            | Self::UpdateTransition { composition_id, .. }
            | Self::SetItemKeyframes { composition_id, .. }
            | Self::SetItemEffects { composition_id, .. }
            | Self::SetMarkers { composition_id, .. }
            | Self::SetTimelineInOut { composition_id, .. }
            | Self::SetUiMeta { composition_id, .. }
            | Self::SetTimeRemap { composition_id, .. } => composition_id.as_deref(),
            Self::SetProjectMetadata { .. }
            | Self::SetMediaPath { .. }
            | Self::RemoveMediaPath { .. } => None,
            Self::MapClipChannels { composition_id, .. } => composition_id.as_deref(),
            Self::AddAudioBus { .. }
            | Self::RemoveAudioBus { .. }
            | Self::UpdateMixerStrip { .. }
            | Self::SetAudioSend { .. }
            | Self::RemoveAudioSend { .. }
            | Self::SetAutomation { .. }
            | Self::RecordAutomation { .. }
            | Self::SetStripDsp { .. }
            | Self::UpdateStripDsp { .. }
            | Self::BypassStripDsp { .. }
            | Self::ReorderStripDsp { .. }
            | Self::NormalizeStripLoudness { .. }
            | Self::AddAudioPlugin { .. }
            | Self::RemoveAudioPlugin { .. }
            | Self::BypassAudioPlugin { .. }
            | Self::SetAudioPluginParam { .. }
            | Self::ReorderAudioPlugins { .. } => None,
            Self::DeleteSourceRanges { composition_id, .. } => composition_id.as_deref(),
            Self::SetExpressionControl { composition_id, .. }
            | Self::RemoveExpressionControl { composition_id, .. }
            | Self::SetCompositionControlOverride { composition_id, .. } => {
                composition_id.as_deref()
            }
            Self::SetCompositionControls { composition_id, .. } => Some(composition_id.as_str()),
            Self::ImportTemplatePackage { .. } => None,
            Self::InsertEdit(args) | Self::OverwriteEdit(args) => args.composition_id.as_deref(),
            Self::RippleTrim { composition_id, .. }
            | Self::RollTrim { composition_id, .. }
            | Self::SlipTrim { composition_id, .. }
            | Self::SlideTrim { composition_id, .. }
            | Self::SplitItems { composition_id, .. }
            | Self::EdgeTrim { composition_id, .. }
            | Self::InsertFreezeFrame { composition_id, .. }
            | Self::JoinItems { composition_id, .. }
            | Self::RateStretch { composition_id, .. }
            | Self::SetSpeedCurve { composition_id, .. }
            | Self::RippleDeleteItems { composition_id, .. }
            | Self::CloseGap { composition_id, .. }
            | Self::Batch { composition_id, .. }
            | Self::ApplyPointTrack { composition_id, .. }
            | Self::ApplyPlanarTrack { composition_id, .. }
            | Self::ApplyMaskTrack { composition_id, .. }
            | Self::AddTextAnimator { composition_id, .. }
            | Self::RemoveTextAnimator { composition_id, .. }
            | Self::SetTextAnimators { composition_id, .. }
            | Self::SetTextPath { composition_id, .. }
            | Self::SetLayer3d { composition_id, .. }
            | Self::SetTransform3d { composition_id, .. }
            | Self::AddCamera { composition_id, .. }
            | Self::UpdateCamera { composition_id, .. }
            | Self::RemoveCamera { composition_id, .. }
            | Self::SteerCamera { composition_id, .. }
            | Self::AddNull3d { composition_id, .. }
            | Self::AddLight3d { composition_id, .. }
            | Self::UpdateLight3d { composition_id, .. }
            | Self::RemoveLight3d { composition_id, .. }
            | Self::SetExtrusion { composition_id, .. }
            | Self::SetScene3dSettings { composition_id, .. }
            | Self::SetMaterial3d { composition_id, .. }
            | Self::AddGltfModel { composition_id, .. }
            | Self::ApplyCameraSolve { composition_id, .. }
            | Self::CreateMulticamSequence { composition_id, .. }
            | Self::SwitchMulticamAngle { composition_id, .. }
            | Self::FlattenMulticam { composition_id, .. } => composition_id.as_deref(),
        }
    }
}

pub(crate) fn timeline_mut<'a>(
    project: &'a mut Project,
    comp_id: Option<&str>,
) -> Result<&'a mut crate::project::Timeline, SessionError> {
    match comp_id {
        None => Ok(&mut project.timeline),
        Some(id) => project
            .compositions
            .get_mut(id)
            .map(|c| &mut c.timeline)
            .ok_or_else(|| SessionError::NotFound {
                what: format!("composition `{id}`"),
            }),
    }
}

pub(crate) fn parse_property_id(name: &str) -> Result<PropertyId, SessionError> {
    crate::property_registry::PropertyRegistry::parse_id(name).ok_or_else(|| {
        SessionError::Invalid {
            reason: format!("unknown property `{name}`"),
        }
    })
}

pub(in crate::commands) fn invalid(reason: impl Into<String>) -> SessionError {
    SessionError::Invalid {
        reason: reason.into(),
    }
}

pub(in crate::commands) fn not_found(what: impl Into<String>) -> SessionError {
    SessionError::NotFound { what: what.into() }
}

pub(in crate::commands) fn check_floats_finite(
    vals: &[f64],
    field: &str,
) -> Result<(), SessionError> {
    if vals.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(invalid(format!(
            "`{field}` must contain only finite numbers"
        )))
    }
}

pub(in crate::commands) fn default_true() -> bool {
    true
}
