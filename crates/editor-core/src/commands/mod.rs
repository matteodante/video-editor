use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use catalog::{COMMAND_CATALOG, CommandMeta};
pub use dispatch::apply_compat_json_patch_preview;
pub(crate) use dispatch::{
    apply_inverse, execute, execute_with_lookups, validate_timeline_invariants,
};
use io::double_option_of;
pub use io::normalize_command_json;
pub(in crate::commands) use meta::{check_floats_finite, default_true, invalid, not_found};
pub(crate) use meta::{parse_property_id, timeline_mut};
pub use types::{
    ChangeKind, CommandPropertyValue, CropPatch, DuplicateItemSpec, EffectParamValue,
    MotionBlurPatch, MoveItemTarget, NewLayerKind, NewLayerSpec, NewTransitionSpec, SessionDelta,
    SessionError, TrackKind, TransformPatch, TransitionBreakage, TransitionBreakageReason,
    TransitionPropertySpec,
};
pub(crate) use types::{InverseOp, InversePair, RemovedItemSnapshot, TrackSnapshot};

pub mod audio;
pub mod camera_track;
mod catalog;
pub mod composition;
pub(crate) mod composition_fps;
pub(crate) mod dispatch;
pub mod effects;
mod io;
pub mod keyframes;
mod meta;
pub mod multicam;
pub mod nle_trim;
pub mod scene3d;
mod scene3d_camera;
pub mod scene3d_lights;
mod scene3d_lights_keyed;
pub mod scene3d_settings;
mod scene3d_steer;
pub mod structure;
pub mod templates;
pub mod text;
pub mod timeline;
pub mod track;
pub mod transcript;
pub(crate) mod types;

pub use camera_track::{GroundPlaneSpawnKind, GroundPlaneSpawnSpec, SolvedCameraKeyframe};
pub use nle_trim::{
    AttachedCaption, EditArgs, EditNewTrack, EditSource, EditSourceKind, FitMode,
    RateStretchRippleMode, RateStretchTarget, RollPair, SplitCut, SplitGroups, TrimEdge,
};
pub use scene3d::{Camera3dPatch, CameraDofPatch, Transform3dPatch};
pub use scene3d_lights::Light3dPatch;
pub use scene3d_settings::{
    ExtrusionMaterialSpec, ExtrusionSettingsSpec, Fog3dPatch, Material3dPatch, MotionBlur3dPatch,
    Scene3dSettingsPatch, Sky3dPatch,
};
pub use scene3d_steer::CameraMove;
pub use text::{
    AnimatorPropertiesSpec, TextAnimatorSpec, TextPathSpec, TextPathVertexSpec, TextSelectorSpec,
};
pub use track::{PointTrackBindTarget, PointTrackSource};
pub use transcript::SourceRangeCutTarget;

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
        /// The track shows as a video track when this is absent.
        #[serde(default)]
        kind: Option<TrackKind>,
        #[serde(default)]
        name: Option<String>,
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
    SetFit {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        #[serde(default)]
        fit: Option<crate::project::MediaFit>,
    },
    SetGuide {
        composition_id: Option<String>,
        item_id: String,
        is_guide: bool,
    },
    SetItemEnabled {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        enabled: bool,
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
    InsertItems {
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
    SetMarkers {
        #[serde(default)]
        composition_id: Option<String>,
        markers: Vec<crate::project::TimelineMarker>,
    },
    SetTimelineInOut {
        #[serde(default)]
        composition_id: Option<String>,
        #[serde(default)]
        in_point: Option<i64>,
        #[serde(default)]
        out_point: Option<i64>,
        #[serde(default)]
        auto_mark: Option<String>,
    },
    SetUiMeta {
        #[serde(default)]
        composition_id: Option<String>,
        #[serde(default)]
        tracks_json: Option<String>,
        #[serde(default)]
        items_json: Option<String>,
        #[serde(default)]
        composition_json: Option<String>,
        #[serde(default)]
        separated_vector_properties_json: Option<String>,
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
            deserialize_with = "double_option_of",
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
    InsertEdit(Box<EditArgs>),
    OverwriteEdit(Box<EditArgs>),
    /// Set `linked_selection` to false for a solo ripple, roll, slip or slide.
    RippleTrim {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        edge: TrimEdge,
        delta: i64,
        #[serde(default)]
        linked_item_ids: Vec<String>,
        #[serde(default = "default_true")]
        linked_selection: bool,
        #[serde(default)]
        sync_locked_track_ids: Vec<String>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
        #[serde(default)]
        split_ids: BTreeMap<String, String>,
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
        #[serde(default = "default_true")]
        linked_selection: bool,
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
        #[serde(default = "default_true")]
        linked_selection: bool,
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
        #[serde(default = "default_true")]
        linked_selection: bool,
        #[serde(default)]
        locked_track_ids: Vec<String>,
        #[serde(default)]
        media_durations: BTreeMap<String, f64>,
        /// Optional overrides of stored `originId` values for through-edit continuity.
        #[serde(default)]
        origin_ids: BTreeMap<String, String>,
    },
    SplitItems {
        #[serde(default)]
        composition_id: Option<String>,
        cuts: Vec<SplitCut>,
        #[serde(default)]
        locked_track_ids: Vec<String>,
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
    SteerCamera {
        #[serde(default)]
        composition_id: Option<String>,
        camera_id: String,
        frame: i64,
        #[serde(rename = "move")]
        camera_move: Box<scene3d_steer::CameraMove>,
        /// Properties that get a key at `frame` even when they have none yet.
        #[serde(default)]
        keyed: Vec<String>,
    },
    AddNull3d {
        #[serde(default)]
        composition_id: Option<String>,
        id: String,
        #[serde(default)]
        name: Option<String>,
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
    RemoveCamera {
        #[serde(default)]
        composition_id: Option<String>,
        camera_id: String,
    },
    UpdateLight3d {
        #[serde(default)]
        composition_id: Option<String>,
        light_id: String,
        patch: Box<scene3d_lights::Light3dPatch>,
        #[serde(default)]
        frame: Option<i64>,
        #[serde(default)]
        keyed: Vec<String>,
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
        extrusion: Option<Box<scene3d_settings::ExtrusionSettingsSpec>>,
    },
    SetScene3dSettings {
        #[serde(default)]
        composition_id: Option<String>,
        patch: Box<scene3d_settings::Scene3dSettingsPatch>,
    },
    SetMaterial3d {
        #[serde(default)]
        composition_id: Option<String>,
        item_id: String,
        #[serde(default)]
        material: Option<Box<scene3d_settings::Material3dPatch>>,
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
        #[serde(default = "default_true")]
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
