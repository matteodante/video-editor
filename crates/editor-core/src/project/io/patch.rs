use super::super::{
    ProjectError, refuse,
    types::{
        AdjustmentLayer, AudioItem, Composition, Content, Controller, EmbeddedAudio, Layer,
        MaskLayer, Project, Timeline, Track,
    },
};
use super::read::read_document;
use super::write::project_to_value;
use crate::audio::mixer::Routing;
use crate::keyframes::ItemKeyframes;
use crate::template::ControlValue;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Metadata keys only the engine changes (through `setProjectMetadata`) and writes only when they are not the
/// default: a document patch keeps the engine's copy, and a key's absence is a value.
const ENGINE_METADATA_KEYS: &[&str] = &["workingFormat", "colorManagement"];

/// Fields the engine owns on tracks and items (mixer routing, channel maps, template control overrides); a prior
/// document's copy never overrides the engine's (an absent key means "default", so merging an old value back would
/// undo a reset).
const ENGINE_TRACK_KEYS: &[&str] = &[
    "pan",
    "outputBusId",
    "sends",
    "automation",
    "dsp",
    "plugins",
    "locked",
    "syncLock",
    "audioEq",
];

/// Returns whether `key` is an engine-serialized optional field for `out_obj`'s exact item kind.
/// An absent engine key means "cleared/default", so merging a prior file or stale editor overlay
/// must never resurrect it, while UI-only keys (e.g. `sourceDuration`/`sourceEnd` on audio or
/// composition items, `label`, `src`, `thumbnailUrl`, `waveformData`) stay preserved.
fn is_engine_owned_item_key(out_obj: &Map<String, Value>, key: &str) -> bool {
    let kind = out_obj.get("type").and_then(Value::as_str);
    let is_mask =
        kind == Some("shape") && out_obj.get("isMask").and_then(Value::as_bool) == Some(true);

    if is_mask {
        return matches!(
            key,
            "isMask"
                | "maskType"
                | "maskMode"
                | "maskExpansion"
                | "maskInvert"
                | "maskOpacity"
                | "maskFeather"
                | "direction"
                | "points"
                | "innerRadius"
                | "pathVertices"
                | "transform"
                | "transformParent"
                | "motionLayers"
                | "motionModifiers"
        );
    }

    match kind {
        Some("controller") => matches!(
            key,
            "transform" | "transformParent" | "motionLayers" | "motionModifiers"
        ),
        Some("adjustment") => matches!(key, "effects" | "metadata"),
        Some("audio") => {
            key.starts_with("audioEq")
                || matches!(
                    key,
                    "audioChannelMap"
                        | "compositionId"
                        | "metadata"
                        | "sourceStart"
                        | "sourceFps"
                        | "trimStart"
                        | "speed"
                        | "isReversed"
                        | "audioFadeIn"
                        | "audioFadeOut"
                        | "audioFadeInCurve"
                        | "audioFadeOutCurve"
                        | "audioFadeInCurveX"
                        | "audioFadeOutCurveX"
                        | "audioPitchSemitones"
                        | "audioPitchCents"
                        | "audioDucking"
                )
        }
        Some(
            layer_kind @ ("video" | "image" | "composition" | "text" | "lottie" | "shape"
            | "subtitle" | "null" | "gltf"),
        ) => {
            if matches!(
                key,
                "extrusion"
                    | "sourceWidth"
                    | "sourceHeight"
                    | "transform"
                    | "transform3d"
                    | "collapseTransformations"
                    | "crop"
                    | "blendMode"
                    | "effects"
                    | "layerStyles"
                    | "isGuide"
                    | "autoOrient"
                    | "timeRemap"
                    | "transformParent"
                    | "motionLayers"
                    | "motionModifiers"
                    | "cornerPin"
                    | "fadeIn"
                    | "fadeOut"
                    | "metadata"
                    | "trackMatte"
            ) {
                return true;
            }
            match layer_kind {
                "video" => {
                    key.starts_with("audioEq")
                        || matches!(
                            key,
                            "audioChannelMap"
                                | "sourceStart"
                                | "sourceEnd"
                                | "sourceFps"
                                | "sourceDuration"
                                | "trimStart"
                                | "trimEnd"
                                | "offset"
                                | "speed"
                                | "speedCurve"
                                | "sourceFrameOffset"
                                | "isReversed"
                                | "embeddedAudioMuted"
                                | "audioFadeIn"
                                | "audioFadeOut"
                                | "audioFadeInCurve"
                                | "audioFadeOutCurve"
                                | "audioFadeInCurveX"
                                | "audioFadeOutCurveX"
                                | "audioPitchSemitones"
                                | "audioPitchCents"
                                | "audioDucking"
                                | "inputColor"
                                | "look"
                                | "stabilization"
                                | "motionBlur"
                        )
                }
                "image" => key == "speed",
                "composition" => matches!(
                    key,
                    "compositionControlOverrides"
                        | "sourceStart"
                        | "sourceFps"
                        | "trimStart"
                        | "offset"
                        | "speed"
                ),
                "lottie" => matches!(key, "segmentStart" | "segmentEnd"),
                "text" => matches!(
                    key,
                    "textSpans"
                        | "textMotion"
                        | "textAnimators"
                        | "textPath"
                        | "textRole"
                        | "captionSource"
                        | "textStylePresetId"
                        | "backgroundColor"
                        | "stroke"
                        | "textShadow"
                ),
                "subtitle" => matches!(
                    key,
                    "backgroundColor" | "stroke" | "textShadow" | "source" | "sourceLabel"
                ),
                "shape" => matches!(
                    key,
                    "isMask"
                        | "maskType"
                        | "maskMode"
                        | "maskExpansion"
                        | "maskInvert"
                        | "maskOpacity"
                        | "maskFeather"
                        | "fillColor"
                        | "fillType"
                        | "gradientStartColor"
                        | "gradientEndColor"
                        | "gradientAngle"
                        | "strokeColor"
                        | "direction"
                        | "points"
                        | "innerRadius"
                        | "pathVertices"
                ),
                "gltf" => matches!(
                    key,
                    "metallicOverride" | "roughnessOverride" | "baseColorTint"
                ),
                _ => false,
            }
        }
        _ => matches!(
            key,
            "audioChannelMap" | "compositionControlOverrides" | "extrusion"
        ),
    }
}

pub fn apply_compat_json_patch(
    project: &Project,
    base_json: Option<&str>,
    patch_json: &str,
) -> Result<(Project, String), ProjectError> {
    let mut root: Value = match base_json {
        Some(raw) => serde_json::from_str(raw).map_err(|e| refuse(format!("not JSON: {e}")))?,
        None => project_to_value(project),
    };
    let patch: Value = serde_json::from_str(patch_json)
        .map_err(|e| refuse(format!("a patch that is not JSON: {e}")))?;
    let ops = patch["ops"]
        .as_array()
        .ok_or_else(|| refuse("a patch without `ops`"))?;
    for op in ops {
        apply_json_op(&mut root, op)?;
    }
    let mut next = read_document(&root, None)?;
    keep_engine_owned(project, &mut next);
    next.warn_routing();
    let mut next_val = project_to_value(&next);
    merge_non_engine_metadata(&mut next_val, &root);
    let next_json = serde_json::to_string(&next_val)
        .map_err(|e| refuse(format!("serialize patch result: {e}")))?;
    Ok((next, next_json))
}

/// The parts of the project a JSON patch writes, read before it is applied so the session can keep them for undo.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct PatchTargets {
    pub(crate) metadata: bool,
    pub(crate) master_bus_db: bool,
    pub(crate) bus_audio_eq: bool,
    pub(crate) root_timeline: bool,
    pub(crate) compositions: std::collections::BTreeSet<String>,
}

/// Which parts of the project `patch_json` writes. Only its JSON syntax is checked here: [`apply_compat_json_patch`]
/// refuses the ops it cannot apply.
pub(crate) fn patch_targets(patch_json: &str) -> Result<PatchTargets, String> {
    let parsed: Value =
        serde_json::from_str(patch_json).map_err(|e| format!("invalid patch JSON: {e}"))?;
    let mut targets = PatchTargets::default();
    if let Some(ops) = parsed.get("ops").and_then(Value::as_array) {
        for op in ops {
            let kind = op.get("op").and_then(Value::as_str);
            if kind == Some("set") {
                match op.get("key").and_then(Value::as_str) {
                    Some("metadata") => targets.metadata = true,
                    Some("masterBusDb") => targets.master_bus_db = true,
                    Some("busAudioEq") => targets.bus_audio_eq = true,
                    _ => targets.root_timeline = true,
                }
            } else if let Some(cid) = op.get("composition").and_then(Value::as_str) {
                targets.compositions.insert(cid.to_owned());
            } else if op.get("in").and_then(Value::as_str) == Some("compositions") {
                if let Some(cid) = op
                    .get("id")
                    .or_else(|| op.get("value").and_then(|v| v.get("id")))
                    .and_then(Value::as_str)
                {
                    targets.compositions.insert(cid.to_owned());
                }
            } else {
                targets.root_timeline = true;
            }
        }
    }
    Ok(targets)
}

fn apply_json_op(root: &mut Value, op: &Value) -> Result<(), ProjectError> {
    let kind = op["op"]
        .as_str()
        .ok_or_else(|| refuse("an operation without `op`"))?;
    if kind == "set" {
        let key = op["key"]
            .as_str()
            .ok_or_else(|| refuse("a `set` without `key`"))?;
        let value = op
            .get("value")
            .cloned()
            .ok_or_else(|| refuse("a `set` without `value`"))?;
        let slot = match key {
            "metadata" => &mut root["metadata"],
            "tracks" => &mut root["timeline"]["tracks"],
            "masterBusDb" => &mut root["timeline"]["masterBusDb"],
            "busAudioEq" => &mut root["timeline"]["busAudioEq"],
            "audioBuses" => {
                return Err(refuse(
                    "a `set` of `audioBuses`: buses change only through the mixer commands (addAudioBus, \
                     removeAudioBus, updateMixerStrip, setAudioSend)",
                ));
            }
            other => {
                return Err(refuse(format!(
                    "a `set` of `{other}`: only metadata, tracks, masterBusDb, and busAudioEq are set whole"
                )));
            }
        };
        *slot = value;
        return Ok(());
    }
    let collection = op["in"]
        .as_str()
        .ok_or_else(|| refuse(format!("a `{kind}` without `in`")))?;
    if !matches!(
        collection,
        "items" | "tracks" | "transitions" | "keyframes" | "compositions"
    ) {
        return Err(refuse(format!(
            "the collection `{collection}` is not one a patch names"
        )));
    }
    let composition = op.get("composition").and_then(Value::as_str);
    if composition.is_some() && !matches!(collection, "items" | "keyframes" | "transitions") {
        return Err(refuse(format!(
            "a sub-composition has no `{collection}` a patch names"
        )));
    }
    let list_val = match composition {
        None => &mut root["timeline"][collection],
        Some(comp_id) => {
            let comps = root["timeline"]["compositions"]
                .as_array_mut()
                .ok_or_else(|| refuse("the project has no compositions list"))?;
            let comp = comps
                .iter_mut()
                .find(|c| c["id"] == comp_id)
                .ok_or_else(|| refuse(format!("the composition `{comp_id}` is not there")))?;
            &mut comp[collection]
        }
    };
    let list = list_val
        .as_array_mut()
        .ok_or_else(|| refuse(format!("`{collection}` is not a list")))?;
    let key = if collection == "keyframes" {
        "itemId"
    } else {
        "id"
    };
    match kind {
        "upsert" => {
            let value = op
                .get("value")
                .cloned()
                .ok_or_else(|| refuse("an `upsert` without `value`"))?;
            let id = value[key]
                .as_str()
                .ok_or_else(|| refuse(format!("an `upsert` into `{collection}` without `{key}`")))?
                .to_owned();
            if let Some(pos) = list.iter().position(|r| r[key] == id.as_str()) {
                list[pos] = value;
            } else {
                list.push(value);
            }
            Ok(())
        }
        "remove" => {
            let id = op["id"]
                .as_str()
                .ok_or_else(|| refuse("a `remove` without `id`"))?;
            list.retain(|r| r[key] != id);
            Ok(())
        }
        other => Err(refuse(format!("the operation `{other}`"))),
    }
}

/// What only the engine's commands change stays the engine's through a document patch, so a document that is missing
/// it or holds an older copy cannot undo them: the working format and colour management (`setProjectMetadata`), on
/// each composition both projects have its promoted template controls (`setCompositionControls`), and on the root
/// timeline and each existing composition the buses, each track's routing (pan, output bus, sends, automation), each
/// clip's channel map (the mixer commands), each composition layer's template control overrides
/// (`setCompositionControlOverride`), and each item's Expression Controls (`setExpressionControl`), for the tracks
/// and items both have. A composition added or renamed by the patch cannot inject engine-owned buses, track routing,
/// template controls, overrides, channel maps, or Expression Controls. Every struct here is destructured
/// exhaustively so adding a field forces an explicit decision on whether it is engine-owned or patch-owned.
fn keep_engine_owned(old: &Project, next: &mut Project) {
    let Project {
        width: _,
        height: _,
        fps: _,
        master_bus_db: _,
        bus_audio_eq: _,
        background: _,
        working_format,
        color_management,
        timeline,
        compositions,
        media: _,
        warnings: _,
    } = next;
    *working_format = old.working_format;
    color_management.clone_from(&old.color_management);
    keep_engine_owned_timeline(Some(&old.timeline), timeline);
    for (id, composition) in compositions {
        keep_engine_owned_composition(old.compositions.get(id), composition);
    }
}

pub(crate) fn keep_engine_owned_composition(old: Option<&Composition>, next: &mut Composition) {
    let Composition {
        timeline,
        fps: _,
        duration_in_frames: _,
        width: _,
        height: _,
        background: _,
        bus_audio_eq: _,
        controls,
    } = next;
    match old {
        Some(prev) => {
            controls.clone_from(&prev.controls);
            keep_engine_owned_timeline(Some(&prev.timeline), timeline);
        }
        None => {
            controls.clear();
            keep_engine_owned_timeline(None, timeline);
        }
    }
}

fn keep_engine_owned_timeline(old: Option<&Timeline>, next: &mut Timeline) {
    let Timeline {
        tracks,
        layers,
        masks,
        controllers,
        keyframes,
        transitions: _,
        windows: _,
        adjustments,
        audio,
        last_end: _,
        audio_buses,
        cameras,
        lights,
        extrusions,
    } = next;
    let strip_new = old.is_none();
    match old {
        Some(prev) => {
            audio_buses.clone_from(&prev.audio_buses);
            cameras.clone_from(&prev.cameras);
            lights.clone_from(&prev.lights);
            let live_ids: HashSet<&str> = layers.iter().map(|l| l.id.as_str()).collect();
            extrusions.clear();
            for (id, ext) in &prev.extrusions {
                if live_ids.contains(id.as_str()) {
                    extrusions.insert(id.clone(), *ext);
                }
            }
        }
        None => {
            audio_buses.clear();
            cameras.clear();
            lights.clear();
            extrusions.clear();
        }
    }

    let old_tracks: HashMap<&str, &Track> = old
        .map(|t| t.tracks.iter().map(|tr| (tr.id.as_str(), tr)).collect())
        .unwrap_or_default();
    for track in tracks {
        keep_engine_owned_track(old_tracks.get(track.id.as_str()).copied(), track, strip_new);
    }

    let old_maps: HashMap<&str, &Option<Vec<u16>>> = old
        .map(|t| {
            t.audio
                .iter()
                .map(|a| (a.id.as_str(), &a.channel_map))
                .chain(t.layers.iter().filter_map(|l| match &l.content {
                    Content::Video { embedded_audio, .. } => {
                        Some((l.id.as_str(), &embedded_audio.channel_map))
                    }
                    _ => None,
                }))
                .collect()
        })
        .unwrap_or_default();
    let old_overrides: HashMap<&str, &BTreeMap<String, ControlValue>> = old
        .map(|t| {
            t.layers
                .iter()
                .map(|l| (l.id.as_str(), &l.control_overrides))
                .collect()
        })
        .unwrap_or_default();

    for clip in audio.iter_mut() {
        keep_engine_owned_audio(old_maps.get(clip.id.as_str()).copied(), clip, strip_new);
    }
    for layer in layers.iter_mut() {
        keep_engine_owned_layer(
            old_maps.get(layer.id.as_str()).copied(),
            old_overrides.get(layer.id.as_str()).copied(),
            layer,
            strip_new,
        );
    }
    for mask in masks.iter_mut() {
        keep_engine_owned_mask(mask);
    }
    for controller in controllers.iter_mut() {
        keep_engine_owned_controller(controller);
    }
    for adjustment in adjustments.iter_mut() {
        keep_engine_owned_adjustment(adjustment);
    }

    match old {
        Some(prev) => {
            let item_ids = |t: &Timeline| -> Vec<String> {
                t.layers
                    .iter()
                    .map(|l| &l.id)
                    .chain(t.audio.iter().map(|a| &a.id))
                    .chain(t.masks.iter().map(|m| &m.id))
                    .chain(t.controllers.iter().map(|c| &c.id))
                    .chain(t.adjustments.iter().map(|a| &a.id))
                    .chain(t.cameras.iter().map(|c| &c.id))
                    .chain(t.lights.iter().map(|l| &l.id))
                    .cloned()
                    .collect()
            };
            let before: HashSet<String> = item_ids(prev).into_iter().collect();
            let next_ids: Vec<String> = layers
                .iter()
                .map(|l| &l.id)
                .chain(audio.iter().map(|a| &a.id))
                .chain(masks.iter().map(|m| &m.id))
                .chain(controllers.iter().map(|c| &c.id))
                .chain(adjustments.iter().map(|a| &a.id))
                .chain(cameras.iter().map(|c| &c.id))
                .chain(lights.iter().map(|l| &l.id))
                .cloned()
                .collect();
            for id in next_ids.into_iter().filter(|id| before.contains(id)) {
                let prev_controls = prev
                    .keyframes
                    .get(&id)
                    .map(|k| k.controls.clone())
                    .unwrap_or_default();
                match keyframes.get_mut(&id) {
                    Some(k) => keep_engine_owned_keyframes(Some(&prev_controls), k, false),
                    None if !prev_controls.is_empty() => {
                        keyframes.insert(
                            id,
                            ItemKeyframes {
                                lanes: Vec::new(),
                                links: Vec::new(),
                                expressions: Vec::new(),
                                controls: prev_controls,
                            },
                        );
                    }
                    None => {}
                }
            }
        }
        None => {
            for k in keyframes.values_mut() {
                keep_engine_owned_keyframes(None, k, true);
            }
        }
    }
}

pub(crate) fn keep_engine_owned_track(old: Option<&Track>, next: &mut Track, strip_new: bool) {
    let Track {
        id: _,
        order: _,
        visible: _,
        solo: _,
        muted: _,
        volume: _,
        locked: _,
        sync_locked: _,
        routing,
        audio_eq: _,
    } = next;
    match old {
        Some(prev) => routing.clone_from(&prev.routing),
        None if strip_new => *routing = Routing::default(),
        None => {}
    }
}

pub(crate) fn keep_engine_owned_item_against_timeline(
    tl: &Timeline,
    item: &mut super::super::types::Item,
) {
    match item {
        super::super::types::Item::Image(layer) => {
            if let Some(prev) = tl.layers.iter().find(|l| l.id == layer.id) {
                let prev_map = match &prev.content {
                    Content::Video { embedded_audio, .. } => Some(&embedded_audio.channel_map),
                    _ => None,
                };
                keep_engine_owned_layer(prev_map, Some(&prev.control_overrides), layer, false);
            } else {
                keep_engine_owned_layer(None, None, layer, false);
            }
        }
        super::super::types::Item::Audio(clip) => {
            let prev_map = tl
                .audio
                .iter()
                .find(|a| a.id == clip.id)
                .map(|a| &a.channel_map);
            keep_engine_owned_audio(prev_map, clip, false);
        }
        super::super::types::Item::Mask(mask) => keep_engine_owned_mask(mask),
        super::super::types::Item::Controller(ctrl) => keep_engine_owned_controller(ctrl),
        super::super::types::Item::Adjustment(adj) => keep_engine_owned_adjustment(adj),
    }
}

fn keep_engine_owned_layer(
    old_channel_map: Option<&Option<Vec<u16>>>,
    old_overrides: Option<&BTreeMap<String, ControlValue>>,
    next: &mut Layer,
    strip_new: bool,
) {
    let Layer {
        id: _,
        track_id: _,
        from: _,
        duration_in_frames: _,
        content,
        source_size: _,
        transform: _,
        transform_3d: _,
        collapse_transformations: _,
        crop: _,
        blend_mode: _,
        effects: _,
        layer_styles: _,
        is_guide: _,
        auto_orient: _,
        time_remap: _,
        parent: _,
        motion_layers: _,
        motion_modifiers: _,
        pin: _,
        live: _,
        live_effects: _,
        fade_in_seconds: _,
        fade_out_seconds: _,
        metadata: _,
        track_matte: _,
        control_overrides,
        linked_group_id: _,
        origin_id: _,
    } = next;
    match old_overrides {
        Some(prev) => {
            if matches!(content, Content::Composition { .. }) {
                control_overrides.clone_from(prev);
            } else {
                control_overrides.clear();
            }
        }
        None if strip_new => control_overrides.clear(),
        None => {}
    }
    match content {
        Content::Video {
            media_id: _,
            clip: _,
            speaks: _,
            embedded_audio,
            input_color: _,
            look: _,
            stabilization: _,
            motion_blur: _,
            shadow_pieces: _,
            shadow_ranges: _,
        } => {
            let EmbeddedAudio {
                muted: _,
                has_src: _,
                volume: _,
                fade_in: _,
                fade_out: _,
                speed: _,
                is_reversed: _,
                pitch_semitones: _,
                pitch_cents: _,
                source_start_exact: _,
                source_fps: _,
                eq: _,
                ducking: _,
                channel_map,
            } = embedded_audio.as_mut();
            match old_channel_map {
                Some(prev) => channel_map.clone_from(prev),
                None if strip_new => *channel_map = None,
                None => {}
            }
        }
        Content::Image {
            media_id: _,
            speed: _,
        }
        | Content::Composition {
            id: _,
            width: _,
            height: _,
            source_start: _,
            speed: _,
            source_fps: _,
        }
        | Content::Text(_)
        | Content::Lottie {
            media_id: _,
            timing: _,
        }
        | Content::Shape(_)
        | Content::Subtitle(_)
        | Content::GltfModel(_)
        | Content::Null => {}
    }
}

fn keep_engine_owned_audio(
    old_channel_map: Option<&Option<Vec<u16>>>,
    next: &mut AudioItem,
    strip_new: bool,
) {
    let AudioItem {
        id: _,
        track_id: _,
        media_id: _,
        composition_id: _,
        from: _,
        duration_in_frames: _,
        source_start: _,
        source_start_exact: _,
        source_fps: _,
        volume: _,
        fade_in: _,
        fade_out: _,
        speed: _,
        is_reversed: _,
        pitch_semitones: _,
        pitch_cents: _,
        eq: _,
        ducking: _,
        metadata: _,
        channel_map,
        linked_group_id: _,
        origin_id: _,
    } = next;
    match old_channel_map {
        Some(prev) => channel_map.clone_from(prev),
        None if strip_new => *channel_map = None,
        None => {}
    }
}

fn keep_engine_owned_mask(next: &mut MaskLayer) {
    let MaskLayer {
        id: _,
        track_id: _,
        from: _,
        duration_in_frames: _,
        shape: _,
        transform: _,
        clip: _,
        boolean_mode: _,
        expansion: _,
        invert: _,
        opacity: _,
        feather: _,
        corner_radius: _,
        aspect_locked: _,
        parent: _,
        motion_layers: _,
        motion_modifiers: _,
        live: _,
        live_path_vertices: _,
    } = next;
}

fn keep_engine_owned_controller(next: &mut Controller) {
    let Controller {
        id: _,
        track_id: _,
        from: _,
        duration_in_frames: _,
        transform: _,
        parent: _,
        motion_layers: _,
        motion_modifiers: _,
        live: _,
    } = next;
}

fn keep_engine_owned_adjustment(next: &mut AdjustmentLayer) {
    let AdjustmentLayer {
        id: _,
        track_id: _,
        from: _,
        duration_in_frames: _,
        effects: _,
        live_effects: _,
        metadata: _,
    } = next;
}

fn keep_engine_owned_keyframes(
    old_controls: Option<&[crate::graph::Control]>,
    next: &mut ItemKeyframes,
    strip_new: bool,
) {
    let ItemKeyframes {
        lanes: _,
        links: _,
        expressions: _,
        controls,
    } = next;
    match old_controls {
        Some(prev) => {
            controls.clear();
            controls.extend_from_slice(prev);
        }
        None if strip_new => controls.clear(),
        None => {}
    }
}

/// Merge non-engine UI metadata from `prior` into an engine-serialized `2.1` project JSON value.
///
/// Engine-owned sections (`schemaVersion`, `metadata` core dimensions, `media`, `revision`, and
/// canonical track/item/transition/keyframe/composition geometry) remain authoritative on `out`,
/// while desktop UI fields (`id`, `name`, `description`, `createdAt`, `updatedAt`, `duration`,
/// `thumbnailId`, `markers`, `zoomLevel`, track heights/names/kinds, item labels, composition
/// display metadata) are preserved losslessly.
pub fn merge_non_engine_metadata(out: &mut Value, prior: &Value) {
    merge_metadata_with_mode(out, prior, false);
}

/// Overlay non-engine desktop UI metadata onto an engine-serialized `2.1` project JSON value.
///
/// Unlike [`merge_non_engine_metadata`], this updates UI-owned fields (project name, description,
/// thumbnail, markers, in/out points, viewport scroll/zoom, track names/heights/locks, item labels,
/// and composition display metadata) while still never overwriting engine-owned schema, timing,
/// transform, effect, or media sections.
pub fn merge_non_engine_metadata_overlay(out: &mut Value, overlay: &Value) {
    merge_metadata_with_mode(out, overlay, true);
}

/// The `revision` the project document `json` records, if it is JSON and records one.
pub fn document_revision(json: &str) -> Option<u64> {
    serde_json::from_str::<Value>(json)
        .ok()?
        .get("revision")
        .and_then(Value::as_u64)
}

/// The project file a save writes: the engine's document `engine_json` with the non-engine metadata of the file it
/// replaces (`prior`, skipped when it is not JSON) merged in, then the editor's own document (`editor`) overlaid,
/// stamped with `revision`, pretty-printed and ending in a newline.
pub fn saved_project_json(
    engine_json: &str,
    prior: Option<&str>,
    editor: Option<&str>,
    revision: u64,
) -> Result<String, String> {
    let mut out: Value =
        serde_json::from_str(engine_json).map_err(|e| format!("parse session json: {e}"))?;
    if let Some(prior) = prior.and_then(|text| serde_json::from_str::<Value>(text).ok()) {
        merge_non_engine_metadata(&mut out, &prior);
    }
    if let Some(editor) = editor {
        let editor: Value =
            serde_json::from_str(editor).map_err(|e| format!("parse ui metadata json: {e}"))?;
        merge_non_engine_metadata_overlay(&mut out, &editor);
    }
    if let Some(obj) = out.as_object_mut() {
        obj.insert("revision".into(), json!(revision));
    }
    let mut formatted =
        serde_json::to_string_pretty(&out).map_err(|e| format!("format project json: {e}"))?;
    formatted.push('\n');
    Ok(formatted)
}

fn merge_metadata_with_mode(out: &mut Value, prior: &Value, overwrite_ui: bool) {
    let (Some(out_obj), Some(prior_obj)) = (out.as_object_mut(), prior.as_object()) else {
        return;
    };

    for (key, val) in prior_obj {
        if matches!(
            key.as_str(),
            "schemaVersion" | "metadata" | "media" | "timeline" | "revision"
        ) {
            continue;
        }
        if overwrite_ui && val.is_null() {
            out_obj.remove(key);
        } else {
            out_obj.insert(key.clone(), val.clone());
        }
    }

    if let (Some(out_meta), Some(prior_meta)) = (
        out_obj.get_mut("metadata").and_then(Value::as_object_mut),
        prior_obj.get("metadata").and_then(Value::as_object),
    ) {
        for (key, val) in prior_meta {
            // The engine writes its keys only when they are not the default, so their absence is a value.
            if !ENGINE_METADATA_KEYS.contains(&key.as_str()) && !out_meta.contains_key(key) {
                out_meta.insert(key.clone(), val.clone());
            }
        }
    }

    if let (Some(out_tl), Some(prior_tl)) = (out_obj.get_mut("timeline"), prior_obj.get("timeline"))
    {
        merge_timeline_metadata(out_tl, prior_tl, overwrite_ui);
    }
}

fn merge_timeline_metadata(out_tl: &mut Value, prior_tl: &Value, overwrite_ui: bool) {
    let (Some(out_obj), Some(prior_obj)) = (out_tl.as_object_mut(), prior_tl.as_object()) else {
        return;
    };

    for (key, val) in prior_obj {
        if matches!(
            key.as_str(),
            "tracks"
                | "items"
                | "transitions"
                | "keyframes"
                | "compositions"
                | "compositionControls"
                | "masterBusDb"
                | "busAudioEq"
                | "audioBuses"
                | "cameras"
                | "lights"
                | "id"
                | "fps"
                | "durationInFrames"
                | "width"
                | "height"
                | "backgroundColor"
        ) {
            continue;
        }
        if key == "name" {
            if val.is_string() {
                out_obj.insert(key.clone(), val.clone());
            }
            continue;
        }
        if overwrite_ui {
            if val.is_null() {
                out_obj.remove(key);
            } else {
                out_obj.insert(key.clone(), val.clone());
            }
        } else if !out_obj.contains_key(key) {
            out_obj.insert(key.clone(), val.clone());
        }
    }

    if let (Some(out_tracks), Some(prior_tracks)) = (
        out_obj.get_mut("tracks").and_then(Value::as_array_mut),
        prior_obj.get("tracks").and_then(Value::as_array),
    ) {
        merge_keyed_array(out_tracks, prior_tracks, true, overwrite_ui);
    }

    if let (Some(out_items), Some(prior_items)) = (
        out_obj.get_mut("items").and_then(Value::as_array_mut),
        prior_obj.get("items").and_then(Value::as_array),
    ) {
        merge_keyed_array(out_items, prior_items, false, overwrite_ui);
    }

    if let (Some(out_comps), Some(prior_comps)) = (
        out_obj
            .get_mut("compositions")
            .and_then(Value::as_array_mut),
        prior_obj.get("compositions").and_then(Value::as_array),
    ) {
        let mut by_id: HashMap<&str, &Value> = HashMap::new();
        for comp in prior_comps {
            if let Some(id) = comp.get("id").and_then(Value::as_str) {
                by_id.insert(id, comp);
            }
        }
        for out_comp in out_comps.iter_mut() {
            let Some(id) = out_comp
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
            else {
                continue;
            };
            if let Some(prior_comp) = by_id.get(id.as_str()) {
                merge_timeline_metadata(out_comp, prior_comp, overwrite_ui);
            }
        }
    }
}

fn is_ui_display_key(key: &str, is_track: bool) -> bool {
    if is_track {
        matches!(key, "name" | "kind" | "height")
    } else {
        matches!(
            key,
            "label" | "src" | "audioSrc" | "thumbnailUrl" | "originId" | "linkedGroupId"
        )
    }
}

/// Whether the engine owns editorial item metadata (`linkedGroupId`, `originId`): every `Layer`
/// and `AudioItem` (excluding masks, controllers, and adjustment layers).
fn engine_reads_editorial_meta(item: &Map<String, Value>) -> bool {
    let kind = item.get("type").and_then(Value::as_str);
    let is_mask = item.get("isMask").and_then(Value::as_bool) == Some(true);
    !is_mask
        && matches!(
            kind,
            Some(
                "video"
                    | "image"
                    | "composition"
                    | "text"
                    | "lottie"
                    | "shape"
                    | "subtitle"
                    | "null"
                    | "gltf"
                    | "audio"
            )
        )
}

fn merge_keyed_array(
    out_list: &mut [Value],
    prior_list: &[Value],
    preserve_track_kind: bool,
    overwrite_ui: bool,
) {
    let mut by_id: HashMap<&str, &Map<String, Value>> = HashMap::new();
    for entry in prior_list {
        if let Some(obj) = entry.as_object()
            && let Some(id) = obj.get("id").and_then(Value::as_str)
        {
            by_id.insert(id, obj);
        }
    }

    for out_entry in out_list.iter_mut() {
        let Some(out_obj) = out_entry.as_object_mut() else {
            continue;
        };
        let Some(id) = out_obj.get("id").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let Some(prior_obj) = by_id.get(id.as_str()) else {
            continue;
        };
        for (key, val) in *prior_obj {
            if preserve_track_kind && key == "items" {
                continue;
            }
            if preserve_track_kind && key == "kind" && val.is_string() {
                out_obj.insert(key.clone(), val.clone());
                continue;
            }
            if preserve_track_kind {
                if ENGINE_TRACK_KEYS.contains(&key.as_str()) {
                    continue;
                }
            } else if is_engine_owned_item_key(out_obj, key) {
                continue;
            }
            // The engine's link and origin stay, set or not, on items it owns them for: the editor changes
            // them through commands/patches, and the file being overwritten can still hold stale values.
            if !preserve_track_kind
                && matches!(key.as_str(), "linkedGroupId" | "originId")
                && engine_reads_editorial_meta(out_obj)
            {
                continue;
            }
            if !preserve_track_kind && key == "shadowRemoval" {
                merge_shadow_removal(out_obj, val, overwrite_ui);
                continue;
            }
            if overwrite_ui && is_ui_display_key(key, preserve_track_kind) {
                if val.is_null() {
                    out_obj.remove(key);
                } else {
                    out_obj.insert(key.clone(), val.clone());
                }
                continue;
            }
            if !out_obj.contains_key(key) {
                out_obj.insert(key.clone(), val.clone());
            }
        }
    }
}

/// Deep-merges non-engine `shadowRemoval` fields (`mark`, `pending`, extra fields on `pieces` and
/// `ranges`, and any future unknown keys) from `prior_val` into `out_obj["shadowRemoval"]` while
/// keeping engine-owned `pieces`/`ranges` structure intact.
pub(crate) fn merge_shadow_removal(
    out_obj: &mut Map<String, Value>,
    prior_val: &Value,
    overwrite_ui: bool,
) {
    if prior_val.is_null() {
        if overwrite_ui {
            let empty_engine = out_obj
                .get("shadowRemoval")
                .and_then(Value::as_object)
                .is_some_and(|sr| {
                    sr.get("pieces")
                        .and_then(Value::as_array)
                        .is_none_or(Vec::is_empty)
                        && sr
                            .get("ranges")
                            .and_then(Value::as_array)
                            .is_none_or(Vec::is_empty)
                });
            if empty_engine {
                out_obj.remove("shadowRemoval");
            } else if let Some(out_sr) = out_obj
                .get_mut("shadowRemoval")
                .and_then(Value::as_object_mut)
            {
                out_sr.retain(|k, _| matches!(k.as_str(), "pieces" | "ranges"));
            }
        }
        return;
    }
    let Some(prior_sr) = prior_val.as_object() else {
        if !out_obj.contains_key("shadowRemoval") {
            out_obj.insert("shadowRemoval".into(), prior_val.clone());
        }
        return;
    };
    let Some(out_sr) = out_obj
        .get_mut("shadowRemoval")
        .and_then(Value::as_object_mut)
    else {
        out_obj.insert("shadowRemoval".into(), prior_val.clone());
        return;
    };

    for (k, v) in prior_sr {
        if matches!(k.as_str(), "pieces" | "ranges") {
            continue;
        }
        if overwrite_ui {
            if v.is_null() {
                out_sr.remove(k);
            } else {
                out_sr.insert(k.clone(), v.clone());
            }
        } else if !out_sr.contains_key(k) && !v.is_null() {
            out_sr.insert(k.clone(), v.clone());
        }
    }
    if overwrite_ui && !prior_sr.contains_key("pending") {
        out_sr.remove("pending");
    }

    if let Some(prior_pieces) = prior_sr.get("pieces").and_then(Value::as_array) {
        if let Some(out_pieces) = out_sr.get_mut("pieces").and_then(Value::as_array_mut) {
            merge_shadow_entries(
                out_pieces,
                prior_pieces,
                &["jobId", "startFrame", "frames", "fileName", "path"],
                shadow_piece_key,
                overwrite_ui,
            );
        } else {
            out_sr.insert("pieces".into(), Value::Array(prior_pieces.clone()));
        }
    }

    if let Some(prior_ranges) = prior_sr.get("ranges").and_then(Value::as_array) {
        if let Some(out_ranges) = out_sr.get_mut("ranges").and_then(Value::as_array_mut) {
            merge_shadow_entries(
                out_ranges,
                prior_ranges,
                &["jobId", "startFrame", "endFrame"],
                shadow_range_key,
                overwrite_ui,
            );
        } else {
            out_sr.insert("ranges".into(), Value::Array(prior_ranges.clone()));
        }
    }
}

type ShadowEntryKey<'a> = (Option<&'a str>, Option<i64>, Option<i64>);

fn shadow_piece_key(obj: &Map<String, Value>) -> ShadowEntryKey<'_> {
    (
        obj.get("jobId")
            .or_else(|| obj.get("id"))
            .and_then(Value::as_str),
        obj.get("startFrame").and_then(Value::as_i64),
        obj.get("frames").and_then(Value::as_i64),
    )
}

fn shadow_range_key(obj: &Map<String, Value>) -> ShadowEntryKey<'_> {
    (
        obj.get("jobId")
            .or_else(|| obj.get("id"))
            .and_then(Value::as_str),
        obj.get("startFrame").and_then(Value::as_i64),
        obj.get("endFrame").and_then(Value::as_i64),
    )
}

fn merge_shadow_entries(
    out_entries: &mut [Value],
    prior_entries: &[Value],
    engine_keys: &[&str],
    key_fn: fn(&Map<String, Value>) -> ShadowEntryKey<'_>,
    overwrite_ui: bool,
) {
    for out_entry in out_entries.iter_mut() {
        let Some(out_map) = out_entry.as_object_mut() else {
            continue;
        };
        let out_key = key_fn(out_map);
        let prior_match = prior_entries
            .iter()
            .filter_map(Value::as_object)
            .find(|p| key_fn(p) == out_key)
            .or_else(|| {
                let job = out_key.0.filter(|s| !s.is_empty())?;
                let mut matches = prior_entries
                    .iter()
                    .filter_map(Value::as_object)
                    .filter(|p| key_fn(p).0 == Some(job));
                let first = matches.next()?;
                matches.next().is_none().then_some(first)
            });
        let Some(prior_map) = prior_match else {
            continue;
        };
        for (k, v) in prior_map {
            let is_engine = engine_keys.contains(&k.as_str());
            if is_engine {
                if !out_map.contains_key(k) && !v.is_null() {
                    out_map.insert(k.clone(), v.clone());
                }
                continue;
            }
            if overwrite_ui {
                if v.is_null() {
                    out_map.remove(k);
                } else {
                    out_map.insert(k.clone(), v.clone());
                }
            } else if !out_map.contains_key(k) && !v.is_null() {
                out_map.insert(k.clone(), v.clone());
            }
        }
    }
}

/// Preserved opaque `shadowRemoval` sub-objects keyed by `(composition_id, item_id)` so
/// [`crate::session::Session`] retains non-engine metadata (`mark`, `pending`, `credits`,
/// `passJobId`, `availableUntil`, etc.) across `from_json` / `apply` / `to_json` round-trips
/// without leaking `serde_json::Value` outside `project::io`.
type ShadowRemovalKey = (Option<String>, String);

/// Per-key diff recording the prior `shadowRemoval` JSON value (`None` if absent) for keys
/// added, modified, or deleted by a single command, so undo in one composition never overwrites
/// entries belonging to another composition.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ShadowRemovalDiff(Vec<(ShadowRemovalKey, Option<Value>)>);

impl ShadowRemovalDiff {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ShadowRemovalMap(BTreeMap<ShadowRemovalKey, Value>);

impl ShadowRemovalMap {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn from_project_json(json: &str) -> Self {
        let mut out = Self::default();
        if let Ok(root) = serde_json::from_str::<Value>(json) {
            extract_shadow_removals(&root, &mut out.0);
        }
        out
    }

    /// Computes the minimal per-key diff needed to revert `self` back to `before`.
    pub(crate) fn diff_to_revert(&self, before: &Self) -> ShadowRemovalDiff {
        let mut entries = Vec::new();
        for (key, old_val) in &before.0 {
            if self.0.get(key) != Some(old_val) {
                entries.push((key.clone(), Some(old_val.clone())));
            }
        }
        for key in self.0.keys() {
            if !before.0.contains_key(key) {
                entries.push((key.clone(), None));
            }
        }
        ShadowRemovalDiff(entries)
    }

    /// Replays a per-key diff onto `self`, touching only the recorded keys.
    pub(crate) fn apply_diff(&mut self, diff: &ShadowRemovalDiff) {
        for (key, val) in &diff.0 {
            match val {
                Some(v) => {
                    self.0.insert(key.clone(), v.clone());
                }
                None => {
                    self.0.remove(key);
                }
            }
        }
    }

    pub(crate) fn clone_for_split(&mut self, comp_id: Option<&str>, source_id: &str, new_id: &str) {
        let comp_key = comp_id.map(str::to_owned);
        let Some(existing) = self.0.get(&(comp_key.clone(), source_id.to_owned())) else {
            return;
        };
        let mut cloned = existing.clone();
        // Pending cloud jobs belong to the original clip id; do not duplicate in-flight jobs
        // onto newly created right halves while keeping mark, ranges, pieces, and metadata.
        if let Some(obj) = cloned.as_object_mut() {
            obj.remove("pending");
        }
        self.0.insert((comp_key, new_id.to_owned()), cloned);
    }

    /// Merges shadowRemoval metadata from `removed_ids` into the planner's actual surviving
    /// `primary_id`, combining pieces and ranges without dropping results from joined halves.
    pub(crate) fn merge_for_join(
        &mut self,
        comp_id: Option<&str>,
        merges: &[(String, Vec<String>)],
    ) {
        let comp_key = comp_id.map(str::to_owned);
        for (primary_id, removed_ids) in merges {
            let primary_key = (comp_key.clone(), primary_id.clone());
            let mut merged = self.0.get(&primary_key).cloned();
            for sibling in removed_ids {
                let Some(sib_val) = self.0.remove(&(comp_key.clone(), sibling.clone())) else {
                    continue;
                };
                match &mut merged {
                    None => {
                        let mut cloned = sib_val;
                        if let Some(obj) = cloned.as_object_mut() {
                            obj.remove("pending");
                        }
                        merged = Some(cloned);
                    }
                    Some(dst_val) => {
                        merge_joined_shadow_values(dst_val, &sib_val);
                    }
                }
            }
            if let Some(val) = merged {
                self.0.insert(primary_key, val);
            }
        }
    }

    pub(crate) fn inherit_by_origin(&mut self, comp_id: Option<&str>, project: &Project) {
        let tl = match comp_id {
            Some(cid) => match project.compositions.get(cid) {
                Some(comp) => &comp.timeline,
                None => return,
            },
            None => &project.timeline,
        };
        let comp_key = comp_id.map(str::to_owned);
        // Map surviving origin_id -> existing shadowRemoval entry in this timeline.
        let mut by_origin: BTreeMap<String, Value> = BTreeMap::new();
        for layer in &tl.layers {
            if let Some(sr) = self.0.get(&(comp_key.clone(), layer.id.clone())) {
                let origin = layer.origin_id.as_deref().unwrap_or(&layer.id);
                by_origin
                    .entry(origin.to_owned())
                    .or_insert_with(|| sr.clone());
            }
        }
        for layer in &tl.layers {
            let key = (comp_key.clone(), layer.id.clone());
            if self.0.contains_key(&key) {
                continue;
            }
            if let Some(origin) = layer.origin_id.as_deref()
                && let Some(sr) = by_origin.get(origin)
            {
                let mut cloned = sr.clone();
                if let Some(obj) = cloned.as_object_mut() {
                    obj.remove("pending");
                }
                self.0.insert(key, cloned);
            }
        }
    }

    pub(crate) fn prune_missing(&mut self, project: &Project) {
        self.0.retain(|(comp_id, item_id), _| {
            let tl = match comp_id.as_deref() {
                Some(cid) => match project.compositions.get(cid) {
                    Some(comp) => &comp.timeline,
                    None => return false,
                },
                None => &project.timeline,
            };
            tl.layers.iter().any(|l| {
                l.id == *item_id && matches!(l.content, crate::project::Content::Video { .. })
            })
        });
    }

    pub(crate) fn update_from_patch(&mut self, patch_json: &str) {
        let Ok(patch) = serde_json::from_str::<Value>(patch_json) else {
            return;
        };
        let Some(ops) = patch.get("ops").and_then(Value::as_array) else {
            return;
        };
        for op in ops {
            let kind = op.get("op").and_then(Value::as_str);
            let collection = op.get("in").and_then(Value::as_str);
            if collection != Some("items") {
                continue;
            }
            let comp_id = op
                .get("composition")
                .and_then(Value::as_str)
                .map(str::to_owned);
            match kind {
                Some("upsert") => {
                    if let Some(obj) = op.get("value").and_then(Value::as_object)
                        && let Some(id) = obj.get("id").and_then(Value::as_str)
                    {
                        let key = (comp_id, id.to_owned());
                        match obj.get("shadowRemoval").filter(|v| !v.is_null()) {
                            Some(sr) => {
                                self.0.insert(key, sr.clone());
                            }
                            None => {
                                self.0.remove(&key);
                            }
                        }
                    }
                }
                Some("remove") => {
                    if let Some(id) = op.get("id").and_then(Value::as_str) {
                        self.0.remove(&(comp_id, id.to_owned()));
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn update_from_items_json(&mut self, comp_id: Option<&str>, items_json: &str) {
        let Ok(val) = serde_json::from_str::<Value>(items_json) else {
            return;
        };
        let Some(list) = val.as_array() else {
            return;
        };
        let comp_key = comp_id.map(str::to_owned);
        for entry in list {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            let key = (comp_key.clone(), id.to_owned());
            match obj.get("shadowRemoval").filter(|v| !v.is_null()) {
                Some(sr) => {
                    self.0.insert(key, sr.clone());
                }
                None => {
                    self.0.remove(&key);
                }
            }
        }
    }

    pub(crate) fn update_from_patch_items_json(
        &mut self,
        comp_id: Option<&str>,
        patches_json: &str,
    ) {
        let Ok(val) = serde_json::from_str::<Value>(patches_json) else {
            return;
        };
        let Some(list) = val.as_array() else {
            return;
        };
        let comp_key = comp_id.map(str::to_owned);
        for entry in list {
            let Some(obj) = entry.as_object() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            // Only update or remove shadowRemoval when the patch explicitly mentions it.
            let Some(sr_val) = obj.get("shadowRemoval") else {
                continue;
            };
            let key = (comp_key.clone(), id.to_owned());
            if sr_val.is_null() {
                self.0.remove(&key);
            } else {
                self.0.insert(key, sr_val.clone());
            }
        }
    }

    pub(crate) fn update_from_composition_json(&mut self, composition_json: &str) {
        let Ok(val) = serde_json::from_str::<Value>(composition_json) else {
            return;
        };
        let Some(cid) = val.get("id").and_then(Value::as_str).map(str::to_owned) else {
            return;
        };
        self.0.retain(|(comp, _), _| comp.as_deref() != Some(&cid));
        extract_timeline_shadows(&val, Some(cid), &mut self.0);
    }

    pub(crate) fn serialize_project(&self, project: &Project) -> Result<String, String> {
        if self.0.is_empty() {
            return project.to_json().map_err(|e| e.0);
        }
        let mut root = super::write::project_to_value(project);
        apply_shadow_removals(&mut root, &self.0);
        serde_json::to_string(&root).map_err(|e| format!("serialize project: {e}"))
    }
}

fn extract_shadow_removals(root: &Value, out: &mut BTreeMap<(Option<String>, String), Value>) {
    let Some(tl) = root.get("timeline") else {
        return;
    };
    extract_timeline_shadows(tl, None, out);
    if let Some(comps) = tl.get("compositions").and_then(Value::as_array) {
        for comp in comps {
            if let Some(cid) = comp.get("id").and_then(Value::as_str) {
                extract_timeline_shadows(comp, Some(cid.to_owned()), out);
            }
        }
    }
}

fn extract_timeline_shadows(
    tl: &Value,
    comp_id: Option<String>,
    out: &mut BTreeMap<(Option<String>, String), Value>,
) {
    let Some(items) = tl.get("items").and_then(Value::as_array) else {
        return;
    };
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        if let Some(sr) = obj.get("shadowRemoval").filter(|v| !v.is_null()) {
            out.insert((comp_id.clone(), id.to_owned()), sr.clone());
        }
    }
}

fn apply_shadow_removals(root: &mut Value, shadows: &BTreeMap<(Option<String>, String), Value>) {
    let Some(tl) = root.get_mut("timeline") else {
        return;
    };
    apply_timeline_shadows(tl, None, shadows);
    if let Some(comps) = tl.get_mut("compositions").and_then(Value::as_array_mut) {
        for comp in comps {
            let cid = comp.get("id").and_then(Value::as_str).map(str::to_owned);
            if let Some(cid) = cid {
                apply_timeline_shadows(comp, Some(cid), shadows);
            }
        }
    }
}

fn apply_timeline_shadows(
    tl: &mut Value,
    comp_id: Option<String>,
    shadows: &BTreeMap<(Option<String>, String), Value>,
) {
    let Some(items) = tl.get_mut("items").and_then(Value::as_array_mut) else {
        return;
    };
    for item in items {
        let Some(obj) = item.as_object_mut() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        if let Some(sr) = shadows.get(&(comp_id.clone(), id)) {
            merge_shadow_removal(obj, sr, false);
        }
    }
}

fn merge_joined_shadow_values(dst: &mut Value, src: &Value) {
    let (Some(dst_obj), Some(src_obj)) = (dst.as_object_mut(), src.as_object()) else {
        return;
    };
    if !dst_obj.contains_key("mark")
        && let Some(mark) = src_obj.get("mark")
    {
        dst_obj.insert("mark".into(), mark.clone());
    }
    for array_key in ["pieces", "ranges"] {
        if let Some(src_arr) = src_obj.get(array_key).and_then(Value::as_array) {
            let dst_arr = dst_obj
                .entry(array_key.to_owned())
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(dst_vec) = dst_arr.as_array_mut() {
                for item in src_arr {
                    if !dst_vec.contains(item) {
                        dst_vec.push(item.clone());
                    }
                }
            }
        }
    }
    for (k, v) in src_obj {
        if matches!(k.as_str(), "mark" | "pieces" | "ranges" | "pending") {
            continue;
        }
        dst_obj.entry(k.clone()).or_insert_with(|| v.clone());
    }
}
