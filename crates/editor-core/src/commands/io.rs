//! Command JSON as the CLI and the bridge send it, renamed to the fields [`super::Command`]'s serde
//! schema reads.

use serde::Deserialize;
use serde_json::Value;

/// Normalize camelCase JSON command aliases (`itemId`, `splitFrame`, `patch`, etc.)
/// into snake_case fields expected by [`Command`](super::Command)'s serde schema.
pub fn normalize_command_json(mut val: Value) -> Value {
    if let Some(obj) = val.as_object_mut() {
        for (camel, snake) in command_field_aliases() {
            if !obj.contains_key(*snake)
                && let Some(v) = obj.remove(*camel)
            {
                obj.insert((*snake).to_owned(), v);
            }
        }
        if obj.get("op").and_then(Value::as_str) == Some("batch")
            && let Some(Value::Array(sub_cmds)) = obj.get_mut("commands")
        {
            for sub in sub_cmds.iter_mut() {
                let owned = std::mem::replace(sub, Value::Null);
                *sub = normalize_command_json(owned);
            }
        }
    }
    val
}

/// The camelCase aliases (`itemId`, `splitFrame`, ...) command JSON may use for the snake_case fields of
/// [`super::Command`]'s serde schema; [`normalize_command_json`] renames them.
fn command_field_aliases() -> &'static [(&'static str, &'static str)] {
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
        ("inPoint", "in_point"),
        ("outPoint", "out_point"),
        ("autoMark", "auto_mark"),
        (
            "separatedVectorPropertiesJson",
            "separated_vector_properties_json",
        ),
        ("crossScope", "cross_scope"),
    ];
    FIELD_ALIASES
}

/// A field that may be absent (`None`), `null` (`Some(None)`) or a value.
pub(super) fn double_option_of<'de, T, D>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}
