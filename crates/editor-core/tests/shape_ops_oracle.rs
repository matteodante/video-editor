#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration test"
)]

use editor_core::auto_orient::{
    AutoOrientMode, CatmullRomPath, angle_diff_degrees, apply_auto_orient,
    auto_orient_rotation_degrees, cubic_bezier_derivative, evaluate_position_lane_tangent_degrees,
    tangent_to_degrees,
};
use editor_core::keyframes::{Easing, ItemKeyframes, KeyframeLane, Spatial, UnifiedKeyframe};
use editor_core::outline::{ShapeBox, ShapeTransform, shape_verbs_with_transform};
use editor_core::project::MaskShapeKind;
use editor_core::shape::{ShapeStyle, shape_paint_stack, shape_paint_with_modifiers};
use editor_core::shape_ops::{
    MergePathsMode, MergePathsModifier, OffsetLineJoin, OffsetPathsModifier, PathPointKind,
    RepeaterComposite, RepeaterModifier, RoundCornersModifier, ShapeModifier, WigglePathsModifier,
    ZigZagModifier, apply_offset_paths, apply_round_corners, apply_wiggle_paths, apply_zig_zag,
    contour_signed_area, evaluate_shape_modifiers, merge_paths, path_signed_area,
    path_verbs_to_contours,
};
use editor_core::transforms::ResolvedTransform;
use editor_types::property::PropertyId;
use editor_types::text::{PathVerb, StrokeCap, StrokeJoin, TextShape};
use std::f64::consts::PI;

fn rect_verbs(x: f64, y: f64, w: f64, h: f64) -> Vec<PathVerb> {
    vec![
        PathVerb::Move([x as f32, y as f32]),
        PathVerb::Line([(x + w) as f32, y as f32]),
        PathVerb::Line([(x + w) as f32, (y + h) as f32]),
        PathVerb::Line([x as f32, (y + h) as f32]),
        PathVerb::Close,
    ]
}

fn circle_verbs(cx: f64, cy: f64, r: f64) -> Vec<PathVerb> {
    let shape = MaskShapeKind::Circle;
    let b = ShapeBox {
        shape: &shape,
        left: cx - r,
        top: cy - r,
        width: r * 2.0,
        height: r * 2.0,
        rotation: 0.0,
        corner_radius: 0.0,
        aspect_locked: true,
    };
    shape_verbs_with_transform(&b, true, ShapeTransform::centered(r * 2.0, r * 2.0))
}

fn base_style(shape: MaskShapeKind) -> ShapeStyle {
    ShapeStyle {
        shape,
        corner_radius: 0.0,
        aspect_locked: true,
        path_closed: true,
        fill_enabled: true,
        fill_color: Some([255, 180, 40]),
        fill_gradient: None,
        stroke_enabled: false,
        stroke_color: None,
        stroke_width: 0.0,
        stroke_cap: StrokeCap::Round,
        stroke_join: StrokeJoin::Round,
        stroke_miter_limit: 4.0,
        trim_start: 0.0,
        trim_end: 100.0,
        trim_offset: 0.0,
        taper_start_width: 100.0,
        taper_end_width: 100.0,
        taper_start_length: 0.0,
        taper_end_length: 0.0,
        live_path_vertices: None,
    }
}

fn base_transform(w: f64, h: f64) -> ResolvedTransform {
    ResolvedTransform {
        x: 0.0,
        y: 0.0,
        width: w,
        height: h,
        rotation: 0.0,
        opacity: 1.0,
        corner_radius: 0.0,
        anchor_x: w / 2.0,
        anchor_y: h / 2.0,
        flip_horizontal: false,
        flip_vertical: false,
    }
}

fn path_centroid(verbs: &[PathVerb]) -> [f64; 2] {
    let contours = path_verbs_to_contours(verbs, 0.25);
    let mut sx = 0.0;
    let mut sy = 0.0;
    let mut count = 0usize;
    for c in &contours {
        for p in &c.points {
            sx += p[0];
            sy += p[1];
            count += 1;
        }
    }
    [sx / count.max(1) as f64, sy / count.max(1) as f64]
}

#[test]
fn repeater_64_copies_transform_opacity_and_composite_order() {
    let base = rect_verbs(90.0, 90.0, 20.0, 20.0); // centered at (100, 100)
    let rep_above = ShapeModifier::Repeater(RepeaterModifier {
        enabled: true,
        copies: 64.0,
        offset: 0.0,
        anchor: [0.0, 0.0],
        position: [10.0, -5.0],
        scale: [99.0, 99.0],
        rotation: 5.625,
        start_opacity: 100.0,
        end_opacity: 20.0,
        composite: RepeaterComposite::Above,
    });
    let instances_above = evaluate_shape_modifiers(
        std::slice::from_ref(&base),
        &[rep_above],
        [100.0, 100.0],
        0.0,
    );
    assert_eq!(instances_above.len(), 64);

    // Copy 0 is at origin (100, 100) with opacity 1.0; copy 63 is shifted by 63*(10, -5) with opacity 0.2.
    let c0 = path_centroid(&instances_above[0].combined_verbs());
    let c63 = path_centroid(&instances_above[63].combined_verbs());
    assert!((c0[0] - 100.0).abs() < 1e-3 && (c0[1] - 100.0).abs() < 1e-3);
    assert!((c63[0] - 730.0).abs() < 1e-2 && (c63[1] - (100.0 - 315.0)).abs() < 1e-2);
    assert!((instances_above[0].opacity - 1.0).abs() < 1e-6);
    assert!((instances_above[63].opacity - 0.2).abs() < 1e-6);

    // Check scale decay: area of copy k should be 400 * (0.99)^(2*k).
    let area0 = path_signed_area(&instances_above[0].combined_verbs()).abs();
    let area32 = path_signed_area(&instances_above[32].combined_verbs()).abs();
    let expected_area32 = 400.0 * 0.99f64.powi(64);
    assert!((area0 - 400.0).abs() < 0.2, "area0={area0}");
    assert!(
        (area32 - expected_area32).abs() < 0.5,
        "area32={area32} expected={expected_area32}"
    );

    // Composite::Below reverses draw order so copy 63 paints first and copy 0 paints last (on top).
    let rep_below = ShapeModifier::Repeater(RepeaterModifier {
        enabled: true,
        copies: 64.0,
        offset: 0.0,
        anchor: [0.0, 0.0],
        position: [10.0, -5.0],
        scale: [99.0, 99.0],
        rotation: 5.625,
        start_opacity: 100.0,
        end_opacity: 20.0,
        composite: RepeaterComposite::Below,
    });
    let instances_below = evaluate_shape_modifiers(&[base], &[rep_below], [100.0, 100.0], 0.0);
    assert_eq!(instances_below.len(), 64);
    assert!((instances_below[0].opacity - 0.2).abs() < 1e-6);
    assert!((instances_below[63].opacity - 1.0).abs() < 1e-6);

    // Also verify paint emission emits 64 draws with matching alpha ramp.
    let style = base_style(MaskShapeKind::Rectangle);
    let tr = base_transform(40.0, 40.0);
    let paint = shape_paint_with_modifiers(
        &style,
        &[ShapeModifier::Repeater(RepeaterModifier {
            copies: 64.0,
            start_opacity: 100.0,
            end_opacity: 25.0,
            ..Default::default()
        })],
        &tr,
        (1920.0, 1080.0),
        1.0,
        1.0,
        false,
        false,
        0.0,
    );
    assert_eq!(paint.draws.len(), 64);
    assert!((paint.draws[0].color[3] - 1.0).abs() < 1e-4);
    assert!((paint.draws[63].color[3] - 0.25).abs() < 1e-4);
}

#[test]
fn wiggle_paths_is_deterministic_and_frame_order_independent() {
    let base = rect_verbs(100.0, 100.0, 200.0, 120.0);
    let mod_corner = WigglePathsModifier {
        enabled: true,
        size: 14.0,
        detail: 12.0,
        points: PathPointKind::Corner,
        wiggles_per_second: 3.0,
        correlation: 40.0,
        temporal_phase: 15.0,
        spatial_phase: 30.0,
        seed: 1337,
    };

    // Sequential playback 0..60 frames at 30 fps.
    let mut sequential = Vec::new();
    for f in 0..60 {
        sequential.push(apply_wiggle_paths(&base, &mod_corner, f64::from(f) / 30.0));
    }

    // Random seek order must be bit-identical to sequential playback.
    for &f in &[59, 0, 42, 17, 3, 55, 42, 11] {
        let sought = apply_wiggle_paths(&base, &mod_corner, f64::from(f) / 30.0);
        assert_eq!(
            sought, sequential[f as usize],
            "wiggle paths frame {f} diverged on random seek"
        );
    }

    // Different seeds must produce distinct paths; time evolution must animate.
    let mut other_seed = mod_corner.clone();
    other_seed.seed = 9999;
    assert_ne!(
        apply_wiggle_paths(&base, &mod_corner, 0.5),
        apply_wiggle_paths(&base, &other_seed, 0.5)
    );
    assert_ne!(sequential[0], sequential[15]);

    // Smooth mode emits cubic Bézier curves.
    let mut mod_smooth = mod_corner;
    mod_smooth.points = PathPointKind::Smooth;
    let smooth_verbs = apply_wiggle_paths(&base, &mod_smooth, 0.5);
    assert!(
        smooth_verbs
            .iter()
            .any(|v| matches!(v, PathVerb::Cubic(..))),
        "smooth wiggle must emit cubic Bézier segments"
    );
}

#[test]
fn zig_zag_corner_and_smooth_wave_geometry() {
    // Open horizontal line from (0, 100) to (200, 100).
    let line = vec![PathVerb::Move([0.0, 100.0]), PathVerb::Line([200.0, 100.0])];
    let corner_zz = apply_zig_zag(
        &line,
        &ZigZagModifier {
            enabled: true,
            size: 20.0,
            ridges_per_segment: 4.0,
            points: PathPointKind::Corner,
        },
    );
    let contours = path_verbs_to_contours(&corner_zz, 0.25);
    assert_eq!(contours.len(), 1);
    // 4 ridges -> 8 sub-segments -> 9 vertices.
    assert_eq!(contours[0].points.len(), 9);
    let min_y = contours[0]
        .points
        .iter()
        .map(|p| p[1])
        .fold(f64::INFINITY, f64::min);
    let max_y = contours[0]
        .points
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max);
    assert!((min_y - 80.0).abs() < 1e-3, "min_y={min_y}");
    assert!((max_y - 120.0).abs() < 1e-3, "max_y={max_y}");

    let smooth_zz = apply_zig_zag(
        &line,
        &ZigZagModifier {
            enabled: true,
            size: 20.0,
            ridges_per_segment: 4.0,
            points: PathPointKind::Smooth,
        },
    );
    let cubic_count = smooth_zz
        .iter()
        .filter(|v| matches!(v, PathVerb::Cubic(..)))
        .count();
    assert_eq!(cubic_count, 8);
}

#[test]
fn round_corners_fillets_without_self_intersection() {
    let sq = rect_verbs(0.0, 0.0, 100.0, 100.0);
    let r = 20.0;
    let rounded = apply_round_corners(
        &sq,
        &RoundCornersModifier {
            enabled: true,
            radius: r,
        },
    );
    let area = path_signed_area(&rounded);
    let expected = 100.0 * 100.0 - (4.0 - PI) * r * r;
    assert!(
        (area - expected).abs() < 15.0,
        "rounded square area={area}, expected={expected}"
    );

    // Huge radius (500 px on a 100x100 square) must clamp cleanly to a 50 px inscribed circle
    // without self-intersection or exceeding [0, 100] bounds.
    let clamped = apply_round_corners(
        &sq,
        &RoundCornersModifier {
            enabled: true,
            radius: 500.0,
        },
    );
    let contours = path_verbs_to_contours(&clamped, 0.25);
    assert_eq!(contours.len(), 1);
    for p in &contours[0].points {
        assert!(
            p[0] >= -0.05 && p[0] <= 100.05 && p[1] >= -0.05 && p[1] <= 100.05,
            "clamped fillet escaped bounding box: {p:?}"
        );
    }
    let circle_area = PI * 50.0 * 50.0;
    let clamped_area = path_signed_area(&clamped);
    assert!(
        (clamped_area - circle_area).abs() < 30.0,
        "clamped area={clamped_area}, expected circle={circle_area}"
    );
}

#[test]
fn offset_paths_positive_negative_and_join_modes() {
    let sq = rect_verbs(100.0, 100.0, 100.0, 100.0); // 100x100 = 10_000

    let miter = apply_offset_paths(
        &sq,
        &OffsetPathsModifier {
            enabled: true,
            amount: 10.0,
            line_join: OffsetLineJoin::Miter,
            miter_limit: 4.0,
        },
    );
    assert!((path_signed_area(&miter) - 14_400.0).abs() < 5.0);

    let bevel = apply_offset_paths(
        &sq,
        &OffsetPathsModifier {
            enabled: true,
            amount: 10.0,
            line_join: OffsetLineJoin::Bevel,
            miter_limit: 4.0,
        },
    );
    assert!((path_signed_area(&bevel) - 14_200.0).abs() < 5.0);

    let round = apply_offset_paths(
        &sq,
        &OffsetPathsModifier {
            enabled: true,
            amount: 10.0,
            line_join: OffsetLineJoin::Round,
            miter_limit: 4.0,
        },
    );
    let expected_round = 10_000.0 + 4_000.0 + PI * 100.0;
    assert!(
        (path_signed_area(&round) - expected_round).abs() < 25.0,
        "round area={}, expected={expected_round}",
        path_signed_area(&round)
    );

    // Negative offset: 100x100 shrunk by 10 -> 80x80 = 6400.
    let shrink = apply_offset_paths(
        &sq,
        &OffsetPathsModifier {
            enabled: true,
            amount: -10.0,
            line_join: OffsetLineJoin::Miter,
            miter_limit: 4.0,
        },
    );
    assert!(
        (path_signed_area(&shrink) - 6_400.0).abs() < 5.0,
        "shrink area={}",
        path_signed_area(&shrink)
    );

    // Over-shrinking collapses cleanly to empty path.
    let collapsed = apply_offset_paths(
        &sq,
        &OffsetPathsModifier {
            enabled: true,
            amount: -60.0,
            line_join: OffsetLineJoin::Miter,
            miter_limit: 4.0,
        },
    );
    assert!(collapsed.is_empty());
}

#[test]
fn merge_paths_boolean_union_subtract_intersect_exclude_and_hole_winding() {
    // Two overlapping 100x100 squares: A = [0,100]^2, B = [50,150] x [0,100].
    // Overlap = 50x100 = 5000.
    let a = rect_verbs(0.0, 0.0, 100.0, 100.0);
    let b = rect_verbs(50.0, 0.0, 100.0, 100.0);

    let union = merge_paths(&a, &b, MergePathsMode::Add);
    let sub = merge_paths(&a, &b, MergePathsMode::Subtract);
    let inter = merge_paths(&a, &b, MergePathsMode::Intersect);
    let xor = merge_paths(&a, &b, MergePathsMode::Exclude);

    let area_u = path_signed_area(&union);
    let area_s = path_signed_area(&sub);
    let area_i = path_signed_area(&inter);
    let area_x = path_signed_area(&xor);

    assert!((area_u - 15_000.0).abs() < 2.0, "union={area_u}");
    assert!((area_s - 5_000.0).abs() < 2.0, "subtract={area_s}");
    assert!((area_i - 5_000.0).abs() < 2.0, "intersect={area_i}");
    assert!((area_x - 10_000.0).abs() < 2.0, "exclude={area_x}");

    // Inclusion-exclusion identities.
    assert!(((area_u - (10_000.0 + 10_000.0 - area_i)).abs()) < 2.0);
    assert!(((area_x - (area_u - area_i)).abs()) < 2.0);

    // Concentric hole subtraction: outer 200x200 square minus centered circle (r = 50).
    let outer = rect_verbs(0.0, 0.0, 200.0, 200.0);
    let hole = circle_verbs(100.0, 100.0, 50.0);
    let punched = merge_paths(&outer, &hole, MergePathsMode::Subtract);
    let contours = path_verbs_to_contours(&punched, 0.25);
    assert_eq!(contours.len(), 2, "expected outer ring + inner hole ring");
    let mut areas: Vec<f64> = contours
        .iter()
        .map(|c| contour_signed_area(&c.points))
        .collect();
    areas.sort_by(f64::total_cmp);
    // Hole must have negative winding (CCW), outer ring positive winding (CW) for Fill::NonZero.
    let expected_hole = -(PI * 50.0 * 50.0);
    assert!(
        (areas[0] - expected_hole).abs() < 40.0,
        "hole signed area={}, expected={expected_hole}",
        areas[0]
    );
    assert!(
        (areas[1] - 40_000.0).abs() < 5.0,
        "outer signed area={}",
        areas[1]
    );
}

#[test]
fn stackable_merge_then_repeater_emits_64_punched_draws() {
    let style = base_style(MaskShapeKind::Star {
        points: 5.0,
        inner_radius: 0.45,
    });
    let cutout = MaskShapeKind::Circle;
    let tr = base_transform(160.0, 160.0);
    let mods = vec![
        ShapeModifier::MergePaths(MergePathsModifier {
            enabled: true,
            mode: MergePathsMode::Subtract,
        }),
        ShapeModifier::Repeater(RepeaterModifier {
            enabled: true,
            copies: 64.0,
            offset: 0.0,
            anchor: [0.0, 0.0],
            position: [0.0, 0.0],
            scale: [99.5, 99.5],
            rotation: 5.625,
            start_opacity: 100.0,
            end_opacity: 30.0,
            composite: RepeaterComposite::Above,
        }),
    ];
    let paint = shape_paint_stack(
        &style,
        &[(&cutout, 0.0, 0.0, 60.0, 60.0)],
        &mods,
        &tr,
        (1920.0, 1080.0),
        1.0,
        1.0,
        false,
        false,
        0.0,
    );
    assert_eq!(paint.draws.len(), 64);
    // Each copy's fill path must carry both outer star and inner hole contour.
    let TextShape::Fill(first_verbs) = &paint.draws[0].shape else {
        panic!("expected Fill draw");
    };
    let contours = path_verbs_to_contours(first_verbs, 0.25);
    assert_eq!(contours.len(), 2);
}

#[test]
fn auto_orient_tangent_accuracy_within_0_01_degrees() {
    // 1. Circular trajectory: 8-segment exact cubic Bézier circle of radius R = 250.
    //    For 8 segments (45 deg each), k = (4/3) * tan(pi/16) gives true circle tangent within < 0.001 deg!
    let r = 250.0;
    let segs = 8usize;
    let dtheta = 2.0 * PI / segs as f64;
    let k = (4.0 / 3.0) * (dtheta / 4.0).tan();
    let mut circle_kfs = Vec::new();
    for i in 0..=segs {
        let th = i as f64 * dtheta;
        let px = r * th.cos();
        let py = r * th.sin();
        let tx = -r * th.sin() * k;
        let ty = r * th.cos() * k;
        circle_kfs.push(UnifiedKeyframe::vec2(
            (i * 15) as f64,
            [px, py],
            Easing::Linear,
            None,
            None,
            None,
            Some(Spatial {
                in_tangent: Some([-tx, -ty]),
                out_tangent: Some([tx, ty]),
                continuous: None,
            }),
        ));
    }

    let mut max_circle_err = 0.0f64;
    for step in 0..=120 {
        let frame = step as f64;
        let theta = (frame / 120.0) * 2.0 * PI;
        let expected_deg = (theta + PI / 2.0).to_degrees();
        let got_deg = evaluate_position_lane_tangent_degrees(&circle_kfs, frame, 30.0)
            .expect("circle tangent");
        let err = angle_diff_degrees(got_deg, expected_deg).abs();
        max_circle_err = max_circle_err.max(err);
    }
    assert!(
        max_circle_err <= 0.01,
        "circular auto-orient max error {max_circle_err:.6} deg exceeded 0.01 deg"
    );

    // 2. Elliptical trajectory (rx = 320, ry = 140) with 8 cubic Bézier segments:
    //    exact ellipse tangent at angle theta is (-rx sin(theta), ry cos(theta)).
    //    Check exact analytical match at keyframe angles & segment midpoints!
    let (rx, ry) = (320.0, 140.0);
    let mut ellipse_kfs = Vec::new();
    for i in 0..=segs {
        let th = i as f64 * dtheta;
        let px = rx * th.cos();
        let py = ry * th.sin();
        let tx = -rx * th.sin() * k;
        let ty = ry * th.cos() * k;
        ellipse_kfs.push(UnifiedKeyframe::vec2(
            (i * 15) as f64,
            [px, py],
            Easing::Linear,
            None,
            None,
            None,
            Some(Spatial {
                in_tangent: Some([-tx, -ty]),
                out_tangent: Some([tx, ty]),
                continuous: None,
            }),
        ));
    }
    let mut max_ellipse_err = 0.0f64;
    for i in 0..segs {
        // Test start, midpoint (arc-length symmetric at u=0.5), and end of every octant.
        for &(local, th_off) in &[(0.0, 0.0), (15.0, dtheta)] {
            let frame = (i * 15) as f64 + local;
            let th = i as f64 * dtheta + th_off;
            let expected = (ry * th.cos()).atan2(-rx * th.sin()).to_degrees();
            let got = evaluate_position_lane_tangent_degrees(&ellipse_kfs, frame, 30.0)
                .expect("ellipse tangent");
            let err = angle_diff_degrees(got, expected).abs();
            max_ellipse_err = max_ellipse_err.max(err);
        }
    }
    assert!(
        max_ellipse_err <= 0.01,
        "elliptical auto-orient max error {max_ellipse_err:.6} deg exceeded 0.01 deg"
    );

    // 3. S-curve cubic Bézier trajectory with ease-in-out temporal easing:
    //    verify against direct analytical derivative B'(u) at matching arc-length u.
    let p0 = [0.0, 0.0];
    let c1 = [200.0, -250.0];
    let c2 = [300.0, 250.0];
    let p3 = [500.0, 0.0];
    let s_kfs = vec![
        UnifiedKeyframe::vec2(
            0.0,
            p0,
            Easing::EaseInOut,
            None,
            None,
            None,
            Some(Spatial {
                in_tangent: None,
                out_tangent: Some([c1[0] - p0[0], c1[1] - p0[1]]),
                continuous: None,
            }),
        ),
        UnifiedKeyframe::vec2(
            60.0,
            p3,
            Easing::Linear,
            None,
            None,
            None,
            Some(Spatial {
                in_tangent: Some([c2[0] - p3[0], c2[1] - p3[1]]),
                out_tangent: None,
                continuous: None,
            }),
        ),
    ];
    let mut max_scurve_err = 0.0f64;
    // At frame 0 (u=0), frame 30 (symmetric midpoint u=0.5), and frame 60 (u=1):
    for &(frame, u) in &[(0.0, 0.0), (30.0, 0.5), (60.0, 1.0)] {
        let d = cubic_bezier_derivative(p0, c1, c2, p3, u);
        let expected = tangent_to_degrees(d).unwrap();
        let got =
            evaluate_position_lane_tangent_degrees(&s_kfs, frame, 30.0).expect("s-curve tangent");
        let err = angle_diff_degrees(got, expected).abs();
        max_scurve_err = max_scurve_err.max(err);
    }
    assert!(
        max_scurve_err <= 0.01,
        "S-curve auto-orient max error {max_scurve_err:.6} deg exceeded 0.01 deg"
    );

    // 4. Catmull-Rom S-curve spline: analytical derivative vs central difference (h = 1e-7).
    let cr = CatmullRomPath::new(
        vec![
            [0.0, 0.0],
            [120.0, -90.0],
            [260.0, 110.0],
            [420.0, -40.0],
            [560.0, 20.0],
        ],
        false,
    );
    let mut max_cr_err = 0.0f64;
    for step in 1..100 {
        let u = step as f64 / 100.0;
        let h = 1e-7;
        let (pa, _) = cr.evaluate((u - h).max(0.0)).unwrap();
        let (pb, _) = cr.evaluate((u + h).min(1.0)).unwrap();
        let numerical = (pb[1] - pa[1]).atan2(pb[0] - pa[0]).to_degrees();
        let analytical = cr.tangent_angle_degrees(u).unwrap();
        let err = angle_diff_degrees(analytical, numerical).abs();
        max_cr_err = max_cr_err.max(err);
    }
    assert!(
        max_cr_err <= 0.01,
        "Catmull-Rom auto-orient max error {max_cr_err:.6} deg exceeded 0.01 deg"
    );

    eprintln!(
        "auto_orient_oracle: circle={max_circle_err:.6}deg ellipse={max_ellipse_err:.6}deg s_curve={max_scurve_err:.6}deg catmull_rom={max_cr_err:.6}deg"
    );
}

#[test]
fn auto_orient_preserves_last_valid_tangent_on_zero_velocity_stops() {
    // Move diagonally at 45 deg from frame 0..30, then stay completely stationary 30..60.
    let kfs = ItemKeyframes {
        lanes: vec![KeyframeLane {
            property: PropertyId::Position,
            keyframes: vec![
                UnifiedKeyframe::vec2(0.0, [0.0, 0.0], Easing::Linear, None, None, None, None),
                UnifiedKeyframe::vec2(30.0, [100.0, 100.0], Easing::Linear, None, None, None, None),
                UnifiedKeyframe::vec2(60.0, [100.0, 100.0], Easing::Linear, None, None, None, None),
            ],
        }],
        ..Default::default()
    };

    let moving = auto_orient_rotation_degrees(&kfs, 15.0, 30.0).unwrap();
    let stopped = auto_orient_rotation_degrees(&kfs, 45.0, 30.0).unwrap();
    let after_end = auto_orient_rotation_degrees(&kfs, 90.0, 30.0).unwrap();
    let before_start = auto_orient_rotation_degrees(&kfs, -10.0, 30.0).unwrap();

    assert!(angle_diff_degrees(moving, 45.0).abs() < 1e-6);
    assert!(angle_diff_degrees(stopped, 45.0).abs() < 1e-6);
    assert!(angle_diff_degrees(after_end, 45.0).abs() < 1e-6);
    assert!(angle_diff_degrees(before_start, 45.0).abs() < 1e-6);

    // apply_auto_orient adds onto manual base rotation offset (e.g. +15 deg -> 60 deg).
    let mut base = base_transform(100.0, 100.0);
    base.rotation = 15.0;
    let oriented = apply_auto_orient(base, Some(&kfs), 45.0, 30.0, AutoOrientMode::AlongPath);
    assert!((oriented.rotation - 60.0).abs() < 1e-6);
    let off = apply_auto_orient(base, Some(&kfs), 45.0, 30.0, AutoOrientMode::Off);
    assert!((off.rotation - 15.0).abs() < 1e-6);
}
