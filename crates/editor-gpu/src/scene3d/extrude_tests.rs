use super::*;

fn rect_ring(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<[f32; 2]> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

#[test]
fn extruded_rectangle_is_watertight_across_all_bevel_styles() {
    let contours = vec![rect_ring(0.0, 0.0, 200.0, 100.0)];
    for style in ExtrusionBevelStyle::ALL {
        let settings = ExtrusionSettings {
            depth: 48.0,
            bevel_style: style,
            bevel_depth: 6.0,
            bevel_segments: 4,
            ..ExtrusionSettings::default()
        };
        let mesh = extrude_contours(&contours, [100.0, 50.0], &settings);
        assert!(
            !mesh.is_empty(),
            "extruded rectangle should produce triangles for {style:?}"
        );
        verify_watertight(&mesh.vertices, &mesh.indices)
            .unwrap_or_else(|e| panic!("bevel {style:?} not watertight: {e}"));
        if style != ExtrusionBevelStyle::None {
            assert!(
                !mesh.bevel_range.is_empty(),
                "bevel {style:?} must emit bevel submesh triangles"
            );
        }
    }
}

#[test]
fn extruded_glyph_with_single_and_double_holes_is_watertight() {
    // Letter 'O' (outer square with inner square hole).
    let letter_o = vec![
        rect_ring(0.0, 0.0, 120.0, 140.0),
        rect_ring(30.0, 30.0, 90.0, 110.0),
    ];
    for style in ExtrusionBevelStyle::ALL {
        let settings = ExtrusionSettings {
            depth: 36.0,
            bevel_style: style,
            bevel_depth: 4.0,
            bevel_segments: 3,
            ..ExtrusionSettings::default()
        };
        let mesh = extrude_contours(&letter_o, [60.0, 70.0], &settings);
        verify_watertight(&mesh.vertices, &mesh.indices)
            .unwrap_or_else(|e| panic!("letter O with {style:?} not watertight: {e}"));
    }

    // Letter 'B' (outer contour with TWO separate interior holes).
    let letter_b = vec![
        rect_ring(0.0, 0.0, 120.0, 160.0),
        rect_ring(25.0, 20.0, 95.0, 65.0),
        rect_ring(25.0, 95.0, 95.0, 140.0),
    ];
    let mesh_b = extrude_contours(
        &letter_b,
        [60.0, 80.0],
        &ExtrusionSettings {
            depth: 30.0,
            bevel_style: ExtrusionBevelStyle::Convex,
            bevel_depth: 3.0,
            bevel_segments: 4,
            ..ExtrusionSettings::default()
        },
    );
    verify_watertight(&mesh_b.vertices, &mesh_b.indices)
        .expect("double-hole letter B must be strictly watertight");
}

#[test]
fn extruded_concave_l_shape_and_curved_path_verbs_are_watertight() {
    // Concave L-shape.
    let l_shape = vec![vec![
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 100.0],
        [110.0, 100.0],
        [110.0, 140.0],
        [0.0, 140.0],
    ]];
    let mesh_l = extrude_contours(
        &l_shape,
        [55.0, 70.0],
        &ExtrusionSettings {
            depth: 40.0,
            bevel_style: ExtrusionBevelStyle::Concave,
            bevel_depth: 4.0,
            bevel_segments: 4,
            ..ExtrusionSettings::default()
        },
    );
    verify_watertight(&mesh_l.vertices, &mesh_l.indices)
        .expect("concave L-shape must be watertight");

    // Curved glyph-like PathVerb loop (Move + Cubic + Quad + Close).
    let verbs = vec![
        PathVerb::Move([50.0, 0.0]),
        PathVerb::Cubic([100.0, 0.0], [100.0, 100.0], [50.0, 100.0]),
        PathVerb::Quad([0.0, 100.0], [0.0, 50.0]),
        PathVerb::Quad([0.0, 0.0], [50.0, 0.0]),
        PathVerb::Close,
    ];
    let flattened = flatten_path_verbs(&verbs, 0.5);
    assert_eq!(flattened.len(), 1);
    let mesh_curved = extrude_contours(
        &flattened,
        [50.0, 50.0],
        &ExtrusionSettings {
            depth: 32.0,
            bevel_style: ExtrusionBevelStyle::Angular,
            bevel_depth: 3.0,
            bevel_segments: 1,
            ..ExtrusionSettings::default()
        },
    );
    verify_watertight(&mesh_curved.vertices, &mesh_curved.indices)
        .expect("curved PathVerb contour must be watertight");
}

#[test]
fn extrusion_direction_controls_exact_z_bounds_and_watertightness() {
    let rect = vec![vec![[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]]];
    let z_span = |dir: ExtrusionDirection, bevel: ExtrusionBevelStyle| -> (f32, f32) {
        let mesh = extrude_contours(
            &rect,
            [50.0, 30.0],
            &ExtrusionSettings {
                depth: 80.0,
                direction: dir,
                bevel_style: bevel,
                bevel_depth: if bevel == ExtrusionBevelStyle::None {
                    0.0
                } else {
                    6.0
                },
                bevel_segments: 4,
                ..ExtrusionSettings::default()
            },
        );
        verify_watertight(&mesh.vertices, &mesh.indices).expect("watertight");
        let min_z = mesh
            .vertices
            .iter()
            .map(|v| v.position[2])
            .fold(f32::INFINITY, f32::min);
        let max_z = mesh
            .vertices
            .iter()
            .map(|v| v.position[2])
            .fold(f32::NEG_INFINITY, f32::max);
        (min_z, max_z)
    };

    for bevel in [ExtrusionBevelStyle::None, ExtrusionBevelStyle::Convex] {
        let (min_b, max_b) = z_span(ExtrusionDirection::Both, bevel);
        assert!((min_b + 40.0).abs() < 1e-4 && (max_b - 40.0).abs() < 1e-4);

        let (min_k, max_k) = z_span(ExtrusionDirection::Back, bevel);
        assert!(min_k.abs() < 1e-4 && (max_k - 80.0).abs() < 1e-4);

        let (min_f, max_f) = z_span(ExtrusionDirection::Front, bevel);
        assert!((min_f + 80.0).abs() < 1e-4 && max_f.abs() < 1e-4);
    }
}
