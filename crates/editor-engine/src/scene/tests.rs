use super::look::inline_look_cache_key;
use super::shadow::shadow_piece_cache_key;
use editor_core::project::{ClipLook, ShadowPiece};

#[test]
fn inline_look_cache_key_distinguishes_same_length_cube_texts() {
    let cube_a = "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
    let cube_b = "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n";
    assert_eq!(cube_a.len(), cube_b.len());
    let look = ClipLook {
        id: "same-look".into(),
        cube: Some(cube_a.into()),
        intensity: 1.0,
        blue_fastest: false,
    };
    assert_ne!(
        inline_look_cache_key(&look, cube_a),
        inline_look_cache_key(&look, cube_b)
    );
}

#[test]
fn shadow_piece_cache_key_includes_job_id() {
    let p1 = ShadowPiece {
        job_id: "job-a".into(),
        path: None,
        file_name: None,
        patch: None,
        start_frame: 10,
        frames: 5,
    };
    let p2 = ShadowPiece {
        job_id: "job-b".into(),
        path: None,
        file_name: None,
        patch: None,
        start_frame: 10,
        frames: 5,
    };
    let k1 = shadow_piece_cache_key("media-1", &p1);
    let k2 = shadow_piece_cache_key("media-1", &p2);
    assert_ne!(k1, k2);
    assert!(k1.starts_with("shadow:media-1:"));
    assert!(k1.contains("job-a"));
}
