//! Where and how large a nested composition (precomp) is drawn: its frame (with Time Remapping) and its canvas
//! (with Continuous Rasterization). [`crate::compose::Scene::inside`] is the one place both are decided, so the render
//! graph, its executor and the direct drawer agree on every nested instance.
//!
//! **Time Remapping.** A composition layer's `timeRemap` (a number, or a `timeRemap` keyframe lane at frames relative
//! to the layer's start) is the nested composition's own time in **seconds**. While it is on, the nested frame is
//! `floor(seconds * nested_fps)`, held to the nested composition's first and last frame (so a remap before its start
//! or past its end freezes there), and the layer's `sourceStart`, `speed` and source rate no longer time the picture.
//! A lane with no static `timeRemap` takes the natural nested time as its base.
//!
//! **Continuous Rasterization.** Text, shapes, subtitles and Lottie are painted as vectors straight onto their
//! composition's canvas, so on the root canvas they are sharp at any scale. A nested composition is drawn at its size
//! times the parent's canvas scale and then placed; when the layer shows it magnified (its box on the parent canvas is
//! larger than that picture) and it holds vector content ([`draws_vectors`]), it is drawn at the larger size instead,
//! so that content rasterizes at the resolution it is seen at. The scale is rounded up to a quarter octave (so a zoom
//! does not reallocate every frame) and held to [`MAX_NESTED_CANVAS`] pixels a side and to [`MAX_NESTED_AREA`] times
//! the parent canvas's area. A precomp shown at or below its size, or holding only pictures and video, is drawn
//! exactly as before.

use crate::compose::{Scene, composition_frame, layer_node};
use crate::graph;
use crate::keyframes::interpolate;
use crate::project::{Composition, Content, Layer, Project, Timeline};
use crate::time::{Fraction, Rate, exact_speed, rate_ratio, to_rate};
use crate::timeline::position::Remainder;
use editor_types::property::PropertyId;
use num_traits::ToPrimitive;

/// The longest side, in pixels, a magnified nested composition is drawn at (every supported GPU's texture limit).
pub const MAX_NESTED_CANVAS: f64 = 8192.0;
/// The most a magnified nested composition may cover, as a multiple of its parent canvas's area.
pub const MAX_NESTED_AREA: f64 = 4.0;
/// Steps per octave the magnification is rounded up to.
const STEPS_PER_OCTAVE: f64 = 4.0;
/// Magnifications at or below this draw the nested composition at its own size (float noise at 100 %).
const MAGNIFIED: f64 = 1.0 + 1.0e-3;

/// Whether `layer`, on `timeline`, remaps its nested composition's time.
pub fn remaps_time(timeline: &Timeline, layer: &Layer) -> bool {
    layer.time_remap.is_some()
        || timeline
            .keyframes(&layer.id)
            .is_some_and(|k| !k.lane(&PropertyId::TimeRemap).is_empty())
}

/// Whether `composition` paints vector content (text, shapes, subtitles or Lottie), itself or in a composition it nests.
pub fn draws_vectors(project: &Project, composition: &Composition) -> bool {
    fn walk(project: &Project, composition: &Composition, depth: usize) -> bool {
        depth <= project.compositions.len()
            && composition
                .timeline
                .layers()
                .iter()
                .any(|l| match &l.content {
                    Content::Text(_)
                    | Content::Shape(_)
                    | Content::Subtitle(_)
                    | Content::Lottie { .. } => true,
                    Content::Composition { id, .. } => project
                        .compositions
                        .get(id)
                        .is_some_and(|c| walk(project, c, depth + 1)),
                    Content::Image { .. }
                    | Content::Video { .. }
                    | Content::GltfModel(_)
                    | Content::Null => false,
                })
    }
    walk(project, composition, 0)
}

/// Exact source anchor and per-frame advance shared by editorial operations and playback.
pub(crate) fn source_window(
    start: i64,
    remainder: Option<Remainder>,
    speed: f64,
    parent: Rate,
    source: Rate,
) -> (Fraction, Fraction) {
    let anchor = Fraction::integer(start);
    let anchor = match remainder {
        Some(r) => anchor.add(&Fraction::new(r.num, r.den)),
        None => anchor,
    };
    (anchor, exact_speed(speed).mul(&rate_ratio(source, parent)))
}

pub(crate) fn natural_frame(
    layer: &Layer,
    composition: &Composition,
    relative: i64,
    fps: f64,
) -> Option<i64> {
    let Content::Composition {
        source_start,
        remainder,
        speed,
        source_fps,
        ..
    } = &layer.content
    else {
        return None;
    };
    let inner = source_fps.unwrap_or(composition.fps);
    if remainder.is_none() || *speed <= 0.0 || !speed.is_finite() || to_rate(fps).num <= 0 {
        return Some(composition_frame(
            *source_start,
            relative,
            *speed,
            fps,
            inner,
        ));
    }
    let (anchor, step) = source_window(
        *source_start,
        *remainder,
        *speed,
        to_rate(fps),
        to_rate(inner),
    );
    anchor
        .add(&step.mul(&Fraction::integer(relative)))
        .floor()
        .to_i64()
}

/// The frame of `composition` that the composition layer `layer` shows at the parent's `frame`, or `None` when it
/// shows none (outside the nested composition without Time Remapping).
pub fn nested_frame(
    scene: &Scene,
    layer: &Layer,
    composition: &Composition,
    frame: i64,
) -> Option<i64> {
    nested_frame_for_timeline(scene.timeline, layer, composition, frame, scene.fps)
}

pub(crate) fn nested_frame_for_timeline(
    timeline: &Timeline,
    layer: &Layer,
    composition: &Composition,
    frame: i64,
    parent_fps: f64,
) -> Option<i64> {
    let relative = frame - layer.from;
    let natural = natural_frame(layer, composition, relative, parent_fps)?;
    let lane = timeline
        .keyframes(&layer.id)
        .map_or(&[][..], |k| k.lane(&PropertyId::TimeRemap));
    if lane.is_empty() && layer.time_remap.is_none() {
        return (0..composition.duration_in_frames)
            .contains(&natural)
            .then_some(natural);
    }
    if composition.duration_in_frames <= 0 || composition.fps.is_nan() || composition.fps <= 0.0 {
        return None;
    }
    let base = layer.time_remap.unwrap_or(natural as f64 / composition.fps);
    let seconds = if lane.is_empty() {
        base
    } else {
        interpolate(lane, relative as f64, base)
    };
    Some(remapped_frame(seconds, composition))
}

/// Fractional nested sub-frame offset corresponding to `scene.subframe_offset` at `frame`
/// (relative to the integer `local` frame returned by [`nested_frame`]).
pub fn nested_subframe_offset(
    scene: &Scene,
    layer: &Layer,
    composition: &Composition,
    frame: i64,
    local: i64,
) -> f64 {
    if scene.subframe_offset == 0.0 || !scene.subframe_offset.is_finite() {
        return 0.0;
    }
    let Content::Composition {
        speed, source_fps, ..
    } = &layer.content
    else {
        return 0.0;
    };
    let lane = scene
        .timeline
        .keyframes(&layer.id)
        .map_or(&[][..], |k| k.lane(&PropertyId::TimeRemap));
    if !lane.is_empty() || layer.time_remap.is_some() {
        if composition.duration_in_frames <= 0
            || !composition.fps.is_finite()
            || composition.fps <= 0.0
        {
            return 0.0;
        }
        let rel_f64 = (frame - layer.from) as f64 + scene.subframe_offset;
        let base = layer.time_remap.unwrap_or(local as f64 / composition.fps);
        let seconds = if lane.is_empty() {
            base
        } else {
            interpolate(lane, rel_f64, base)
        };
        let last = (composition.duration_in_frames - 1).max(0) as f64;
        return (seconds * composition.fps).clamp(0.0, last) - local as f64;
    }
    let inner_fps = source_fps.unwrap_or(composition.fps);
    let ratio =
        if scene.fps.is_finite() && scene.fps > 0.0 && inner_fps.is_finite() && inner_fps > 0.0 {
            inner_fps / scene.fps
        } else {
            1.0
        };
    let eff_speed = if speed.is_finite() && *speed > 0.0 {
        *speed
    } else {
        1.0
    };
    scene.subframe_offset * eff_speed * ratio
}

/// The last nested time a composition can show: its final frame, in seconds.
pub fn nested_duration_seconds(composition: &Composition) -> f64 {
    if composition.duration_in_frames <= 1 || !composition.fps.is_finite() || composition.fps <= 0.0
    {
        return 0.0;
    }
    (composition.duration_in_frames - 1) as f64 / composition.fps
}

/// The natural nested time (in seconds) that composition layer `layer` shows at timeline `frame`
/// without remapping, clamped to the layer's span and the nested composition's frames. Uses the
/// nested composition's authoritative `fps`, matching [`nested_frame`].
pub fn natural_time_seconds(
    scene_fps: f64,
    layer: &Layer,
    composition: &Composition,
    frame: i64,
) -> Option<f64> {
    if composition.duration_in_frames <= 0 || !composition.fps.is_finite() || composition.fps <= 0.0
    {
        return None;
    }
    let last_layer_frame = layer.from + (layer.duration_in_frames - 1).max(0);
    let clamped_frame = frame.clamp(layer.from, last_layer_frame);
    let relative = clamped_frame - layer.from;
    let natural = natural_frame(layer, composition, relative, scene_fps)?;
    let last_nested = (composition.duration_in_frames - 1).max(0);
    Some(natural.clamp(0, last_nested) as f64 / composition.fps)
}

/// The nested frame shown at `seconds` of remapped time: `floor(seconds * fps)` (a hair of slack so exact frame
/// times land on their frame), held to the composition's frames; a time that is not a number shows the first frame.
pub fn remapped_frame(seconds: f64, composition: &Composition) -> i64 {
    let last = (composition.duration_in_frames - 1).max(0);
    if !seconds.is_finite() {
        return 0;
    }
    let f = (seconds * composition.fps + 1.0e-6).floor();
    if f <= 0.0 {
        0
    } else if f >= last as f64 {
        last
    } else {
        f as i64
    }
}

/// The canvas `composition`, of `size` (the layer's composition pixels), is drawn at inside `scene` for `layer` at
/// `frame`.
pub fn nested_canvas(
    scene: &Scene,
    project: &Project,
    layer: &Layer,
    composition: &Composition,
    size: (f64, f64),
    frame: i64,
) -> (f64, f64) {
    let base = if scene.unscaled() {
        size
    } else {
        let (sx, sy, _) = scene.scale();
        (
            (size.0 * sx).round().max(2.0),
            (size.1 * sy).round().max(2.0),
        )
    };
    let shown = magnification(scene, layer, base, frame);
    if shown.is_nan() || shown <= MAGNIFIED || !draws_vectors(project, composition) {
        return base;
    }
    let stepped = ((shown.log2() * STEPS_PER_OCTAVE).ceil() / STEPS_PER_OCTAVE).exp2();
    let by_side = MAX_NESTED_CANVAS / base.0.max(base.1).max(1.0);
    let by_area =
        (MAX_NESTED_AREA * scene.canvas.0 * scene.canvas.1 / (base.0 * base.1).max(1.0)).sqrt();
    let scale = stepped.min(by_side).min(by_area);
    if scale.is_nan() || scale <= 1.0 {
        return base;
    }
    (
        (base.0 * scale).round().max(2.0),
        (base.1 * scale).round().max(2.0),
    )
}

/// How many parent-canvas pixels one pixel of a `picture`-sized nested composition covers at most, along either of its
/// axes, where `layer` places it at `frame` (its box fills with the picture, stretched).
pub fn magnification(scene: &Scene, layer: &Layer, picture: (f64, f64), frame: i64) -> f64 {
    if let Some(t) = scene.neutral_transform(&layer.id) {
        let (sx, sy, _) = scene.scale();
        let along_x = (t.width * sx) / picture.0.max(1.0);
        let along_y = (t.height * sy) / picture.1.max(1.0);
        let m = along_x.max(along_y);
        return if m.is_finite() { m } else { 1.0 };
    }
    let world = graph::world_affine_of(
        scene,
        &layer.id,
        layer_node(scene, layer),
        scene.frame_time(frame),
        scene.fps,
    );
    let a = scene.affine_to_canvas(world.affine);
    let along_x = a.a.hypot(a.b) / picture.0.max(1.0);
    let along_y = a.c.hypot(a.d) / picture.1.max(1.0);
    let m = along_x.max(along_y);
    if m.is_finite() { m } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;

    fn project(layer_extra: &str, keyframes: &str) -> Project {
        project_with(
            (128.0, 72.0),
            &composition("sub", "", ""),
            layer_extra,
            keyframes,
        )
    }

    /// The nested composition `id` (24 fps, 128x72, 48 frames) with its tracks and items as JSON.
    fn composition(id: &str, tracks: &str, items: &str) -> String {
        format!(
            r#"{{
              "id": "{id}", "name": "sub", "fps": 24, "width": 128, "height": 72, "durationInFrames": 48,
              "tracks": [{tracks}], "items": [{items}], "transitions": [], "keyframes": []
            }}"#
        )
    }

    /// The test project: the composition layer `c` with its box at `box_size`, and `compositions` (JSON).
    fn project_with(
        box_size: (f64, f64),
        compositions: &str,
        layer_extra: &str,
        keyframes: &str,
    ) -> Project {
        let (width, height) = box_size;
        let json = format!(
            r##"{{
              "schemaVersion": "{schema}",
              "metadata": {{"width": 256, "height": 144, "fps": 30}},
              "timeline": {{
                "tracks": [{{"id": "t", "name": "t", "kind": "video", "order": 0, "items": []}}],
                "items": [{{
                  "id": "c", "type": "composition", "trackId": "t", "compositionId": "sub",
                  "from": 10, "durationInFrames": 90, "compositionWidth": 128, "compositionHeight": 72,
                  "sourceStart": 4, "speed": 1,
                  "transform": {{"x": 0, "y": 0, "width": {width}, "height": {height}, "rotation": 0, "opacity": 1}}
                  {layer_extra}
                }}],
                "transitions": [],
                "keyframes": [{keyframes}],
                "compositions": [{compositions}]
              }}
            }}"##,
            schema = crate::project::SCHEMA_VERSION
        );
        Project::parse(&json).unwrap_or_else(|e| panic!("{}", e.0))
    }

    fn shown(p: &Project, frame: i64) -> Option<i64> {
        let root = Scene::root(p);
        root.inside(p, &p.layers()[0], frame)
            .map(|(_, local)| local)
    }

    #[test]
    fn without_time_remap_the_nested_frame_is_the_timed_one_and_vanishes_past_the_end() {
        let p = project("", "");
        assert_eq!(shown(&p, 10), Some(4));
        // 30 fps parent, 24 fps nested: 30 parent frames are 24 nested frames.
        assert_eq!(shown(&p, 40), Some(4 + 24));
        assert_eq!(
            shown(&p, 10 + 55),
            None,
            "past the nested composition's 48 frames"
        );
    }

    #[test]
    fn a_static_time_remap_freezes_on_its_frame_and_ignores_source_start_and_speed() {
        let p = project(r#", "timeRemap": 0.5"#, "");
        for frame in [10, 30, 99] {
            assert_eq!(shown(&p, frame), Some(12), "0.5 s at 24 fps is frame 12");
        }
    }

    #[test]
    fn a_time_remap_lane_hits_its_boundary_frames_and_holds_before_and_after() {
        let lane = r#"{"itemId": "c", "lanes": [{"property": "timeRemap", "keyframes": [
            {"id": "a", "frame": 0, "value": 0, "easing": "linear"},
            {"id": "b", "frame": 48, "value": 2, "easing": "linear"}]}]}"#;
        let p = project("", lane);
        // Relative frame 0 is the first key: the nested first frame.
        assert_eq!(shown(&p, 10), Some(0));
        // Relative frame 24 is halfway: 1 s, nested frame 24 exactly (no off-by-one from float error).
        assert_eq!(shown(&p, 34), Some(24));
        // Relative frame 47: 47/48 * 2 s = 1.9583 s = 47.0 nested frames.
        assert_eq!(shown(&p, 57), Some(47));
        // At and after the last key the remap holds 2 s = frame 48, past the end: the last frame, 47.
        assert_eq!(shown(&p, 58), Some(47));
        assert_eq!(shown(&p, 99), Some(47));
    }

    #[test]
    fn remapped_times_outside_the_composition_freeze_on_its_first_and_last_frames() {
        let p = project("", "");
        let comp = &p.compositions["sub"];
        assert_eq!(remapped_frame(-1.0, comp), 0);
        assert_eq!(remapped_frame(0.0, comp), 0);
        assert_eq!(remapped_frame(1.0 / 24.0, comp), 1);
        assert_eq!(remapped_frame(47.0 / 24.0, comp), 47);
        assert_eq!(
            remapped_frame(2.0, comp),
            47,
            "exactly the duration is past the last frame"
        );
        assert_eq!(remapped_frame(1.0e12, comp), 47);
        assert_eq!(remapped_frame(f64::NAN, comp), 0);
    }

    #[test]
    fn natural_time_uses_composition_fps_when_source_fps_differs() {
        // Parent is 60 fps, nested composition is 24 fps (duration 240 frames = 10 s), but clip has sourceFps = 48.
        let json = format!(
            r##"{{
              "schemaVersion": "{schema}",
              "metadata": {{"width": 256, "height": 144, "fps": 60}},
              "timeline": {{
                "tracks": [{{"id": "t", "name": "t", "kind": "video", "order": 0, "items": []}}],
                "items": [{{
                  "id": "c", "type": "composition", "trackId": "t", "compositionId": "sub",
                  "from": 100, "durationInFrames": 120, "compositionWidth": 128, "compositionHeight": 72,
                  "sourceStart": 12, "sourceFps": 48, "speed": 1,
                  "transform": {{"x": 0, "y": 0, "width": 128, "height": 72, "rotation": 0, "opacity": 1}}
                }}],
                "transitions": [],
                "keyframes": [],
                "compositions": [{{
                  "id": "sub", "name": "sub", "fps": 24, "width": 128, "height": 72, "durationInFrames": 240,
                  "tracks": [], "items": [], "transitions": [], "keyframes": []
                }}]
              }}
            }}"##,
            schema = crate::project::SCHEMA_VERSION
        );
        let p = Project::parse(&json).unwrap_or_else(|e| panic!("{}", e.0));
        let layer = &p.layers()[0];
        let comp = &p.compositions["sub"];
        // At frame 160 (60 parent frames at 60 fps = 1 s => 48 frames at source_fps 48; + sourceStart 12 = frame 60).
        // Nested frame 60 at composition fps 24 is 2.5 s (NOT 60 / 48 = 1.25 s).
        let natural_sec = natural_time_seconds(p.fps, layer, comp, 160).expect("natural time");
        assert!((natural_sec - 2.5).abs() < 1e-9, "got {natural_sec}");
        let unremapped_frame = shown(&p, 160).expect("unremapped frame");
        assert_eq!(unremapped_frame, 60);
        assert_eq!(
            remapped_frame(natural_sec, comp),
            unremapped_frame,
            "enabling time remap at natural_time_seconds must hold the exact same nested frame"
        );
    }

    #[test]
    fn a_magnified_vector_precomp_draws_larger_within_limits_and_others_keep_their_canvas() {
        let canvas = |p: &Project| {
            Scene::root(p)
                .inside(p, &p.layers()[0], 10)
                .unwrap()
                .0
                .canvas
        };
        let base = (128.0, 72.0);
        assert_eq!(
            canvas(&scaled(base, Inside::Shape)),
            base,
            "shown at 100 %: drawn as before"
        );
        // Shown at 300 %: drawn at the quarter octave above, 2^(7/4) = 3.364.
        let s = 2f64.powf(1.75);
        let shown = (384.0, 216.0);
        assert_eq!(
            canvas(&scaled(shown, Inside::Shape)),
            ((128.0 * s).round(), (72.0 * s).round())
        );
        // A composition reaching a shape only through a composition it nests is still vector art.
        assert_eq!(
            canvas(&scaled(shown, Inside::NestedShape)),
            canvas(&scaled(shown, Inside::Shape))
        );
        // Pictures only (here nothing at all): sharper rasterization buys nothing, so it is drawn as before.
        assert_eq!(canvas(&scaled(shown, Inside::Nothing)), base);
        // 1.3 rounds up to the next quarter octave, 2^(2/4) = 1.414.
        assert_eq!(
            canvas(&scaled((128.0 * 1.3, 72.0 * 1.3), Inside::Shape)),
            ((128.0 * 2f64.sqrt()).round(), (72.0 * 2f64.sqrt()).round())
        );
        // Held to 4x the 256x144 parent's area: 512x288, a 4x scale on each side of the 128x72 precomp.
        assert_eq!(
            canvas(&scaled((128.0 * 40.0, 72.0 * 40.0), Inside::Shape)),
            (512.0, 288.0)
        );
        assert_eq!(
            canvas(&scaled((64.0, 36.0), Inside::Shape)),
            base,
            "shown at 50 %: drawn as before"
        );
    }

    enum Inside {
        Nothing,
        Shape,
        NestedShape,
    }

    /// The test project with its composition layer's box set to `box_size`, the nested composition holding `inside`.
    fn scaled(box_size: (f64, f64), inside: Inside) -> Project {
        let track = r#"{"id": "st", "name": "st", "kind": "video", "order": 0, "items": []}"#;
        let shape = r##"{"id": "dot", "type": "shape", "trackId": "st", "from": 0,
            "durationInFrames": 48, "shapeType": "circle", "fillColor": "#ffffff",
            "transform": {"x": 0, "y": 0, "width": 40, "height": 40, "rotation": 0, "opacity": 1}}"##;
        let compositions = match inside {
            Inside::Nothing => composition("sub", "", ""),
            Inside::Shape => composition("sub", track, shape),
            Inside::NestedShape => {
                let inner = r#"{"id": "inner", "type": "composition",
                    "trackId": "st", "compositionId": "leaf", "from": 0, "durationInFrames": 48,
                    "compositionWidth": 64, "compositionHeight": 36,
                    "transform": {"x": 0, "y": 0, "width": 64, "height": 36, "rotation": 0, "opacity": 1}}"#;
                let (sub, leaf) = (
                    composition("sub", track, inner),
                    composition("leaf", track, shape),
                );
                format!("{sub}, {leaf}")
            }
        };
        project_with(box_size, &compositions, "", "")
    }
}
