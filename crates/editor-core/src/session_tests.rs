#![allow(clippy::unwrap_used)]
use super::*;
use crate::commands::InverseOp;

#[test]
fn undo_and_redo_restore_popped_entry_on_error() {
    let doc = r#"{
        "schemaVersion": "2.1",
        "id": "p-undo-err",
        "name": "UndoErr",
        "metadata": { "width": 320, "height": 180, "fps": 30 },
        "timeline": {
            "tracks": [{ "id": "t0", "order": 0, "visible": true }],
            "items": [{ "id": "i1", "type": "image", "trackId": "t0", "from": 0, "durationInFrames": 30, "mediaId": "m0" }]
        }
    }"#;
    let mut s = Session::from_json(doc, 1).unwrap();
    s.apply(
        Command::MoveItem {
            composition_id: None,
            item_id: "i1".into(),
            new_from: 10,
            new_track_id: None,
        },
        None,
    )
    .unwrap();
    assert_eq!(s.undo_depth(None), 1);

    // Corrupt the undo target so apply_inverse returns Err(NotFound): stack entry must be restored!
    Arc::make_mut(&mut s.undo_stacks.get_mut(&None).unwrap()[0]).undo = InverseOp::RestoreMove {
        composition_id: None,
        item_id: "missing-item".into(),
        old_from: 0,
        old_track_id: "t0".into(),
    };
    assert!(s.undo(None).is_err());
    assert_eq!(
        s.undo_depth(None),
        1,
        "failed undo must push popped pair back onto undo_stacks"
    );

    let mut bad_redo = Arc::unwrap_or_clone(s.undo_stacks.get_mut(&None).unwrap().pop().unwrap());
    bad_redo.cmd_replay = Command::MoveItem {
        composition_id: None,
        item_id: "missing-item".into(),
        new_from: 20,
        new_track_id: None,
    };
    s.redo_stacks
        .entry(None)
        .or_default()
        .push(Arc::new(bad_redo));
    assert_eq!(s.redo_depth(None), 1);
    assert!(s.redo(None).is_err());
    assert_eq!(
        s.redo_depth(None),
        1,
        "failed redo must push popped pair back onto redo_stacks"
    );
}
