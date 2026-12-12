//! Command JSON as the CLI and the bridge send it, renamed to the fields [`super::Command`]'s serde
//! schema reads.

use serde_json::Value;

/// Normalize camelCase JSON command aliases (`itemId`, `splitFrame`, `patch`, etc.)
/// into snake_case fields expected by [`Command`](super::Command)'s serde schema.
pub fn normalize_command_json(mut val: Value) -> Value {
    if let Some(obj) = val.as_object_mut() {
        for (camel, snake) in super::command_field_aliases() {
            if !obj.contains_key(*snake)
                && let Some(v) = obj.remove(*camel)
            {
                obj.insert((*snake).to_owned(), v);
            }
        }
        if obj.get("op").and_then(Value::as_str) == Some("applyJsonPatch")
            && !obj.contains_key("patch_json")
            && let Some(patch_obj) = obj.remove("patch")
            && let Ok(s) = serde_json::to_string(&patch_obj)
        {
            obj.insert("patch_json".into(), Value::String(s));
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
