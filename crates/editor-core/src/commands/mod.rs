use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

use crate::effects::{Effect, Param};
use crate::keyframes::ItemKeyframes;
use crate::project::types::AudioItem;
use crate::project::{
    AdjustmentLayer, Composition, Controller, Layer, LayerStyle, MaskBooleanMode, MaskLayer,
    Project,
};
use crate::transforms::{CropSettings, TransformProperties};
use crate::transitions::Transition;
use editor_types::property::PropertyId;

pub use io::normalize_command_json;

pub mod audio;
pub mod camera_track;
pub mod composition;
pub mod effects;
mod io;
pub mod keyframes;
pub mod multicam;
pub mod nle_trim;
pub mod scene3d;
pub mod scene3d_lights;
pub mod structure;
pub mod templates;
pub mod text;
pub mod timeline;
pub mod track;
pub mod transcript;

pub use camera_track::{GroundPlaneSpawnKind, GroundPlaneSpawnSpec, SolvedCameraKeyframe};
pub use nle_trim::{
    AttachedCaption, EditArgs, EditNewTrack, EditSource, EditSourceKind, FitMode,
    RateStretchRippleMode, RateStretchTarget, RollPair, SplitCut, SplitGroups, TrimEdge,
};
pub use scene3d::{Camera3dPatch, CameraDofPatch, Transform3dPatch};
pub use scene3d_lights::{ExtrusionMaterialSpec, ExtrusionSettingsSpec, Light3dPatch};
pub use text::{
    AnimatorPropertiesSpec, TextAnimatorSpec, TextPathSpec, TextPathVertexSpec, TextSelectorSpec,
};
pub use track::{PointTrackBindTarget, PointTrackSource};
pub use transcript::SourceRangeCutTarget;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandMeta {
    pub name: &'static str,
    pub domain: &'static str,
    pub description: &'static str,
    pub params: &'static str,
    pub mutates_timeline: bool,
}

pub const COMMAND_CATALOG: &[CommandMeta] = &[
    CommandMeta {
        name: "addTrack",
        domain: "track",
        description: "Add a track to a timeline or subcomposition",
        params: "{ id, order, visible, solo, muted, volume, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "removeTrack",
        domain: "track",
        description: "Remove an empty track from a timeline",
        params: "{ id, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "updateTrack",
        domain: "track",
        description: "Update track order, visibility, solo, mute, volume, lock, or sync lock",
        params: "{ id, order?, visible?, solo?, muted?, volume?, locked?, syncLocked?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "addLayer",
        domain: "timeline",
        description: "Add a typed clip, null, text, adjustment, audio, or composition item",
        params: "{ spec: { id, trackId, from, durationInFrames, payload: { kind: \"video\"|\"image\"|\"text\"|\"null\"|\"adjustment\"|\"audio\"|\"composition\", ... }, sourceSize?, isGuide? }, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "removeItem",
        domain: "timeline",
        description: "Remove an item and its attached transitions/keyframes",
        params: "{ itemId, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "moveItem",
        domain: "timeline",
        description: "Move an item to a new start frame or track",
        params: "{ itemId, newFrom, newTrackId?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "trimItem",
        domain: "timeline",
        description: "Trim an item start frame, duration, and source offset",
        params: "{ itemId, newFrom, newDuration, sourceStartDelta, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "splitClip",
        domain: "timeline",
        description: "Split a clip at a timeline frame into two contiguous clips",
        params: "{ itemId, splitFrame, newItemId, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "rippleDelete",
        domain: "timeline",
        description: "Delete an item and shift later items on the same track left",
        params: "{ itemId, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setTransform",
        domain: "timeline",
        description: "Patch transform properties on an item",
        params: "{ itemId, transform: { x?, y?, width?, height?, anchorX?, anchorY?, rotation?, flipHorizontal?, flipVertical?, opacity?, cornerRadius?, aspectRatioLocked? }, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setCrop",
        domain: "timeline",
        description: "Set or clear crop properties on a layer",
        params: "{ itemId, crop: { left?, right?, top?, bottom?, softness?, refit? } | null, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setGuide",
        domain: "timeline",
        description: "Toggle preview-only guide flag on a layer",
        params: "{ itemId, isGuide, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setBlendMode",
        domain: "timeline",
        description: "Set layer compositing blend mode index",
        params: "{ itemId, blendMode: u32, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setMotionBlur",
        domain: "timeline",
        description: "Set or clear per-clip motion blur and smooth slow motion settings on a video layer",
        params: "{ itemId, motionBlur: { shutterDegrees, smoothSlowMotion?, flowDetail?, flowEdges? } | null, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "addTransition",
        domain: "timeline",
        description: "Add a transition between adjacent clips on a track",
        params: "{ transition: { id, trackId, leftClipId, rightClipId, presentation, durationInFrames, timing?, direction?, alignment?, properties? }, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "removeTransition",
        domain: "timeline",
        description: "Remove a transition by id",
        params: "{ transitionId, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setKeyframe",
        domain: "keyframes",
        description: "Insert or update a keyframe on a PropertyRegistry lane",
        params: "{ itemId, property, frame, value: number|[x,y]|[x,y,z]|bool|string, easing, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removeKeyframe",
        domain: "keyframes",
        description: "Remove a keyframe at a given frame from a property lane",
        params: "{ itemId, property, frame, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "clearKeyframeLane",
        domain: "keyframes",
        description: "Clear all keyframes from a property lane",
        params: "{ itemId, property, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setPropertyLink",
        domain: "keyframes",
        description: "Bind a property link to another item property",
        params: "{ itemId, targetProperty, sourceItemId, sourceProperty, enabled, offsetFrames, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removePropertyLink",
        domain: "keyframes",
        description: "Remove a property link by target property",
        params: "{ itemId, targetProperty, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setPropertyExpression",
        domain: "keyframes",
        description: "Attach or update an After Effects expression on a property",
        params: "{ itemId, targetProperty, source, enabled, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removePropertyExpression",
        domain: "keyframes",
        description: "Remove an expression from a property",
        params: "{ itemId, targetProperty, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "addEffect",
        domain: "effects",
        description: "Append a GPU, warp, OpenFX, or WASM effect to a layer or adjustment layer",
        params: "{ itemId, effectId, kind, params?: Record<string, number|bool|string>, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removeEffect",
        domain: "effects",
        description: "Remove an effect by id",
        params: "{ itemId, effectId, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "updateEffectParam",
        domain: "effects",
        description: "Set a numeric, boolean, or string parameter on an attached effect",
        params: "{ itemId, effectId, param, value: number|bool|string, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setEffectEnabled",
        domain: "effects",
        description: "Enable or disable an attached effect without removing it",
        params: "{ itemId, effectId, enabled, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "reorderEffects",
        domain: "effects",
        description: "Reorder effects on an item",
        params: "{ itemId, order: string[], compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setMaskExpansion",
        domain: "effects",
        description: "Update mask edge expansion in pixels",
        params: "{ itemId, expansion, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setMaskBooleanMode",
        domain: "effects",
        description: "Set mask boolean mode (add, subtract, intersect, difference)",
        params: "{ itemId, mode: \"add\"|\"subtract\"|\"intersect\"|\"difference\", compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "addLayerStyle",
        domain: "effects",
        description: "Attach a layer style with default parameters",
        params: "{ itemId, styleId, kind: \"dropShadow\"|\"innerShadow\"|\"outerGlow\"|\"innerGlow\"|\"bevel\"|\"stroke\", compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removeLayerStyle",
        domain: "effects",
        description: "Remove a layer style by id",
        params: "{ itemId, styleId, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "createComposition",
        domain: "composition",
        description: "Create an empty nested composition",
        params: "{ id, fps, durationInFrames, width, height }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "deleteComposition",
        domain: "composition",
        description: "Delete a nested composition by id",
        params: "{ id }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setTimeRemap",
        domain: "composition",
        description: "Enable (at natural composition time or explicit seconds) or disable Time Remapping on a composition layer",
        params: "{ itemId, enabled, seconds?, frame?, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setProjectMetadata",
        domain: "composition",
        description: "Update canvas dimensions, fps, background, master bus dB, working format (float16 or float32), or OpenColorIO colour management (null turns it off)",
        params: "{ width?, height?, fps?, background?: [r,g,b], masterBusDb?, workingFormat?: \"float16\"|\"float32\", colorManagement?: { config, workingSpace, display, view, hdrView } | null }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setMediaPath",
        domain: "composition",
        description: "Bind or update a media asset path",
        params: "{ mediaId, path }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removeMediaPath",
        domain: "composition",
        description: "Remove a media asset binding",
        params: "{ mediaId }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "applyJsonPatch",
        domain: "composition",
        description: "Apply a schema 2.1 JSON patch (`{ ops: [{ op: \"upsert\"|\"remove\", in: \"items\"|\"tracks\"|\"transitions\"|\"keyframes\"|\"compositions\", value?, id?, composition? } | { op: \"set\", key: \"metadata\"|\"tracks\"|\"masterBusDb\"|\"busAudioEq\", value }] }`)",
        params: "{ patchJson: string, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "addAudioBus",
        domain: "mixer",
        description: "Add a submix bus to the root timeline's mixer",
        params: "{ id, name?, volume?, outputBusId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "removeAudioBus",
        domain: "mixer",
        description: "Remove a submix bus; what fed it goes where it went",
        params: "{ id }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "updateMixerStrip",
        domain: "mixer",
        description: "Set a track or bus strip's fader, pan, mute, solo, name, or output bus",
        params: "{ stripId, name?, volume?, pan?, muted?, solo?, outputBusId?: string|null }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setAudioSend",
        domain: "mixer",
        description: "Add or change a pre-fader or post-fader send from a strip to a bus",
        params: "{ stripId, busId, levelDb?, preFader? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removeAudioSend",
        domain: "mixer",
        description: "Remove a strip's send to a bus",
        params: "{ stripId, busId }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setAutomation",
        domain: "mixer",
        description: "Replace a strip's volume or pan automation lane (linear or hold keyframes)",
        params: "{ stripId, lane: \"volume\"|\"pan\", keyframes: [{ frame, value, easing?: \"linear\"|\"hold\" }] }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "recordAutomation",
        domain: "mixer",
        description: "Write a recorded fader or pan pass into a strip's automation lane",
        params: "{ stripId, lane: \"volume\"|\"pan\", points: [[frame, value], ...], guardFrames? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "mapClipChannels",
        domain: "mixer",
        description: "Map a multichannel clip's channels onto mono or stereo tracks",
        params: "{ itemId, targets: [{ channels: u16[], trackId, newItemId? }], compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setStripDsp",
        domain: "mixer",
        description: "Replace a track or bus strip's channel-strip DSP rack configuration",
        params: "{ stripId, dsp: ChannelStripDsp }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "updateStripDsp",
        domain: "mixer",
        description: "Partially update a track or bus strip's channel-strip DSP processors (EQ, compressor, limiter, gate, de-esser, loudness normalizer, voice isolation)",
        params: "{ stripId, patch: ChannelStripDspPatch }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "bypassStripDsp",
        domain: "mixer",
        description: "Toggle bypass on a strip's entire DSP rack or an individual DSP processor",
        params: "{ stripId, bypass, processor? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "reorderStripDsp",
        domain: "mixer",
        description: "Reorder the channel-strip DSP processor chain on a track or submix bus",
        params: "{ stripId, order: DspProcessorKind[] }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "normalizeStripLoudness",
        domain: "mixer",
        description: "Enable integrated LUFS loudness normalization with true-peak guard on a track or bus strip",
        params: "{ stripId, targetLufs, measuredLufs, truePeakLimitDbtp?, measuredTruePeakDbtp? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "addAudioPlugin",
        domain: "mixer",
        description: "Insert a CLAP, AudioUnit, or VST3 audio plugin slot onto a track or submix bus strip",
        params: "{ stripId, slot: AudioPluginSlot, index? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removeAudioPlugin",
        domain: "mixer",
        description: "Remove an audio plugin insert slot from a track or submix bus strip",
        params: "{ stripId, slotId }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "bypassAudioPlugin",
        domain: "mixer",
        description: "Toggle bypass on an audio plugin insert slot",
        params: "{ stripId, slotId, bypassed }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setAudioPluginParam",
        domain: "mixer",
        description: "Set a scalar parameter value on an audio plugin insert slot",
        params: "{ stripId, slotId, paramId: u32, value: number }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "reorderAudioPlugins",
        domain: "mixer",
        description: "Reorder the audio plugin insert slots on a track or submix bus strip",
        params: "{ stripId, order: string[] }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "deleteSourceRanges",
        domain: "timeline",
        description: "Cut source-time ranges (transcript words, sentences or pauses) from one or more clips and their synced sound, rippling unlocked tracks and rippleTrackIds while leaving lockedTrackIds untouched",
        params: "{ itemId?, ranges?: [{ start, end }], cuts?: [{ itemId, ranges }], rippleTrackIds?, lockedTrackIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setExpressionControl",
        domain: "keyframes",
        description: "Add or replace an Expression Control (slider, point, point3d, angle, checkbox, color, layer) on a layer",
        params: "{ itemId, controlId, kind: \"slider\"|\"point\"|\"point3d\"|\"angle\"|\"checkbox\"|\"color\"|\"layer\", value, name?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "removeExpressionControl",
        domain: "keyframes",
        description: "Remove an Expression Control and its keyframes from a layer",
        params: "{ itemId, controlId, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setCompositionControls",
        domain: "composition",
        description: "Replace a composition's promoted template controls (text, colours, Expression Controls)",
        params: "{ compositionId, controls: [{ id, targetItemId, property, name?, defaultValue? }] }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setCompositionControlOverride",
        domain: "composition",
        description: "Set or clear one template control's value on a composition layer (a template instance)",
        params: "{ itemId, controlId, value?: ControlValue|null, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "importTemplatePackage",
        domain: "composition",
        description: "Add a Motion Graphics Template package's compositions and media to the project",
        params: "{ packageJson: string }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "insertEdit",
        domain: "timeline",
        description: "Three/four-point insert: split and push later items on targets and sync-locked tracks",
        params: "{ source: { mediaId, kind, sourceIn?, sourceOut?, sourceFps?, sourceDuration?, sourceSize?, hasAudio? }, recordIn?, recordOut?, fit?: \"trim\"|\"fitToFill\", videoTrackId?, videoItemId?, audioTrackId?, audioItemId?, newTracks?, syncLockedTrackIds?, lockedTrackIds?, splitIds?, linkedGroupId?, splitGroupIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "overwriteEdit",
        domain: "timeline",
        description: "Three/four-point overwrite: replace the record range on the target tracks",
        params: "{ source: { mediaId, kind, sourceIn?, sourceOut?, sourceFps?, sourceDuration?, sourceSize?, hasAudio? }, recordIn?, recordOut?, fit?: \"trim\"|\"fitToFill\", videoTrackId?, videoItemId?, audioTrackId?, audioItemId?, newTracks?, lockedTrackIds?, splitIds?, linkedGroupId?, splitGroupIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "rippleTrim",
        domain: "timeline",
        description: "Move a clip edge and shift later items on its track and sync-locked tracks",
        params: "{ itemId, edge: \"start\"|\"end\", delta, linkedItemIds?, syncLockedTrackIds?, lockedTrackIds?, splitIds?, splitGroupIds?, mediaDurations?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "rollTrim",
        domain: "timeline",
        description: "Move the edit point between two adjacent clips without shifting",
        params: "{ leftItemId, rightItemId, delta, linkedEdits?: [{ leftItemId, rightItemId }], lockedTrackIds?, mediaDurations?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "slipTrim",
        domain: "timeline",
        description: "Shift a clip's source window, keeping its position and length",
        params: "{ itemId, delta, linkedItemIds?, lockedTrackIds?, mediaDurations?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "slideTrim",
        domain: "timeline",
        description: "Move a clip between its neighbours, which absorb the move",
        params: "{ itemId, delta, linkedItemIds?, lockedTrackIds?, mediaDurations?, originIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "splitItems",
        domain: "timeline",
        description: "Atomically split one or more clips at one or more timeline frames with linked-group relinking and transition repair",
        params: "{ cuts: [{ itemId, frame, newItemId? }], lockedTrackIds?, splitGroupIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "edgeTrim",
        domain: "timeline",
        description: "Trim a clip edge and its synchronized linked partners in place without rippling, clamping to media and neighbours",
        params: "{ itemId, edge: \"start\"|\"end\", delta, linkedItemIds?, lockedTrackIds?, breakTransitionIds?, attachedCaptions?: [{ captionId, clipId }], mediaDurations?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "applyPointTrack",
        domain: "tracking",
        description: "Bake a 2D point or two-point track into transform, 2D stabilize, or effect point keyframes",
        params: "{ itemId, target, track, timelineFrames?, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "applyPlanarTrack",
        domain: "tracking",
        description: "Bake a 4-corner planar track into corner-pin offsets and animated control keyframes",
        params: "{ itemId, curve, rectOrigin?: [x,y], rectSize?: [w,h], timelineFrames?, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "applyMaskTrack",
        domain: "tracking",
        description: "Bake a planar-tracked closed mask polygon into animated maskPath keyframes",
        params: "{ itemId, curve, timelineFrames?, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "addTextAnimator",
        domain: "text",
        description: "Append a stackable text animator with a default range selector to a text layer",
        params: "{ itemId, animatorId, name, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removeTextAnimator",
        domain: "text",
        description: "Remove a text animator and prune its keyframe lanes in one undo step",
        params: "{ itemId, animatorId, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setTextAnimators",
        domain: "text",
        description: "Replace or reorder a text layer's animator stack, pruning orphaned keyframes",
        params: "{ itemId, animators: TextAnimatorSpec[], compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setTextPath",
        domain: "text",
        description: "Set or clear a Bézier text path on a text layer, pruning margin keyframes when cleared",
        params: "{ itemId, path: TextPathSpec | null, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setLayer3d",
        domain: "scene3d",
        description: "Toggle 3D layer mode and optional 3D Collapse Transformations on a layer",
        params: "{ itemId, is3d, collapseTransformations?, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setTransform3d",
        domain: "scene3d",
        description: "Patch 3D position, anchor, scale, rotation, orientation, or Collapse Transformations on a layer",
        params: "{ itemId, patch: Transform3dPatch, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "addCamera",
        domain: "scene3d",
        description: "Add a 1-node or 2-node virtual 3D camera with physical lens and Depth of Field settings",
        params: "{ id, durationInFrames, name?, trackId?, from?, mode?: \"oneNode\"|\"twoNode\", position?: [x,y,z], pointOfInterest?: [x,y,z], focalLengthMm?, dof?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "updateCamera",
        domain: "scene3d",
        description: "Update position, point of interest, orientation, focal length, or Depth of Field on a 3D camera",
        params: "{ cameraId, patch: Camera3dPatch, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "addNull3d",
        domain: "scene3d",
        description: "Add a 3D Null layer for hierarchical 3D parenting rigs",
        params: "{ id, trackId, durationInFrames, from?, position?: [x,y,z], rotation?: [x,y,z], scale?: [x,y,z], compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "addLight3d",
        domain: "scene3d",
        description: "Add a 3D Point, Spot, Directional, or Ambient light with optional shadow mapping",
        params: "{ id, durationInFrames, name?, trackId?, from?, kind?: \"point\"|\"spot\"|\"directional\"|\"ambient\", patch?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "updateLight3d",
        domain: "scene3d",
        description: "Update color, intensity, cone, falloff, transform, or shadow parameters on a 3D light",
        params: "{ lightId, patch: Light3dPatch, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "removeLight3d",
        domain: "scene3d",
        description: "Remove a 3D light from a timeline by id",
        params: "{ lightId, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setExtrusion",
        domain: "scene3d",
        description: "Set or clear 3D extrusion depth, bevel profile, and PBR materials on a 3D text or shape layer",
        params: "{ itemId, extrusion: ExtrusionSettingsSpec | null, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "addGltfModel",
        domain: "scene3d",
        description: "Add a 3D glTF 2.0 / GLB PBR model layer to a timeline",
        params: "{ id, trackId, durationInFrames, mediaId, from?, scale?, iblIntensity?, castsShadows?, receivesShadows?, position?: [x,y,z], rotation?: [x,y,z], compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "applyCameraSolve",
        domain: "scene3d",
        description: "Create or update a solved 3D Camera with per-frame keyframes and optional ground-plane 3D Null, 3D Text, or Shadow Catcher layer",
        params: "{ cameraId, durationInFrames, focalLengthMm, keyframes: SolvedCameraKeyframe[], cameraName?, trackId?, from?, filmSizeMm?, zoomPx?, spawnTarget?, timelineFrames?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "createMulticamSequence",
        domain: "multicam",
        description: "Create a synchronized multicam composition and timeline clip from camera angles",
        params: "{ sequenceId, itemId, trackId, from, durationInFrames, angles: MulticamAngle[], name?, audioMode?, syncMethod?, activeAngle?, replaceItemIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "switchMulticamAngle",
        domain: "multicam",
        description: "Record a live multicam angle cut, roll an existing cut point, or change multicam audio routing",
        params: "{ itemId, timelineFrame, angleIndex?, rollCutIndex?, audioMode?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "flattenMulticam",
        domain: "multicam",
        description: "Losslessly expand a multicam clip onto standard timeline tracks with exact source offsets and continuous audio",
        params: "{ itemId, videoTrackId?, audioTrackId?, idPrefix?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "batch",
        domain: "session",
        description: "Execute multiple commands atomically as a single undoable session step, rolling back all steps if any fails",
        params: "{ commands: Command[], compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "insertFreezeFrame",
        domain: "timeline",
        description: "Split a video clip at a frame, insert a freeze-frame image layer, and shift downstream items on its track",
        params: "{ itemId, frame, freezeDuration, freezeItemId, rightItemId, mediaId, sourceWidth?, sourceHeight?, lockedTrackIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "joinItems",
        domain: "timeline",
        description: "Merge one or more groups of same-track, same-type clips into a single clip, coalescing speed curves, keyframes, and transitions",
        params: "{ groups: string[][], lockedTrackIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "rateStretch",
        domain: "timeline",
        description: "Rate-stretch one or more clips and their linked companions with configurable downstream/upstream ripple, speed-curve scaling, and keyframe scaling",
        params: "{ targets: RateStretchTarget[], rippleMode?, lockedTrackIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setSpeedCurve",
        domain: "timeline",
        description: "Apply or clear a variable speed ramp curve on a forward video clip and its linked companions with overlap-only ripple",
        params: "{ itemId, keys?: SpeedKey[] | null, linkedItemIds?, lockedTrackIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "rippleDeleteItems",
        domain: "timeline",
        description: "Delete one or more clips, close gaps on edited tracks, and propagate removed intervals across sync-locked tracks",
        params: "{ itemIds: string[], syncLockedTrackIds?, lockedTrackIds?, linkedSelection?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "closeGap",
        domain: "timeline",
        description: "Close an empty timeline gap on a track and propagate the removed interval across sync-locked tracks",
        params: "{ trackId, frame, syncLockedTrackIds?, lockedTrackIds?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setTracks",
        domain: "track",
        description: "Replace the timeline track list while preserving engine-owned mixer routing, optionally pruning orphaned items",
        params: "{ tracksJson: string, pruneOrphans?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "upsertItems",
        domain: "timeline",
        description: "Insert or update one or more schema 2.1 items with optional transition repair and engine-owned field preservation",
        params: "{ itemsJson: string, repairTransitions?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "patchItems",
        domain: "timeline",
        description: "Merge partial field or metadata patches onto existing authoritative items without overwriting untouched timing or geometry",
        params: "{ patchesJson: string, repairTransitions?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "removeItems",
        domain: "timeline",
        description: "Remove one or more items and their attached transitions, keyframes, extrusions, and shadow removal metadata",
        params: "{ itemIds: string[], repairTransitions?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "moveItems",
        domain: "timeline",
        description: "Move multiple items to new start frames or tracks, retargeting paired transitions and repairing overlaps",
        params: "{ moves: [{ itemId, newFrom, newTrackId? }], repairTransitions?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "duplicateItems",
        domain: "timeline",
        description: "Duplicate one or more items with fresh IDs, optional internal transition copies, and remapped keyframes/parenting",
        params: "{ copies: [{ sourceId, newId, newFrom, newTrackId, newLinkedGroupId?, newOriginId? }], copyTransitions?, copyKeyframes?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "updateTransition",
        domain: "timeline",
        description: "Update duration, presentation, direction, timing, alignment, bezier points, or shader properties on a transition",
        params: "{ transitionId, durationInFrames?, presentation?, direction?, timing?, alignment?, bezierPoints?, properties?, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "updateComposition",
        domain: "composition",
        description: "Update fps, durationInFrames, width, height, or background color on a nested composition",
        params: "{ id, fps?, durationInFrames?, width?, height?, background?: [r,g,b] | null, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "upsertComposition",
        domain: "composition",
        description: "Insert or replace a schema 2.1 nested composition while preserving engine-owned controls and routing",
        params: "{ compositionJson: string, compositionId? }",
        mutates_timeline: true,
    },
    CommandMeta {
        name: "setAudioBusState",
        domain: "mixer",
        description: "Update root masterBusDb and/or root or composition busAudioEq settings",
        params: "{ masterBusDb?, busAudioEqJson?: string | null, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setItemKeyframes",
        domain: "keyframes",
        description: "Replace or clear an item's canonical 2.1 keyframes, links, and expressions while preserving expression controls",
        params: "{ itemId, keyframesJson?: string | null, compositionId? }",
        mutates_timeline: false,
    },
    CommandMeta {
        name: "setItemEffects",
        domain: "effects",
        description: "Replace an item's canonical 2.1 GPU/warp/plugin effects list without mutating clip timing or geometry",
        params: "{ itemId, effectsJson: string, compositionId? }",
        mutates_timeline: false,
    },
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransformPatch {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub anchor_x: Option<f64>,
    pub anchor_y: Option<f64>,
    pub rotation: Option<f64>,
    pub flip_horizontal: Option<bool>,
    pub flip_vertical: Option<bool>,
    pub opacity: Option<f64>,
    pub corner_radius: Option<f64>,
    #[serde(default)]
    pub aspect_ratio_locked: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CropPatch {
    pub left: Option<f64>,
    pub right: Option<f64>,
    pub top: Option<f64>,
    pub bottom: Option<f64>,
    pub softness: Option<f64>,
    pub refit: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MotionBlurPatch {
    pub shutter_degrees: f64,
    #[serde(default)]
    pub smooth_slow_motion: Option<String>,
    #[serde(default)]
    pub flow_detail: Option<String>,
    #[serde(default)]
    pub flow_edges: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NewLayerKind {
    Image {
        #[serde(rename = "mediaId")]
        media_id: String,
    },
    Video {
        #[serde(rename = "mediaId")]
        media_id: String,
        #[serde(rename = "sourceStart", default)]
        source_start: f64,
        #[serde(rename = "sourceFps")]
        source_fps: Option<f64>,
        #[serde(rename = "sourceDuration")]
        source_duration: Option<f64>,
        #[serde(default = "default_speed")]
        speed: f64,
        #[serde(default)]
        muted: bool,
    },
    Text {
        text: String,
        #[serde(rename = "fontSize", default = "default_font_size")]
        font_size: f64,
        #[serde(rename = "fontFamily", default = "default_font_family")]
        font_family: String,
    },
    Null,
    Adjustment,
    Audio {
        #[serde(rename = "mediaId")]
        media_id: String,
        #[serde(rename = "sourceStart", default)]
        source_start: f64,
        #[serde(rename = "sourceFps")]
        source_fps: Option<f64>,
        #[serde(default)]
        volume: f64,
    },
    Composition {
        #[serde(rename = "compositionId")]
        composition_id: String,
        width: f64,
        height: f64,
    },
}

fn default_speed() -> f64 {
    1.0
}

fn default_font_size() -> f64 {
    64.0
}

fn default_font_family() -> String {
    "Inter".to_owned()
}

fn default_camera_solve_timeline_frames() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewLayerSpec {
    pub id: String,
    pub track_id: String,
    pub from: i64,
    pub duration_in_frames: i64,
    pub source_size: Option<(f64, f64)>,
    pub is_guide: Option<bool>,
    pub payload: NewLayerKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TransitionPropertySpec {
    Number(f64),
    List(Vec<Option<f64>>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTransitionSpec {
    pub id: String,
    pub track_id: String,
    pub left_clip_id: String,
    pub right_clip_id: String,
    pub presentation: String,
    pub duration_in_frames: f64,
    pub timing: Option<String>,
    pub direction: Option<String>,
    pub alignment: Option<f64>,
    #[serde(default)]
    pub bezier_points: Option<[f64; 4]>,
    #[serde(default)]
    pub properties: Option<Box<BTreeMap<String, TransitionPropertySpec>>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveItemTarget {
    #[serde(alias = "item_id")]
    pub item_id: String,
    #[serde(alias = "new_from")]
    pub new_from: i64,
    #[serde(default, alias = "new_track_id")]
    pub new_track_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateItemSpec {
    #[serde(alias = "source_id")]
    pub source_id: String,
    #[serde(alias = "new_id")]
    pub new_id: String,
    #[serde(alias = "new_from")]
    pub new_from: i64,
    #[serde(alias = "new_track_id")]
    pub new_track_id: String,
    #[serde(default, alias = "new_linked_group_id")]
    pub new_linked_group_id: Option<String>,
    #[serde(default, alias = "new_origin_id")]
    pub new_origin_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CommandPropertyValue {
    Scalar(f64),
    Vec2([f64; 2]),
    Vec3([f64; 3]),
    Bool(bool),
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EffectParamValue {
    Number(f64),
    Bool(bool),
    Text(String),
}

impl From<f64> for EffectParamValue {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<bool> for EffectParamValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<String> for EffectParamValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for EffectParamValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Command {
    AddTrack {
        composition_id: Option<String>,
        id: String,
        order: f64,
        visible: bool,
        solo: bool,
        muted: bool,
        volume: f64,
    },
    RemoveTrack {
        composition_id: Option<String>,
        id: String,
    },
    UpdateTrack {
        composition_id: Option<String>,
        id: String,
        order: Option<f64>,
        visible: Option<bool>,
        solo: Option<bool>,
        muted: Option<bool>,
        volume: Option<f64>,
        #[serde(default)]
        locked: Option<bool>,
        #[serde(default)]
        sync_locked: Option<bool>,
    },
    AddLayer {
        composition_id: Option<String>,
        spec: NewLayerSpec,
    },
    RemoveItem {
        composition_id: Option<String>,
        item_id: String,
    },
    MoveItem {
        composition_id: Option<String>,
        item_id: String,
        new_from: i64,
        new_track_id: Option<String>,
    },
    TrimItem {
        composition_id: Option<String>,
        item_id: String,
        new_from: i64,
        new_duration: i64,
        source_start_delta: f64,
    },
    SplitClip {
        composition_id: Option<String>,
        item_id: String,
        split_frame: i64,
        new_item_id: String,
    },
    RippleDelete {
        composition_id: Option<String>,
        item_id: String,
    },
    SetTransform {
        composition_id: Option<String>,
        item_id: String,
        transform: TransformPatch,
    },
    SetCrop {
        composition_id: Option<String>,
        item_id: String,
        crop: Option<CropPatch>,
    },
    SetGuide {
        composition_id: Option<String>,
        item_id: String,
        is_guide: bool,
    },
    SetBlendMode {
        composition_id: Option<String>,
        item_id: String,
        blend_mode: u32,
    },
    SetMotionBlur {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        #[serde(default)]
        motion_blur: Option<MotionBlurPatch>,
    },
    AddTransition {
        composition_id: Option<String>,
        transition: NewTransitionSpec,
    },
    RemoveTransition {
        composition_id: Option<String>,
        transition_id: String,
    },
    SetKeyframe {
        composition_id: Option<String>,
        item_id: String,
        property: String,
        frame: f64,
        value: CommandPropertyValue,
        easing: String,
    },
    RemoveKeyframe {
        composition_id: Option<String>,
        item_id: String,
        property: String,
        frame: f64,
    },
    ClearKeyframeLane {
        composition_id: Option<String>,
        item_id: String,
        property: String,
    },
    SetPropertyLink {
        composition_id: Option<String>,
        item_id: String,
        target_property: String,
        source_item_id: String,
        source_property: String,
        enabled: bool,
        offset_frames: f64,
    },
    RemovePropertyLink {
        composition_id: Option<String>,
        item_id: String,
        target_property: String,
    },
    SetPropertyExpression {
        composition_id: Option<String>,
        item_id: String,
        target_property: String,
        source: String,
        enabled: bool,
    },
    RemovePropertyExpression {
        composition_id: Option<String>,
        item_id: String,
        target_property: String,
    },
    AddEffect {
        composition_id: Option<String>,
        item_id: String,
        effect_id: String,
        kind: String,
        #[serde(default)]
        params: BTreeMap<String, EffectParamValue>,
    },
    RemoveEffect {
        composition_id: Option<String>,
        item_id: String,
        effect_id: String,
    },
    UpdateEffectParam {
        composition_id: Option<String>,
        item_id: String,
        effect_id: String,
        param: String,
        value: EffectParamValue,
    },
    SetEffectEnabled {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        effect_id: String,
        enabled: bool,
    },
    ReorderEffects {
        composition_id: Option<String>,
        item_id: String,
        order: Vec<String>,
    },
    SetMaskExpansion {
        composition_id: Option<String>,
        item_id: String,
        expansion: f64,
    },
    SetMaskBooleanMode {
        composition_id: Option<String>,
        item_id: String,
        mode: String,
    },
    AddLayerStyle {
        composition_id: Option<String>,
        item_id: String,
        style_id: String,
        kind: String,
    },
    RemoveLayerStyle {
        composition_id: Option<String>,
        item_id: String,
        style_id: String,
    },
    CreateComposition {
        id: String,
        fps: f64,
        duration_in_frames: i64,
        width: f64,
        height: f64,
    },
    DeleteComposition {
        id: String,
        #[serde(default)]
        composition_id: Option<String>,
    },
    UpdateComposition {
        id: String,
        #[serde(default)]
        composition_id: Option<String>,
        #[serde(default)]
        fps: Option<f64>,
        #[serde(default)]
        duration_in_frames: Option<i64>,
        #[serde(default)]
        width: Option<f64>,
        #[serde(default)]
        height: Option<f64>,
        #[serde(
            default,
            deserialize_with = "double_option_of",
            skip_serializing_if = "Option::is_none"
        )]
        background: Option<Option<[u8; 3]>>,
    },
    UpsertComposition {
        composition_json: String,
        #[serde(default)]
        composition_id: Option<String>,
    },
    SetAudioBusState {
        #[serde(default)]
        composition_id: Option<String>,
        #[serde(default)]
        master_bus_db: Option<f64>,
        #[serde(
            default,
            deserialize_with = "double_option_of",
            skip_serializing_if = "Option::is_none"
        )]
        bus_audio_eq_json: Option<Option<String>>,
    },
    SetTracks {
        #[serde(default)]
        composition_id: Option<String>,
        tracks_json: String,
        #[serde(default)]
        prune_orphans: bool,
    },
    UpsertItems {
        #[serde(default)]
        composition_id: Option<String>,
        items_json: String,
        #[serde(default)]
        repair_transitions: bool,
    },
    PatchItems {
        #[serde(default)]
        composition_id: Option<String>,
        patches_json: String,
        #[serde(default)]
        repair_transitions: bool,
    },
    RemoveItems {
        #[serde(default)]
        composition_id: Option<String>,
        item_ids: Vec<String>,
        #[serde(default)]
        repair_transitions: bool,
    },
    MoveItems {
        #[serde(default)]
        composition_id: Option<String>,
        moves: Vec<MoveItemTarget>,
        #[serde(default)]
        repair_transitions: bool,
    },
    DuplicateItems {
        #[serde(default)]
        composition_id: Option<String>,
        copies: Vec<DuplicateItemSpec>,
        #[serde(default = "default_true")]
        copy_transitions: bool,
        #[serde(default = "default_true")]
        copy_keyframes: bool,
    },
    UpdateTransition {
        #[serde(default)]
        composition_id: Option<String>,
        transition_id: String,
        #[serde(default)]
        duration_in_frames: Option<f64>,
        #[serde(default)]
        presentation: Option<String>,
        #[serde(
            default,
            deserialize_with = "double_option_of",
            skip_serializing_if = "Option::is_none"
        )]
        direction: Option<Option<String>>,
        #[serde(default)]
        timing: Option<String>,
        #[serde(default)]
        alignment: Option<f64>,
        #[serde(
            default,
            deserialize_with = "double_option_of",
            skip_serializing_if = "Option::is_none"
        )]
        bezier_points: Option<Option<[f64; 4]>>,
        #[serde(default)]
        properties: Option<Box<BTreeMap<String, TransitionPropertySpec>>>,
    },
    SetItemKeyframes {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        #[serde(default)]
        keyframes_json: Option<String>,
    },
    SetItemEffects {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        effects_json: String,
    },
    SetTimeRemap {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        enabled: bool,
        #[serde(default)]
        seconds: Option<f64>,
        #[serde(default)]
        frame: Option<i64>,
    },
    SetProjectMetadata {
        width: Option<u32>,
        height: Option<u32>,
        fps: Option<f64>,
        background: Option<[u8; 3]>,
        master_bus_db: Option<f64>,
        working_format: Option<String>,
        /// The OpenColorIO pipeline, or `null` to stop colour managing; absent leaves it as it is.
        #[serde(
            default,
            deserialize_with = "double_option_of",
            skip_serializing_if = "Option::is_none"
        )]
        color_management: Option<Option<crate::project::ColorManagement>>,
    },
    SetMediaPath {
        media_id: String,
        path: String,
    },
    RemoveMediaPath {
        media_id: String,
    },
    ApplyJsonPatch {
        #[serde(default)]
        composition_id: Option<String>,
        patch_json: String,
    },
    AddAudioBus {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        volume: Option<f64>,
        #[serde(default)]
        output_bus_id: Option<String>,
    },
    RemoveAudioBus {
        id: String,
    },
    UpdateMixerStrip {
        strip_id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        volume: Option<f64>,
        #[serde(default)]
        pan: Option<f64>,
        #[serde(default)]
        muted: Option<bool>,
        #[serde(default)]
        solo: Option<bool>,
        /// A bus id, or `null` for the master; absent leaves the output alone.
        #[serde(
            default,
            deserialize_with = "audio::double_option",
            skip_serializing_if = "Option::is_none"
        )]
        output_bus_id: Option<Option<String>>,
    },
    SetAudioSend {
        strip_id: String,
        bus_id: String,
        #[serde(default)]
        level_db: Option<f64>,
        #[serde(default)]
        pre_fader: Option<bool>,
    },
    RemoveAudioSend {
        strip_id: String,
        bus_id: String,
    },
    SetAutomation {
        strip_id: String,
        lane: String,
        keyframes: Vec<audio::AutomationPoint>,
    },
    RecordAutomation {
        strip_id: String,
        lane: String,
        /// `[frame, value]` pairs in frame order, as the fader moved.
        points: Vec<[f64; 2]>,
        #[serde(default)]
        guard_frames: Option<f64>,
    },
    MapClipChannels {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        targets: Vec<audio::ChannelTarget>,
    },
    SetStripDsp {
        strip_id: String,
        dsp: Box<crate::audio_dsp::ChannelStripDsp>,
    },
    UpdateStripDsp {
        strip_id: String,
        patch: Box<crate::audio_dsp::ChannelStripDspPatch>,
    },
    BypassStripDsp {
        strip_id: String,
        bypass: bool,
        #[serde(default)]
        processor: Option<crate::audio_dsp::DspProcessorKind>,
    },
    ReorderStripDsp {
        strip_id: String,
        order: Vec<crate::audio_dsp::DspProcessorKind>,
    },
    NormalizeStripLoudness {
        strip_id: String,
        target_lufs: f64,
        measured_lufs: f64,
        #[serde(default)]
        true_peak_limit_dbtp: Option<f64>,
        #[serde(default)]
        measured_true_peak_dbtp: Option<f64>,
    },
    AddAudioPlugin {
        strip_id: String,
        slot: crate::audio::mixer::AudioPluginSlot,
        #[serde(default)]
        index: Option<usize>,
    },
    RemoveAudioPlugin {
        strip_id: String,
        slot_id: String,
    },
    BypassAudioPlugin {
        strip_id: String,
        slot_id: String,
        bypassed: bool,
    },
    SetAudioPluginParam {
        strip_id: String,
        slot_id: String,
        param_id: u32,
        value: f64,
    },
    ReorderAudioPlugins {
        strip_id: String,
        order: Vec<String>,
    },
    DeleteSourceRanges {
        #[serde(default)]
        composition_id: Option<String>,
        #[serde(default)]
        item_id: String,
        #[serde(default)]
        ranges: Vec<crate::transcript::SourceRange>,
        /// Optional list of per-clip cut targets, executed atomically in a single undo step.
        #[serde(default)]
        cuts: Vec<transcript::SourceRangeCutTarget>,
        /// Other tracks that keep sync with the cut (the editor's sync-locked tracks): each removed span is
        /// cut out of them too and what follows moves left with it.
        #[serde(default)]
        ripple_track_ids: Vec<String>,
        /// Tracks that must never be cut or rippled (even if synced or listed in `ripple_track_ids`).
        #[serde(default)]
        locked_track_ids: Vec<String>,
    },
    SetExpressionControl {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        control_id: String,
        #[serde(default)]
        name: Option<String>,
        kind: String,
        /// A number, a point (`[x, y]` / `[x, y, z]`), a `#rrggbb` colour, a boolean or a layer id.
        value: crate::template::ControlValue,
    },
    RemoveExpressionControl {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        control_id: String,
    },
    SetCompositionControls {
        composition_id: String,
        controls: Vec<templates::PromotedControlSpec>,
    },
    /// `value: null` (or absent) clears the instance's value, so the template's own shows.
    SetCompositionControlOverride {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        control_id: String,
        #[serde(default)]
        value: Option<crate::template::ControlValue>,
    },
    ImportTemplatePackage {
        package_json: String,
    },
    /// Fields: [`EditArgs`].
    InsertEdit(Box<EditArgs>),
    /// Fields: [`EditArgs`].
    OverwriteEdit(Box<EditArgs>),
    RippleTrim {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        edge: TrimEdge,
        delta: i64,
        #[serde(default)]
        linked_item_ids: Vec<String>,
        #[serde(default)]
        sync_locked_track_ids: Vec<String>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
        #[serde(default)]
        split_ids: BTreeMap<String, String>,
        /// See [`SplitGroups`].
        #[serde(default)]
        split_group_ids: SplitGroups,
        #[serde(default)]
        media_durations: BTreeMap<String, f64>,
    },
    RollTrim {
        #[serde(default)]
        composition_id: Option<String>,
        left_item_id: String,
        right_item_id: String,
        delta: i64,
        #[serde(default)]
        linked_edits: Vec<RollPair>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
        #[serde(default)]
        media_durations: BTreeMap<String, f64>,
    },
    SlipTrim {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        delta: i64,
        #[serde(default)]
        linked_item_ids: Vec<String>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
        #[serde(default)]
        media_durations: BTreeMap<String, f64>,
    },
    SlideTrim {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        delta: i64,
        #[serde(default)]
        linked_item_ids: Vec<String>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
        #[serde(default)]
        media_durations: BTreeMap<String, f64>,
        /// The `originId` of the slid clips and their neighbours, by item id: display data the
        /// session does not keep. Pieces of one clip share it, and only a slide between pieces of
        /// one origin keeps the picture continuous. An item left out has none.
        #[serde(default)]
        origin_ids: BTreeMap<String, String>,
    },
    SplitItems {
        #[serde(default)]
        composition_id: Option<String>,
        cuts: Vec<SplitCut>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
        /// See [`SplitGroups`].
        #[serde(default)]
        split_group_ids: SplitGroups,
    },
    EdgeTrim {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        edge: TrimEdge,
        delta: i64,
        /// `None` derives linked partners from `linked_group_id`; `Some([])` trims strictly solo.
        #[serde(default)]
        linked_item_ids: Option<Vec<String>>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
        #[serde(default)]
        break_transition_ids: Vec<String>,
        #[serde(default)]
        attached_captions: Vec<AttachedCaption>,
        #[serde(default)]
        media_durations: BTreeMap<String, f64>,
    },
    InsertFreezeFrame {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        frame: i64,
        freeze_duration: i64,
        freeze_item_id: String,
        right_item_id: String,
        media_id: String,
        #[serde(default)]
        source_width: Option<u32>,
        #[serde(default)]
        source_height: Option<u32>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
    },
    JoinItems {
        #[serde(default)]
        composition_id: Option<String>,
        groups: Vec<Vec<String>>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
    },
    RateStretch {
        #[serde(default)]
        composition_id: Option<String>,
        targets: Vec<RateStretchTarget>,
        #[serde(default)]
        ripple_mode: RateStretchRippleMode,
        #[serde(default)]
        locked_track_ids: Vec<String>,
    },
    SetSpeedCurve {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        #[serde(default)]
        keys: Option<Vec<crate::timeline::speed::SpeedKey>>,
        #[serde(default)]
        linked_item_ids: Option<Vec<String>>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
    },
    RippleDeleteItems {
        #[serde(default)]
        composition_id: Option<String>,
        item_ids: Vec<String>,
        #[serde(default)]
        sync_locked_track_ids: Vec<String>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
        #[serde(default = "default_true")]
        linked_selection: bool,
    },
    CloseGap {
        #[serde(default)]
        composition_id: Option<String>,
        track_id: String,
        frame: i64,
        #[serde(default)]
        sync_locked_track_ids: Vec<String>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
    },
    Batch {
        #[serde(default)]
        composition_id: Option<String>,
        #[serde(default)]
        cross_scope: bool,
        commands: Vec<Command>,
    },
    ApplyPointTrack {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        target: track::PointTrackBindTarget,
        track: track::PointTrackSource,
        #[serde(default)]
        timeline_frames: bool,
    },
    ApplyPlanarTrack {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        curve: crate::track::PlanarTrackCurve,
        #[serde(default)]
        rect_origin: Option<[f64; 2]>,
        #[serde(default)]
        rect_size: Option<[f64; 2]>,
        #[serde(default)]
        timeline_frames: bool,
    },
    ApplyMaskTrack {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        curve: crate::track::MaskTrackCurve,
        #[serde(default)]
        timeline_frames: bool,
    },
    AddTextAnimator {
        composition_id: Option<String>,
        item_id: String,
        animator_id: String,
        name: String,
    },
    RemoveTextAnimator {
        composition_id: Option<String>,
        item_id: String,
        animator_id: String,
    },
    SetTextAnimators {
        composition_id: Option<String>,
        item_id: String,
        animators: Vec<TextAnimatorSpec>,
    },
    SetTextPath {
        composition_id: Option<String>,
        item_id: String,
        path: Option<TextPathSpec>,
    },
    SetLayer3d {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        is_3d: bool,
        #[serde(default)]
        collapse_transformations: Option<bool>,
    },
    SetTransform3d {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        patch: Box<scene3d::Transform3dPatch>,
    },
    AddCamera {
        #[serde(default)]
        composition_id: Option<String>,
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        from: i64,
        duration_in_frames: i64,
        #[serde(default)]
        mode: Option<String>,
        #[serde(default)]
        position: Option<[f64; 3]>,
        #[serde(default)]
        point_of_interest: Option<[f64; 3]>,
        #[serde(default)]
        focal_length_mm: Option<f64>,
        #[serde(default)]
        dof: Option<Box<scene3d::CameraDofPatch>>,
    },
    UpdateCamera {
        #[serde(default)]
        composition_id: Option<String>,
        camera_id: String,
        patch: Box<scene3d::Camera3dPatch>,
    },
    AddNull3d {
        #[serde(default)]
        composition_id: Option<String>,
        id: String,
        track_id: String,
        #[serde(default)]
        from: i64,
        duration_in_frames: i64,
        #[serde(default)]
        position: Option<[f64; 3]>,
        #[serde(default)]
        rotation: Option<[f64; 3]>,
        #[serde(default)]
        scale: Option<[f64; 3]>,
    },
    AddLight3d {
        #[serde(default)]
        composition_id: Option<String>,
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        from: i64,
        duration_in_frames: i64,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        patch: Option<Box<scene3d_lights::Light3dPatch>>,
    },
    UpdateLight3d {
        #[serde(default)]
        composition_id: Option<String>,
        light_id: String,
        patch: Box<scene3d_lights::Light3dPatch>,
    },
    RemoveLight3d {
        #[serde(default)]
        composition_id: Option<String>,
        light_id: String,
    },
    SetExtrusion {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        #[serde(default)]
        extrusion: Option<Box<scene3d_lights::ExtrusionSettingsSpec>>,
    },
    AddGltfModel {
        #[serde(default)]
        composition_id: Option<String>,
        id: String,
        track_id: String,
        #[serde(default)]
        from: i64,
        duration_in_frames: i64,
        media_id: String,
        #[serde(default)]
        scale: Option<f64>,
        #[serde(default)]
        ibl_intensity: Option<f64>,
        #[serde(default)]
        casts_shadows: Option<bool>,
        #[serde(default)]
        receives_shadows: Option<bool>,
        #[serde(default)]
        position: Option<[f64; 3]>,
        #[serde(default)]
        rotation: Option<[f64; 3]>,
    },
    ApplyCameraSolve {
        #[serde(default)]
        composition_id: Option<String>,
        camera_id: String,
        #[serde(default)]
        camera_name: Option<String>,
        #[serde(default)]
        track_id: Option<String>,
        #[serde(default)]
        from: i64,
        duration_in_frames: i64,
        focal_length_mm: f64,
        #[serde(default)]
        film_size_mm: Option<f64>,
        #[serde(default)]
        zoom_px: Option<f64>,
        keyframes: Vec<camera_track::SolvedCameraKeyframe>,
        #[serde(default)]
        spawn_target: Option<Box<camera_track::GroundPlaneSpawnSpec>>,
        #[serde(default = "default_camera_solve_timeline_frames")]
        timeline_frames: bool,
    },
    CreateMulticamSequence {
        #[serde(default)]
        composition_id: Option<String>,
        sequence_id: String,
        item_id: String,
        track_id: String,
        #[serde(default)]
        name: String,
        from: i64,
        duration_in_frames: i64,
        angles: Vec<crate::multicam::MulticamAngle>,
        #[serde(default)]
        audio_mode: crate::multicam::MulticamAudioMode,
        #[serde(default)]
        sync_method: crate::multicam::MulticamSyncMethod,
        #[serde(default)]
        active_angle: usize,
        #[serde(default)]
        replace_item_ids: Vec<String>,
    },
    SwitchMulticamAngle {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        timeline_frame: i64,
        #[serde(default)]
        angle_index: Option<usize>,
        #[serde(default)]
        roll_cut_index: Option<usize>,
        #[serde(default)]
        audio_mode: Option<crate::multicam::MulticamAudioMode>,
    },
    FlattenMulticam {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        #[serde(default)]
        video_track_id: Option<String>,
        #[serde(default)]
        audio_track_id: Option<String>,
        #[serde(default)]
        id_prefix: Option<String>,
    },
}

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
            Self::SetGuide { .. } => "setGuide",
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
            Self::UpsertItems { .. } => "upsertItems",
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
            Self::ApplyJsonPatch { .. } => "applyJsonPatch",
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
            Self::AddNull3d { .. } => "addNull3d",
            Self::AddLight3d { .. } => "addLight3d",
            Self::UpdateLight3d { .. } => "updateLight3d",
            Self::RemoveLight3d { .. } => "removeLight3d",
            Self::SetExtrusion { .. } => "setExtrusion",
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
            | Self::SetGuide { composition_id, .. }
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
            | Self::UpsertItems { composition_id, .. }
            | Self::PatchItems { composition_id, .. }
            | Self::RemoveItems { composition_id, .. }
            | Self::MoveItems { composition_id, .. }
            | Self::DuplicateItems { composition_id, .. }
            | Self::UpdateTransition { composition_id, .. }
            | Self::SetItemKeyframes { composition_id, .. }
            | Self::SetItemEffects { composition_id, .. } => composition_id.as_deref(),
            Self::ApplyJsonPatch { composition_id, .. }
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
            | Self::AddNull3d { composition_id, .. }
            | Self::AddLight3d { composition_id, .. }
            | Self::UpdateLight3d { composition_id, .. }
            | Self::RemoveLight3d { composition_id, .. }
            | Self::SetExtrusion { composition_id, .. }
            | Self::AddGltfModel { composition_id, .. }
            | Self::ApplyCameraSolve { composition_id, .. }
            | Self::CreateMulticamSequence { composition_id, .. }
            | Self::SwitchMulticamAngle { composition_id, .. }
            | Self::FlattenMulticam { composition_id, .. } => composition_id.as_deref(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Tracks,
    Items,
    Transforms,
    Keyframes,
    Effects,
    Transitions,
    Metadata,
    Media,
    Composition,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDelta {
    pub revision: u64,
    pub command: String,
    pub composition_id: Option<String>,
    pub changes: Vec<ChangeKind>,
    pub affected_item_ids: Vec<String>,
    pub affected_frame_ranges: Vec<(i64, i64)>,
    /// The transitions an editorial command removed because their clips can no longer hold
    /// them, in timeline order. Empty for every other command and for an undo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transition_breakages: Vec<TransitionBreakage>,
    /// `(source_item_id, created_item_id)` pairs created by split / freeze / sync-lock cut commands
    /// so UI projections can inherit display-only metadata (`label`, `src`, `transcriptCaptions`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split_origins: Vec<(String, String)>,
}

/// Why an edit removed a transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionBreakageReason {
    /// A clip of the transition is gone and no clip next to the other one can take its place.
    ClipDeleted,
    /// Its clips are on different tracks.
    CrossTrack,
    /// Its clips no longer meet or overlap at the cut.
    NotAdjacent,
    /// A clip of the transition is not a video, a still or a composition.
    InvalidType,
    /// Its clips have no media past the cut for a transition of any length.
    InsufficientHandle,
    /// The overlap under it, or a clip, is too short for any length.
    InvalidDuration,
}

/// A transition an edit removed, with the message the editor shows for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionBreakage {
    pub transition_id: String,
    pub reason: TransitionBreakageReason,
    pub message: String,
    /// The clips that broke it: the deleted ones for [`TransitionBreakageReason::ClipDeleted`],
    /// else both of its clips.
    pub affected_clip_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "error", rename_all = "camelCase")]
pub enum SessionError {
    RevisionConflict { expected: u64, actual: u64 },
    NotFound { what: String },
    Invalid { reason: String },
    EmptyStack,
    Parse { reason: String },
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RevisionConflict { expected, actual } => {
                write!(f, "revision conflict: expected {expected}, actual {actual}")
            }
            Self::NotFound { what } => write!(f, "not found: {what}"),
            Self::Invalid { reason } => write!(f, "invalid command: {reason}"),
            Self::EmptyStack => write!(f, "nothing to undo or redo"),
            Self::Parse { reason } => write!(f, "parse error: {reason}"),
        }
    }
}

impl std::error::Error for SessionError {}

#[derive(Clone, Debug)]
pub(crate) enum InverseOp {
    RemoveTrack {
        composition_id: Option<String>,
        id: String,
    },
    RestoreTrack {
        composition_id: Option<String>,
        index: usize,
        track: TrackSnapshot,
    },
    RestoreTrackProps {
        composition_id: Option<String>,
        track: TrackSnapshot,
    },
    RemoveAddedLayer {
        composition_id: Option<String>,
        item_id: String,
    },
    RestoreRemovedItem {
        composition_id: Option<String>,
        item: RemovedItemSnapshot,
        keyframes: Option<(String, ItemKeyframes)>,
        transitions: Vec<(usize, Transition)>,
    },
    RestoreMove {
        composition_id: Option<String>,
        item_id: String,
        old_from: i64,
        old_track_id: String,
    },
    RestoreTrim {
        composition_id: Option<String>,
        item_id: String,
        old_from: i64,
        old_duration: i64,
        old_source_start: Option<f64>,
        old_audio_source_start: Option<(i64, f64)>,
    },
    RestoreSplit {
        composition_id: Option<String>,
        left_item_id: String,
        right_item_id: String,
        old_duration: i64,
        old_clip: Option<Box<crate::timeline::video::VideoClip>>,
        old_audio_speed: Option<f64>,
        old_embedded_audio_source_start: Option<f64>,
        old_origin_id: Option<String>,
        retargeted_transition_ids: Vec<String>,
    },
    RestoreRippleDelete {
        composition_id: Option<String>,
        deleted_item: RemovedItemSnapshot,
        deleted_keyframes: Option<(String, ItemKeyframes)>,
        deleted_transitions: Vec<(usize, Transition)>,
        shifted_ids: Vec<(String, i64)>,
    },
    RestoreTransform {
        composition_id: Option<String>,
        item_id: String,
        old_transform: Option<TransformProperties>,
    },
    RestoreCrop {
        composition_id: Option<String>,
        item_id: String,
        old_crop: Option<CropSettings>,
    },
    RestoreGuide {
        composition_id: Option<String>,
        item_id: String,
        old_guide: bool,
    },
    RestoreBlendMode {
        composition_id: Option<String>,
        item_id: String,
        old_blend: u32,
    },
    RestoreMotionBlur {
        composition_id: Option<String>,
        item_id: String,
        old_motion_blur: Option<crate::project::MotionBlurSpec>,
    },
    RemoveTransition {
        composition_id: Option<String>,
        transition_id: String,
    },
    RestoreTransition {
        composition_id: Option<String>,
        index: usize,
        transition: Transition,
    },
    RestoreKeyframes {
        composition_id: Option<String>,
        item_id: String,
        old: Option<ItemKeyframes>,
    },
    RestoreEffects {
        composition_id: Option<String>,
        item_id: String,
        old_effects: Vec<Effect>,
    },
    RestoreEffectParam {
        composition_id: Option<String>,
        item_id: String,
        effect_id: String,
        param: String,
        old_value: Option<Param>,
    },
    RestoreEffectEnabled {
        composition_id: Option<String>,
        item_id: String,
        effect_id: String,
        old_enabled: bool,
    },
    RestoreMaskExpansion {
        composition_id: Option<String>,
        item_id: String,
        old_expansion: f64,
    },
    RestoreMaskBooleanMode {
        composition_id: Option<String>,
        item_id: String,
        old_mode: MaskBooleanMode,
    },
    RestoreLayerStyles {
        composition_id: Option<String>,
        item_id: String,
        old_styles: Vec<LayerStyle>,
    },
    RemoveComposition {
        id: String,
    },
    RestoreComposition {
        id: String,
        scope_composition_id: Option<String>,
        comp: Composition,
    },
    RestoreCompositionMeta {
        id: String,
        composition_id: Option<String>,
        fps: f64,
        duration_in_frames: i64,
        width: f64,
        height: f64,
        background: Option<[u8; 3]>,
    },
    RestoreUpsertedComposition {
        id: String,
        composition_id: Option<String>,
        old: Option<Composition>,
    },
    RestoreAudioBusState {
        composition_id: Option<String>,
        old_master_bus_db: Option<f64>,
        old_bus_audio_eq: Option<Option<crate::audio_dsp::AudioEqSettings>>,
    },
    RestoreTracksAndOrphans(Box<structure::TracksAndOrphansUndo>),
    RestoreUpsertedItems(Box<structure::UpsertedItemsUndo>),
    RestoreRemovedItems(Box<structure::RemovedItemsUndo>),
    RestoreMovedItems(Box<structure::MovedItemsUndo>),
    RemoveDuplicatedItems(Box<structure::DuplicatedItemsUndo>),
    RestoreUpdatedTransition {
        composition_id: Option<String>,
        transition: Transition,
    },
    RestoreTimeRemap {
        composition_id: Option<String>,
        item_id: String,
        old_time_remap: Option<f64>,
        old_keyframes: Option<ItemKeyframes>,
    },
    RestoreProjectMetadata {
        width: u32,
        height: u32,
        fps: f64,
        background: [u8; 3],
        master_bus_db: f64,
        working_format: crate::project::WorkingFormat,
        color_management: Option<crate::project::ColorManagement>,
    },
    RestoreMediaPath {
        media_id: String,
        old_path: Option<String>,
    },
    RestorePatchedSections {
        composition_id: Option<String>,
        root_metadata: Option<(u32, u32, f64, [u8; 3])>,
        root_master_bus_db: Option<f64>,
        root_bus_audio_eq: Option<Option<crate::audio_dsp::AudioEqSettings>>,
        root_timeline: Option<crate::project::Timeline>,
        compositions: Vec<(String, Option<Composition>)>,
    },
    RestoreMixer {
        buses: Option<Vec<crate::audio::mixer::AudioBus>>,
        tracks: Vec<audio::TrackMix>,
    },
    RestoreChannelMap {
        composition_id: Option<String>,
        item_id: String,
        old_track_id: String,
        old_map: Option<Vec<u16>>,
        old_embedded_muted: Option<bool>,
        added_items: Vec<String>,
        added_tracks: Vec<String>,
    },
    RestoreControlOverride {
        composition_id: Option<String>,
        item_id: String,
        control_id: String,
        old: Option<crate::template::ControlValue>,
    },
    RemoveImportedTemplate {
        compositions: Vec<String>,
        media: Vec<String>,
    },
    RestoreNleEdit {
        composition_id: Option<String>,
        undo: Box<nle_trim::NleUndo>,
    },
    RestoreTrackBinding(Box<track::TrackBindingSnapshot>),
    RestoreTextAnimators {
        composition_id: Option<String>,
        item_id: String,
        old_animators: Vec<crate::text_animator::TextAnimator>,
        old_keyframes: Option<ItemKeyframes>,
    },
    RestoreTextPath {
        composition_id: Option<String>,
        item_id: String,
        old_path: Option<crate::text_animator::TextPath>,
        old_keyframes: Option<ItemKeyframes>,
    },
    RestoreScene3d(Box<scene3d::Scene3dUndo>),
    RestoreScene3dLights(Box<scene3d_lights::Scene3dLightsUndo>),
    RestoreCameraSolve(Box<camera_track::CameraSolveUndoSnapshot>),
    RestoreMulticam(Box<multicam::MulticamUndoSnapshot>),
    RestoreMulticamSwitch(Box<multicam::MulticamSwitchSnapshot>),
    RestoreBatch {
        composition_id: Option<String>,
        steps: Vec<(InverseOp, String)>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct TrackSnapshot {
    pub id: String,
    pub order: f64,
    pub visible: bool,
    pub solo: bool,
    pub muted: bool,
    pub volume: f64,
    pub locked: bool,
    pub sync_locked: bool,
    pub routing: crate::audio::mixer::Routing,
    pub audio_eq: Option<crate::audio_dsp::AudioEqSettings>,
}

#[derive(Clone, Debug)]
pub(crate) enum RemovedItemSnapshot {
    Layer(usize, Box<Layer>),
    Mask(usize, MaskLayer),
    Controller(usize, Controller),
    Adjustment(usize, AdjustmentLayer),
    Audio(usize, AudioItem),
}

#[derive(Clone, Debug)]
pub(crate) struct InversePair {
    pub undo: InverseOp,
    pub cmd_replay: Command,
    pub delta: SessionDelta,
    pub old_shadow_removals: crate::project::io::ShadowRemovalDiff,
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

const MAX_BATCH_DEPTH: usize = 8;

fn default_true() -> bool {
    true
}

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
        | Command::RemoveTransition { .. } => timeline::exec(project, cmd, &mut delta)?,
        Command::SetTracks { .. }
        | Command::UpsertItems { .. }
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
        | Command::RemoveMediaPath { .. }
        | Command::ApplyJsonPatch { .. } => composition::exec(project, cmd, &mut delta)?,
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

/// A field that may be absent (`None`), `null` (`Some(None)`) or a value.
fn double_option_of<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// The camelCase aliases (`itemId`, `splitFrame`, ...) command JSON may use for the snake_case fields of
/// [`Command`]'s serde schema; [`normalize_command_json`] renames them.
pub(crate) fn command_field_aliases() -> &'static [(&'static str, &'static str)] {
    const FIELD_ALIASES: &[(&str, &str)] = &[
        ("compositionId", "composition_id"),
        ("itemId", "item_id"),
        ("newFrom", "new_from"),
        ("newTrackId", "new_track_id"),
        ("newDuration", "new_duration"),
        ("sourceStartDelta", "source_start_delta"),
        ("splitFrame", "split_frame"),
        ("newItemId", "new_item_id"),
        ("isGuide", "is_guide"),
        ("blendMode", "blend_mode"),
        ("motionBlur", "motion_blur"),
        ("transitionId", "transition_id"),
        ("targetProperty", "target_property"),
        ("sourceItemId", "source_item_id"),
        ("sourceProperty", "source_property"),
        ("offsetFrames", "offset_frames"),
        ("effectId", "effect_id"),
        ("styleId", "style_id"),
        ("durationInFrames", "duration_in_frames"),
        ("masterBusDb", "master_bus_db"),
        ("mediaId", "media_id"),
        ("patchJson", "patch_json"),
        ("outputBusId", "output_bus_id"),
        ("stripId", "strip_id"),
        ("busId", "bus_id"),
        ("levelDb", "level_db"),
        ("preFader", "pre_fader"),
        ("guardFrames", "guard_frames"),
        ("controlId", "control_id"),
        ("packageJson", "package_json"),
        ("rippleTrackIds", "ripple_track_ids"),
        ("workingFormat", "working_format"),
        ("colorManagement", "color_management"),
        ("recordIn", "record_in"),
        ("recordOut", "record_out"),
        ("videoTrackId", "video_track_id"),
        ("audioTrackId", "audio_track_id"),
        ("videoItemId", "video_item_id"),
        ("audioItemId", "audio_item_id"),
        ("syncLockedTrackIds", "sync_locked_track_ids"),
        ("syncLocked", "sync_locked"),
        ("syncLock", "sync_locked"),
        ("lockedTrackIds", "locked_track_ids"),
        ("splitIds", "split_ids"),
        ("splitGroupIds", "split_group_ids"),
        ("linkedGroupId", "linked_group_id"),
        ("linkedItemIds", "linked_item_ids"),
        ("leftItemId", "left_item_id"),
        ("rightItemId", "right_item_id"),
        ("linkedEdits", "linked_edits"),
        ("mediaDurations", "media_durations"),
        ("originIds", "origin_ids"),
        ("breakTransitionIds", "break_transition_ids"),
        ("attachedCaptions", "attached_captions"),
        ("timelineFrames", "timeline_frames"),
        ("rectOrigin", "rect_origin"),
        ("rectSize", "rect_size"),
        ("targetLufs", "target_lufs"),
        ("measuredLufs", "measured_lufs"),
        ("truePeakLimitDbtp", "true_peak_limit_dbtp"),
        ("measuredTruePeakDbtp", "measured_true_peak_dbtp"),
        ("slotId", "slot_id"),
        ("paramId", "param_id"),
        ("animatorId", "animator_id"),
        ("is3d", "is_3d"),
        ("collapseTransformations", "collapse_transformations"),
        ("cameraId", "camera_id"),
        ("lightId", "light_id"),
        ("iblIntensity", "ibl_intensity"),
        ("castsShadows", "casts_shadows"),
        ("receivesShadows", "receives_shadows"),
        ("cameraName", "camera_name"),
        ("trackId", "track_id"),
        ("pointOfInterest", "point_of_interest"),
        ("focalLengthMm", "focal_length_mm"),
        ("filmSizeMm", "film_size_mm"),
        ("zoomPx", "zoom_px"),
        ("spawnTarget", "spawn_target"),
        ("sequenceId", "sequence_id"),
        ("audioMode", "audio_mode"),
        ("syncMethod", "sync_method"),
        ("activeAngle", "active_angle"),
        ("replaceItemIds", "replace_item_ids"),
        ("timelineFrame", "timeline_frame"),
        ("angleIndex", "angle_index"),
        ("rollCutIndex", "roll_cut_index"),
        ("idPrefix", "id_prefix"),
        ("newTracks", "new_tracks"),
        ("freezeDuration", "freeze_duration"),
        ("freezeItemId", "freeze_item_id"),
        ("sourceWidth", "source_width"),
        ("sourceHeight", "source_height"),
        ("rippleMode", "ripple_mode"),
        ("itemIds", "item_ids"),
        ("linkedSelection", "linked_selection"),
        ("tracksJson", "tracks_json"),
        ("pruneOrphans", "prune_orphans"),
        ("itemsJson", "items_json"),
        ("patchesJson", "patches_json"),
        ("repairTransitions", "repair_transitions"),
        ("copyTransitions", "copy_transitions"),
        ("copyKeyframes", "copy_keyframes"),
        ("bezierPoints", "bezier_points"),
        ("compositionJson", "composition_json"),
        ("busAudioEqJson", "bus_audio_eq_json"),
        ("keyframesJson", "keyframes_json"),
        ("effectsJson", "effects_json"),
        ("crossScope", "cross_scope"),
    ];
    FIELD_ALIASES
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
        | InverseOp::RestoreTransition { .. } => {
            timeline::apply_inverse(project, inv, delta_command)
        }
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
        | InverseOp::RestoreUpsertedItems(_)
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
