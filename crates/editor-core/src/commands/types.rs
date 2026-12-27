use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

pub use super::camera_track::{GroundPlaneSpawnKind, GroundPlaneSpawnSpec, SolvedCameraKeyframe};
pub use super::nle_trim::{
    AttachedCaption, EditArgs, EditNewTrack, EditSource, EditSourceKind, FitMode,
    RateStretchRippleMode, RateStretchTarget, RollPair, SplitCut, SplitGroups, TrimEdge,
};
pub use super::scene3d::{Camera3dPatch, CameraDofPatch, Transform3dPatch};
pub use super::scene3d_lights::Light3dPatch;
pub use super::scene3d_settings::{
    ExtrusionMaterialSpec, ExtrusionSettingsSpec, Fog3dPatch, Material3dPatch, MotionBlur3dPatch,
    Scene3dSettingsPatch, Sky3dPatch,
};
pub use super::scene3d_steer::CameraMove;
pub use super::text::{
    AnimatorPropertiesSpec, TextAnimatorSpec, TextPathSpec, TextPathVertexSpec, TextSelectorSpec,
};
pub use super::track::{PointTrackBindTarget, PointTrackSource};
pub use super::transcript::SourceRangeCutTarget;
use super::{
    Command, audio, camera_track, multicam, nle_trim, scene3d, scene3d_lights, scene3d_settings,
    structure, track,
};
use crate::effects::{Effect, Param};
use crate::keyframes::ItemKeyframes;
use crate::project::types::AudioItem;
use crate::project::{
    AdjustmentLayer, Composition, Controller, Layer, LayerStyle, MaskBooleanMode, MaskLayer,
};
use crate::transforms::{CropSettings, TransformProperties};
use crate::transitions::Transition;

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

/// What a track is for, as the timeline shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrackKind {
    Video,
    Audio,
}

impl TrackKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
        }
    }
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
    /// Non-fatal warnings produced while parsing or applying the command (e.g. mapped CSS font weights).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl SessionDelta {
    pub(crate) fn for_command(command: &str, composition_id: Option<String>) -> Self {
        Self {
            revision: 0,
            command: command.to_owned(),
            composition_id,
            changes: Vec::new(),
            affected_item_ids: Vec::new(),
            affected_frame_ranges: Vec::new(),
            transition_breakages: Vec::new(),
            split_origins: Vec::new(),
            warnings: Vec::new(),
        }
    }

    pub(crate) fn with_changes(
        command: &str,
        composition_id: Option<String>,
        changes: Vec<ChangeKind>,
        affected_item_ids: Vec<String>,
    ) -> Self {
        Self {
            changes,
            affected_item_ids,
            ..Self::for_command(command, composition_id)
        }
    }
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
pub(crate) struct CompositionWrapperDimsSnapshot {
    pub scope: Option<String>,
    pub layer_id: String,
    pub width: f64,
    pub height: f64,
    pub transform_width: Option<f64>,
    pub transform_height: Option<f64>,
    pub applied_transform_width: Option<f64>,
    pub applied_transform_height: Option<f64>,
    pub scale_x: f64,
    pub scale_y: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct CompositionWrapperTimingSnapshot {
    pub scope: Option<String>,
    pub item_id: String,
    pub is_audio: bool,
    pub source_start: i64,
    pub source_start_exact: f64,
    pub remainder: Option<crate::timeline::position::Remainder>,
    pub source_fps: Option<f64>,
}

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
        extrusion: Option<Box<crate::project::types::ExtrusionSettings>>,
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
        old_clip: Option<Box<crate::timeline::video::VideoClip>>,
        old_audio_speed: Option<f64>,
        old_embedded_audio_source_start: Option<f64>,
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
        deleted_extrusion: Option<Box<crate::project::types::ExtrusionSettings>>,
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
    RestoreFit {
        composition_id: Option<String>,
        item_id: String,
        old_fit: Option<crate::project::MediaFit>,
    },
    RestoreGuide {
        composition_id: Option<String>,
        item_id: String,
        old_guide: bool,
    },
    RestoreItemEnabled {
        composition_id: Option<String>,
        item_id: String,
        old_enabled: bool,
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
        old_animations: BTreeMap<String, ItemKeyframes>,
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
        wrappers: Vec<CompositionWrapperDimsSnapshot>,
        old_comp: Option<Box<Composition>>,
        timing_wrappers: Vec<CompositionWrapperTimingSnapshot>,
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
    RestoreItems(Box<structure::ItemsUndo>),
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
    RestoreMarkers {
        composition_id: Option<String>,
        markers: Vec<crate::project::TimelineMarker>,
    },
    RestoreUiMeta {
        composition_id: Option<String>,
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
    RestoreScene3dSettings(Box<scene3d_settings::Scene3dSettingsUndo>),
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
pub(crate) struct CompStackSnapshot {
    pub id: String,
    pub undo: Vec<std::sync::Arc<InversePair>>,
    pub redo: Vec<std::sync::Arc<InversePair>>,
    pub scope_rev: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct RedoWrapperSnapshot {
    pub scope: Option<String>,
    pub item_id: String,
    pub is_audio: bool,
    pub from: i64,
    pub duration_in_frames: i64,
    pub source_start: i64,
    pub source_start_exact: f64,
    pub remainder: Option<crate::timeline::position::Remainder>,
    pub source_fps: Option<f64>,
    pub speed: f64,
    pub source_duration: Option<f64>,
    pub keyframes: Option<ItemKeyframes>,
}

#[derive(Clone, Debug)]
pub(crate) struct RedoCompositionSnapshot {
    pub id: String,
    pub comp: Composition,
    pub ui_meta: crate::ui_meta::CompositionUiMetaSnapshot,
    pub extension_overlays: crate::ui_meta::ExtensionOverlayMap,
    pub wrappers: Vec<RedoWrapperSnapshot>,
    pub was_removed: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RedoCompositionState {
    pub compositions: Vec<RedoCompositionSnapshot>,
    pub shadow_removals: crate::project::io::ShadowRemovalDiff,
    pub comp_stacks: Vec<CompStackSnapshot>,
    pub restored_own_scope_rev: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct InversePair {
    pub undo: InverseOp,
    pub cmd_replay: Command,
    pub delta: SessionDelta,
    pub old_shadow_removals: crate::project::io::ShadowRemovalDiff,
    pub old_ui_meta: Option<Box<crate::ui_meta::UiMetaDiff>>,
    pub stashed_comp_stacks: Vec<CompStackSnapshot>,
    pub preserved_comp_states: Vec<(String, usize, u64)>,
    pub redo_state: Option<Box<RedoCompositionState>>,
    pub applied_revision: u64,
    pub scope_prev_revs: Vec<(Option<String>, u64)>,
}
