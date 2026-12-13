mod audio;
mod helpers;
mod items;
mod keyframes;
mod patch;
mod properties;
mod read;
mod templates;
mod text_shape;
mod write;

#[cfg(test)]
mod tests;

pub(crate) use keyframes::expressible;
pub use keyframes::{
    EXPRESSION_LANGUAGE_AE, parse_item_keyframes_json, parse_motion_layers_json,
    parse_motion_modifiers_json,
};
#[cfg(test)]
pub(crate) use patch::PatchTargets;
pub(crate) use patch::{
    ShadowRemovalDiff, ShadowRemovalMap, keep_engine_owned_composition,
    keep_engine_owned_item_against_timeline, keep_engine_owned_track, patch_targets,
};
pub use patch::{
    apply_compat_json_patch, document_revision, merge_non_engine_metadata,
    merge_non_engine_metadata_overlay, saved_project_json,
};
pub use properties::parse_binding_json;
pub(crate) use properties::parse_effects_json;
pub(crate) use read::{
    PatchItemsParseError, parse_audio_eq_json, parse_composition_json, parse_items_json,
    parse_patched_items_json, parse_tracks_json,
};
pub use read::{ReadMemo, from_value, from_value_memo, parse_project};
pub use templates::{TEMPLATE_PACKAGE_FORMAT, parse_template_package, template_package_to_json};
pub use text_shape::parse_text_motion_json;
pub use write::serialize_project;
