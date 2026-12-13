use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::project::Project;
use editor_types::property::PropertyId;

pub use catalog::{COMMAND_CATALOG, CommandMeta};
pub use dispatch::apply_compat_json_patch_preview;
pub(crate) use dispatch::{apply_inverse, execute};
pub use io::normalize_command_json;
pub use types::{
    ChangeKind, CommandPropertyValue, CropPatch, DuplicateItemSpec, EffectParamValue,
    MotionBlurPatch, MoveItemTarget, NewLayerKind, NewLayerSpec, NewTransitionSpec, SessionDelta,
    SessionError, TransformPatch, TransitionBreakage, TransitionBreakageReason,
    TransitionPropertySpec,
};
pub(crate) use types::{InverseOp, InversePair, RemovedItemSnapshot, TrackSnapshot};

pub mod audio;
pub mod camera_track;
mod catalog;
pub mod composition;
mod dispatch;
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
mod types;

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

fn default_camera_solve_timeline_frames() -> bool {
    true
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

fn default_true() -> bool {
    true
}

/// A field that may be absent (`None`), `null` (`Some(None)`) or a value.
fn double_option_of<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}
