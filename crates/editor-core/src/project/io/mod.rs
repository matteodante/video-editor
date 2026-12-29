mod audio;
mod delta_patch;
mod helpers;
mod items;
mod keyframes;
mod patch;
mod properties;
mod read;
mod scene3d;
mod shadow;
mod templates;
mod text_shape;
mod ui_meta_io;
mod ui_meta_patch;
mod write;

#[cfg(test)]
mod tests;

pub(crate) use audio::parse_audio_eq_json;
pub(crate) use delta_patch::serialize_session_delta_patch;
pub(crate) use helpers::hex_colour_alpha;
pub(crate) use keyframes::expressible;
pub use keyframes::{
    EXPRESSION_LANGUAGE_AE, parse_item_keyframes_json, parse_motion_layers_json,
    parse_motion_modifiers_json,
};
pub(crate) use patch::{
    ShadowRemovalDiff, ShadowRemovalMap, keep_engine_owned_composition,
    keep_engine_owned_item_against_timeline, keep_engine_owned_track,
};
pub use patch::{
    apply_compat_json_patch, document_revision, merge_non_engine_metadata,
    merge_non_engine_metadata_overlay, saved_project_json,
};
pub use properties::parse_binding_json;
pub(crate) use properties::{effect_param_fits_kind, is_supported_effect_kind, parse_effects_json};
pub(crate) use read::{
    PatchItemsParseError, parse_composition_json, parse_items_json, parse_patched_items_json,
    parse_tracks_json,
};
pub use read::{ReadMemo, from_value, from_value_memo, parse_project};
pub use templates::{TEMPLATE_PACKAGE_FORMAT, parse_template_package, template_package_to_json};
pub use text_shape::parse_text_motion_json;
pub use ui_meta_io::ParsedProjectDocument;
pub(crate) use ui_meta_io::{
    save_session_project_json, save_session_project_json_with_prior_value,
    serialize_session_project, validate_extension_overlay,
};
pub(crate) use ui_meta_patch::{
    apply_set_ui_meta, update_ui_meta_from_composition_json, update_ui_meta_from_imported_template,
    update_ui_meta_from_insert_items_json, update_ui_meta_from_item_keyframes_json,
    update_ui_meta_from_patch_items_json, update_ui_meta_from_tracks_json, validate_set_ui_meta,
};
pub use write::serialize_project;
