//! A project's document as the editor pushes it (M3, D21): 0.1.11's stores stay TypeScript, and after an edit they
//! send the engine only what changed, as a patch of operations on the project file's own shape, each patch with the
//! revision the editor's undo stack is at. The engine keeps the file as JSON, applies the patch in place and reads the
//! project again, reading only the records whose JSON changed ([`Project::from_value_memo`]).
//!
//! A patch is `{"ops": [...]}`; an operation:
//! - `{"op": "upsert", "in": <collection>, "value": {...}}` puts the record in, replacing the one with its id (a
//!   keyframe record is keyed by its `itemId`);
//! - `{"op": "remove", "in": <collection>, "id": <id>}` takes it out (nothing to remove is not an error: the stores
//!   may send a removal twice);
//! - `{"op": "set", "key": "metadata" | "tracks", "value": ...}` replaces the project's metadata or its tracks.
//!
//! Collections: `items`, `tracks`, `transitions`, `keyframes`, `compositions` of the timeline, or, with
//! `"composition": <id>`, `items`, `keyframes` and `transitions` of that sub-composition.

use crate::project::{Project, ProjectError, ReadMemo};
use serde_json::Value;

/// The project file the engine draws, as JSON, and its revision; and what the last read kept, so a patch reads again
/// only the records it changed (a drag on a project of hundreds of items changes one).
pub struct Document {
    value: Value,
    revision: u64,
    memo: ReadMemo,
}

fn refuse(what: impl Into<String>) -> ProjectError {
    ProjectError(what.into())
}

impl Document {
    /// A snapshot: the whole project file at `revision`.
    pub fn snapshot(text: &str, revision: u64) -> Result<(Self, Project), ProjectError> {
        let value: Value =
            serde_json::from_str(text).map_err(|e| refuse(format!("not JSON: {e}")))?;
        let mut memo = ReadMemo::default();
        let project = Project::from_value_memo(&value, &mut memo)?;
        Ok((
            Self {
                value,
                revision,
                memo,
            },
            project,
        ))
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// `patch` applied for `revision` (later than the document's): the project it gives. A patch that does not read
    /// leaves the document as it was. The operations change the file in place, each keeping what it replaced, so a
    /// patch that fails is undone without a copy of the whole file.
    pub fn apply(&mut self, patch: &str, revision: u64) -> Result<Project, ProjectError> {
        if revision <= self.revision {
            return Err(refuse(format!(
                "a patch for revision {revision}, the document is at {}",
                self.revision
            )));
        }
        let patch: Value = serde_json::from_str(patch)
            .map_err(|e| refuse(format!("a patch that is not JSON: {e}")))?;
        let ops = patch["ops"]
            .as_array()
            .ok_or_else(|| refuse("a patch without `ops`"))?;
        let mut undo = Vec::new();
        for op in ops {
            match apply_op(&mut self.value, op) {
                Ok(u) => undo.push(u),
                Err(e) => {
                    revert(&mut self.value, undo);
                    return Err(e);
                }
            }
        }
        match Project::from_value_memo(&self.value, &mut self.memo) {
            Ok(project) => {
                self.revision = revision;
                Ok(project)
            }
            Err(e) => {
                revert(&mut self.value, undo);
                Err(e)
            }
        }
    }
}

/// The key a collection's records are named by.
fn key_of(collection: &str) -> &'static str {
    if collection == "keyframes" {
        "itemId"
    } else {
        "id"
    }
}

/// A list a patch names: a collection of the timeline, or of a sub-composition.
struct ListPath {
    collection: String,
    composition: Option<String>,
}

/// What an operation replaced, to undo it.
enum Undo {
    /// The metadata or the tracks as they were.
    Set { key: &'static str, old: Value },
    /// The record at `index` before an upsert (`None`: the upsert added it there).
    Put {
        list: ListPath,
        index: usize,
        old: Option<Value>,
    },
    /// The records a removal took out, each with its index, in order.
    Removed {
        list: ListPath,
        removed: Vec<(usize, Value)>,
    },
}

fn list_mut<'a>(root: &'a mut Value, path: &ListPath) -> Result<&'a mut Vec<Value>, ProjectError> {
    let timeline = &mut root["timeline"];
    let list = match &path.composition {
        None => &mut timeline[path.collection.as_str()],
        Some(comp) => {
            let comps = timeline["compositions"]
                .as_array_mut()
                .ok_or_else(|| refuse("the project has no compositions"))?;
            let c = comps
                .iter_mut()
                .find(|c| c["id"] == comp.as_str())
                .ok_or_else(|| refuse(format!("no composition `{comp}`")))?;
            &mut c[path.collection.as_str()]
        }
    };
    if list.is_null() {
        *list = Value::Array(Vec::new());
    }
    list.as_array_mut()
        .ok_or_else(|| refuse(format!("`{}` is not a list", path.collection)))
}

/// The operations of a patch undone, the last first.
fn revert(root: &mut Value, undo: Vec<Undo>) {
    for u in undo.into_iter().rev() {
        match u {
            Undo::Set {
                key: "metadata",
                old,
            } => root["metadata"] = old,
            Undo::Set { key: "tracks", old } => root["timeline"]["tracks"] = old,
            Undo::Set {
                key: "masterBusDb",
                old,
            } => root["timeline"]["masterBusDb"] = old,
            Undo::Set {
                key: "busAudioEq",
                old,
            } => root["timeline"]["busAudioEq"] = old,
            Undo::Set { old, .. } => root["timeline"]["tracks"] = old,
            Undo::Put { list, index, old } => {
                if let Ok(list) = list_mut(root, &list) {
                    match old {
                        Some(v) => list[index] = v,
                        None => {
                            list.remove(index);
                        }
                    }
                }
            }
            Undo::Removed { list, removed } => {
                if let Ok(list) = list_mut(root, &list) {
                    for (index, v) in removed {
                        list.insert(index, v);
                    }
                }
            }
        }
    }
}

fn apply_op(root: &mut Value, op: &Value) -> Result<Undo, ProjectError> {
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
        let (key, slot) = match key {
            "metadata" => ("metadata", &mut root["metadata"]),
            "tracks" => ("tracks", &mut root["timeline"]["tracks"]),
            "masterBusDb" => ("masterBusDb", &mut root["timeline"]["masterBusDb"]),
            "busAudioEq" => ("busAudioEq", &mut root["timeline"]["busAudioEq"]),
            other => {
                return Err(refuse(format!(
                    "a `set` of `{other}`: only metadata, tracks, masterBusDb, and busAudioEq are set whole"
                )));
            }
        };
        let old = std::mem::replace(slot, value);
        return Ok(Undo::Set { key, old });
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
    let composition = op
        .get("composition")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if composition.is_some() && !matches!(collection, "items" | "keyframes" | "transitions") {
        return Err(refuse(format!(
            "a sub-composition has no `{collection}` a patch names"
        )));
    }
    let path = ListPath {
        collection: collection.to_owned(),
        composition,
    };
    let list = list_mut(root, &path)?;
    let key = key_of(collection);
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
            match list.iter().position(|r| r[key] == id.as_str()) {
                Some(index) => {
                    let old = std::mem::replace(&mut list[index], value);
                    Ok(Undo::Put {
                        list: path,
                        index,
                        old: Some(old),
                    })
                }
                None => {
                    list.push(value);
                    Ok(Undo::Put {
                        index: list.len() - 1,
                        list: path,
                        old: None,
                    })
                }
            }
        }
        "remove" => {
            let id = op["id"]
                .as_str()
                .ok_or_else(|| refuse("a `remove` without `id`"))?;
            let mut removed = Vec::new();
            let mut index = 0;
            let mut position = 0;
            while index < list.len() {
                if list[index][key] == id {
                    removed.push((position, list.remove(index)));
                } else {
                    index += 1;
                }
                position += 1;
            }
            Ok(Undo::Removed {
                list: path,
                removed,
            })
        }
        other => Err(refuse(format!("the operation `{other}`"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: &str = r##"{"schemaVersion": 15, "id": "p", "name": "p",
      "metadata": {"width": 320, "height": 180, "fps": 30, "backgroundColor": "#000000"},
      "timeline": {"tracks": [{"id": "t", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}],
        "items": [{"id": "a", "trackId": "t", "from": 0, "durationInFrames": 30, "type": "video", "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 300, "speed": 1}],
        "transitions": [], "keyframes": [], "compositions": []}}"##;

    #[test]
    fn a_patch_upserts_removes_and_sets_by_revision() {
        let (mut doc, project) = Document::snapshot(PROJECT, 1).unwrap();
        assert_eq!(project.length_in_frames(), 30);
        // a new item after the first, then the first moved
        let p = doc
            .apply(
                r##"{"ops": [
                  {"op": "upsert", "in": "items", "value": {"id": "b", "trackId": "t", "from": 30, "durationInFrames": 15, "type": "video", "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 300, "speed": 1}},
                  {"op": "upsert", "in": "items", "value": {"id": "a", "trackId": "t", "from": 5, "durationInFrames": 20, "type": "video", "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 300, "speed": 1}}
                ]}"##,
                2,
            )
            .unwrap();
        assert_eq!(p.length_in_frames(), 45);
        assert_eq!(doc.revision(), 2);
        // a stale revision is refused, and a bad patch leaves the document as it was
        assert!(doc.apply(r#"{"ops": []}"#, 2).is_err());
        assert!(doc.apply(r#"{"ops": [{"op": "upsert", "in": "items", "value": {"id": "c", "type": "nonsense"}}]}"#, 3).is_err());
        assert_eq!(doc.revision(), 2);
        let p = doc.apply(r#"{"ops": [{"op": "remove", "in": "items", "id": "b"}, {"op": "remove", "in": "items", "id": "b"}]}"#, 3).unwrap();
        // the item ends at 25; 0.1.11's project lasts a second at least
        assert_eq!(p.length_in_frames(), 30);
        assert_eq!(p.layers().len(), 1);
        let p = doc
            .apply(
                r##"{"ops": [{"op": "set", "key": "metadata", "value": {"width": 320, "height": 180, "fps": 60, "backgroundColor": "#000000"}}]}"##,
                4,
            )
            .unwrap();
        assert_eq!(p.fps, 60.0);
        assert!(
            doc.apply(
                r#"{"ops": [{"op": "set", "key": "name", "value": "x"}]}"#,
                5
            )
            .is_err()
        );
    }

    #[test]
    fn the_read_kept_between_patches_gives_the_project_a_fresh_read_gives() {
        let clip = |id: &str, from: i64, x: i64| {
            format!(
                r#"{{"id": "{id}", "trackId": "t", "from": {from}, "durationInFrames": 30, "type": "video", "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 300, "speed": 1, "transform": {{"x": {x}, "y": 0, "width": 320, "height": 180, "rotation": 0}}}}"#
            )
        };
        let keys = |id: &str, end: f64| {
            format!(
                r#"{{"itemId": "{id}", "properties": [{{"property": "opacity", "keyframes": [{{"id": "{id}0", "frame": 0, "value": 1, "easing": "linear"}}, {{"id": "{id}1", "frame": 29, "value": {end}, "easing": "linear"}}]}}]}}"#
            )
        };
        let project = format!(
            r##"{{"schemaVersion": 15, "id": "p", "name": "p",
              "metadata": {{"width": 320, "height": 180, "fps": 30, "backgroundColor": "#000000"}},
              "timeline": {{"tracks": [{{"id": "t", "kind": "video", "visible": true, "solo": false, "order": 0, "items": []}}],
                "items": [{}, {}, {}], "transitions": [], "keyframes": [{}, {}], "compositions": []}}}}"##,
            clip("a", 0, 0),
            clip("b", 30, 0),
            clip("c", 60, 0),
            keys("a", 0.5),
            keys("b", 0.25)
        );
        let (mut doc, first) = Document::snapshot(&project, 1).unwrap();
        assert_eq!(first, Project::from_value(&doc.value).unwrap());
        let patches = [
            format!(r#"{{"ops": [{{"op": "upsert", "in": "items", "value": {}}}]}}"#, clip("a", 0, 7)),
            format!(r#"{{"ops": [{{"op": "upsert", "in": "keyframes", "value": {}}}]}}"#, keys("b", 0.75)),
            format!(r#"{{"ops": [{{"op": "upsert", "in": "items", "value": {}}}, {{"op": "upsert", "in": "keyframes", "value": {}}}]}}"#, clip("d", 90, 3), keys("d", 0.1)),
            r#"{"ops": [{"op": "remove", "in": "items", "id": "b"}, {"op": "remove", "in": "keyframes", "id": "b"}]}"#.to_owned(),
            r##"{"ops": [{"op": "set", "key": "metadata", "value": {"width": 320, "height": 180, "fps": 60, "backgroundColor": "#000000"}}]}"##.to_owned(),
            format!(r#"{{"ops": [{{"op": "upsert", "in": "items", "value": {}}}]}}"#, clip("b", 30, 0)),
        ];
        for (k, patch) in patches.iter().enumerate() {
            let read = doc.apply(patch, k as u64 + 2).unwrap();
            // the project the kept read gives is the one a fresh read of the same file gives
            assert_eq!(
                read,
                Project::from_value(&doc.value).unwrap(),
                "after patch {k}"
            );
        }
        assert_eq!(doc.apply(r#"{"ops": []}"#, 9).unwrap().layers().len(), 4);
    }

    #[test]
    fn a_patch_that_fails_halfway_leaves_every_record_as_it_was() {
        let (mut doc, _) = Document::snapshot(PROJECT, 1).unwrap();
        let moved = r#"{"id": "a", "trackId": "t", "from": 7, "durationInFrames": 30, "type": "video", "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 300, "speed": 1}"#;
        // the first operation reads, the second does not (an item on a track the project has not): both are undone
        let bad = format!(
            r#"{{"ops": [{{"op": "upsert", "in": "items", "value": {moved}}}, {{"op": "remove", "in": "items", "id": "a"}}, {{"op": "upsert", "in": "items", "value": {{"id": "z", "trackId": "nowhere", "from": 0, "durationInFrames": 5, "type": "video", "mediaId": "m", "sourceWidth": 320, "sourceHeight": 180, "sourceFps": 30, "sourceStart": 0, "sourceDuration": 300, "speed": 1}}}}]}}"#
        );
        assert!(doc.apply(&bad, 2).is_err());
        assert_eq!(doc.revision(), 1);
        let p = doc.apply(r#"{"ops": []}"#, 2).unwrap();
        assert_eq!(p.layers().len(), 1);
        assert_eq!(
            p.layers()[0].from,
            0,
            "the item is where it was before the failed patch"
        );
        // a record changed is read again (the read memo keeps only records whose JSON is unchanged)
        let p = doc
            .apply(
                &format!(r#"{{"ops": [{{"op": "upsert", "in": "items", "value": {moved}}}]}}"#),
                3,
            )
            .unwrap();
        assert_eq!(p.layers()[0].from, 7);
    }
}
