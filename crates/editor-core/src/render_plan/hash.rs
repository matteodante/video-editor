use super::builder::DependencyMemo;
use super::sha256::Sha256;
use crate::effects::{Effect, Param};
use crate::graph::{Binding, Reference};
use crate::keyframes::{Easing, ItemKeyframes, KeyframeLane, UnifiedKeyframe};
use crate::motion::{
    MotionAnimationLayer, MotionLayerBlendMode, MotionModifier, MotionModifierKind,
};
use crate::pin::CornerPin;
use crate::project::{
    ClipLook, Content, EmbeddedAudio, LayerStyle, MaskBooleanMode, MaskLayer, MaskShapeKind,
    MotionBlurSpec, Project, ShadowPiece, ShadowRange, StabilizationSettings, Timeline,
    Transform3D, TriangleDirection,
};
use crate::shape::ShapeStyle;
use crate::subtitle::SubtitleSegment;
use crate::text::TextStyle;
use crate::timeline::motion_blur::SmoothSlowMotion;
use crate::transforms::{CropSettings, TransformOverride, TransformProperties};
use crate::transitions::Timing as TransitionTiming;
use editor_types::layer::StrokePosition;
use editor_types::property::PropertyValue;
use editor_types::text::{StrokeCap, StrokeJoin};
use std::collections::HashSet;

/// An opaque box hashes as it did before backgrounds carried alpha, so opaque titles keep their cache keys.
fn hash_text_background(h: &mut Sha256, background: Option<[u8; 4]>) {
    match background {
        Some([r, g, b, 255]) => {
            h.u8(1);
            h.bytes(&[r, g, b]);
        }
        Some(rgba) => {
            h.u8(2);
            h.bytes(&rgba);
        }
        None => h.u8(0),
    }
}

pub(super) fn hash_transition_timing(h: &mut Sha256, timing: TransitionTiming) {
    match timing {
        TransitionTiming::Linear => h.u8(0),
        TransitionTiming::EaseIn => h.u8(1),
        TransitionTiming::EaseOut => h.u8(2),
        TransitionTiming::EaseInOut => h.u8(3),
        TransitionTiming::CubicBezier(b) => {
            h.u8(4);
            if let Some(b) = b {
                h.u8(1);
                h.f64_le(b.x1);
                h.f64_le(b.y1);
                h.f64_le(b.x2);
                h.f64_le(b.y2);
            } else {
                h.u8(0);
            }
        }
    }
}

enum HashStep<'a> {
    Parent(Option<&'a Binding>),
    Deps(&'a ItemKeyframes),
    DepList {
        deps: Vec<String>,
        next: usize,
        reads_content: bool,
    },
}

fn hash_dependency_graph<'a>(
    h: &mut Sha256,
    timeline: &'a Timeline,
    visited: &mut HashSet<String>,
    memo: &DependencyMemo,
    mut stack: Vec<HashStep<'a>>,
) {
    while let Some(step) = stack.pop() {
        match step {
            HashStep::Parent(binding) => {
                let Some(b) = binding else {
                    h.u8(0);
                    continue;
                };
                h.u8(1);
                h.option_str(b.parent.as_deref());
                hash_reference(h, b.parent_reference.as_ref());
                hash_reference(h, Some(&b.child_local));
                hash_reference(h, Some(&b.child_world));
                if let Some(pid) = b.parent.as_deref()
                    && visited.insert(pid.to_owned())
                {
                    if let Some(pl) = timeline.layer(pid) {
                        h.u8(2);
                        h.i64_le(pl.from);
                        hash_transform_props(h, pl.transform.as_ref());
                        hash_transform_override(h, pl.live.as_ref());
                        hash_motion_layers(h, &pl.motion_layers);
                        hash_motion_modifiers(h, &pl.motion_modifiers);
                        stack.push(HashStep::Parent(pl.parent.as_ref()));
                        if let Some(kf) = timeline.keyframes(&pl.id) {
                            h.u8(1);
                            hash_item_keyframes(h, kf);
                            stack.push(HashStep::Deps(kf));
                        } else {
                            h.u8(0);
                        }
                    } else if let Some(c) = timeline.controller(pid) {
                        h.u8(3);
                        h.i64_le(c.from);
                        hash_transform_props(h, c.transform.as_ref());
                        hash_transform_override(h, c.live.as_ref());
                        hash_motion_layers(h, &c.motion_layers);
                        hash_motion_modifiers(h, &c.motion_modifiers);
                        stack.push(HashStep::Parent(c.parent.as_ref()));
                        if let Some(kf) = timeline.keyframes(&c.id) {
                            h.u8(1);
                            hash_item_keyframes(h, kf);
                            stack.push(HashStep::Deps(kf));
                        } else {
                            h.u8(0);
                        }
                    } else if let Some(m) = timeline.mask(pid) {
                        h.u8(4);
                        h.i64_le(m.from);
                        hash_transform_props(h, m.transform.as_ref());
                        hash_transform_override(h, m.live.as_ref());
                        hash_motion_layers(h, &m.motion_layers);
                        hash_motion_modifiers(h, &m.motion_modifiers);
                        stack.push(HashStep::Parent(m.parent.as_ref()));
                        if let Some(kf) = timeline.keyframes(&m.id) {
                            h.u8(1);
                            hash_item_keyframes(h, kf);
                            stack.push(HashStep::Deps(kf));
                        } else {
                            h.u8(0);
                        }
                    } else {
                        h.u8(0);
                    }
                }
            }
            HashStep::Deps(kf) => {
                let mut deps: Vec<String> = Vec::new();
                for l in &kf.links {
                    if l.enabled {
                        deps.push(l.source_item.clone());
                    }
                }
                let mut dynamic = false;
                for e in kf.expressions.iter().filter(|e| e.enabled) {
                    let references = e.references();
                    if references.dynamic {
                        // It may read any item: the timeline's digest covers them all.
                        h.u8(5);
                        h.bytes(&memo.timeline(timeline));
                        dynamic = true;
                        break;
                    }
                    for (comp, item_id) in &references.items {
                        if comp.is_none() {
                            deps.push(item_id.clone());
                        }
                    }
                }
                if dynamic {
                    continue;
                }
                deps.sort();
                deps.dedup();
                h.u64_le(deps.len() as u64);
                if !deps.is_empty() {
                    stack.push(HashStep::DepList {
                        deps,
                        next: 0,
                        reads_content: reads_content(kf),
                    });
                }
            }
            HashStep::DepList {
                deps,
                mut next,
                reads_content,
            } => {
                while let Some(dep_id) = deps.get(next) {
                    next += 1;
                    h.str(dep_id);
                    if !visited.insert(dep_id.clone()) {
                        h.u8(0);
                        continue;
                    }
                    if let Some(pl) = timeline.layer(dep_id) {
                        h.u8(1);
                        h.i64_le(pl.from);
                        h.i64_le(pl.duration_in_frames);
                        hash_transform_props(h, pl.transform.as_ref());
                        hash_transform_override(h, pl.live.as_ref());
                        hash_motion_layers(h, &pl.motion_layers);
                        hash_motion_modifiers(h, &pl.motion_modifiers);
                        hash_effects(h, &pl.effects);
                        if reads_content {
                            hash_expression_inputs(h, &pl.content);
                        }
                        let dkf = timeline.keyframes(&pl.id);
                        if let Some(dkf) = dkf {
                            h.u8(1);
                            hash_item_keyframes(h, dkf);
                        } else {
                            h.u8(0);
                        }
                        if next < deps.len() {
                            stack.push(HashStep::DepList {
                                deps,
                                next,
                                reads_content,
                            });
                        }
                        stack.push(HashStep::Parent(pl.parent.as_ref()));
                        if let Some(dkf) = dkf {
                            stack.push(HashStep::Deps(dkf));
                        }
                        break;
                    } else if let Some(c) = timeline.controller(dep_id) {
                        h.u8(2);
                        h.i64_le(c.from);
                        h.i64_le(c.duration_in_frames);
                        hash_transform_props(h, c.transform.as_ref());
                        hash_transform_override(h, c.live.as_ref());
                        hash_motion_layers(h, &c.motion_layers);
                        hash_motion_modifiers(h, &c.motion_modifiers);
                        let dkf = timeline.keyframes(&c.id);
                        if let Some(dkf) = dkf {
                            h.u8(1);
                            hash_item_keyframes(h, dkf);
                        } else {
                            h.u8(0);
                        }
                        if next < deps.len() {
                            stack.push(HashStep::DepList {
                                deps,
                                next,
                                reads_content,
                            });
                        }
                        stack.push(HashStep::Parent(c.parent.as_ref()));
                        if let Some(dkf) = dkf {
                            stack.push(HashStep::Deps(dkf));
                        }
                        break;
                    } else if let Some(m) = timeline.mask(dep_id) {
                        h.u8(3);
                        h.i64_le(m.from);
                        h.i64_le(m.duration_in_frames);
                        hash_transform_props(h, m.transform.as_ref());
                        hash_transform_override(h, m.live.as_ref());
                        hash_motion_layers(h, &m.motion_layers);
                        hash_motion_modifiers(h, &m.motion_modifiers);
                        let dkf = timeline.keyframes(&m.id);
                        if let Some(dkf) = dkf {
                            h.u8(1);
                            hash_item_keyframes(h, dkf);
                        } else {
                            h.u8(0);
                        }
                        if next < deps.len() {
                            stack.push(HashStep::DepList {
                                deps,
                                next,
                                reads_content,
                            });
                        }
                        stack.push(HashStep::Parent(m.parent.as_ref()));
                        if let Some(dkf) = dkf {
                            stack.push(HashStep::Deps(dkf));
                        }
                        break;
                    } else {
                        h.u8(4);
                    }
                }
            }
        }
    }
}

pub(super) fn hash_parent_chain(
    h: &mut Sha256,
    timeline: &Timeline,
    binding: Option<&Binding>,
    visited: &mut HashSet<String>,
    memo: &DependencyMemo,
) {
    hash_dependency_graph(h, timeline, visited, memo, vec![HashStep::Parent(binding)]);
}

pub(super) fn hash_reference(h: &mut Sha256, r: Option<&Reference>) {
    let Some(r) = r else {
        h.u8(0);
        return;
    };
    h.u8(1);
    h.f64_le(r.x);
    h.f64_le(r.y);
    h.f64_le(r.width);
    h.f64_le(r.height);
    h.f64_le(r.rotation);
    h.f64_le(r.anchor_x);
    h.f64_le(r.anchor_y);
    h.bool(r.flip_horizontal);
    h.bool(r.flip_vertical);
}

pub(super) fn hash_mask_layer(
    h: &mut Sha256,
    timeline: &Timeline,
    m: &MaskLayer,
    memo: &DependencyMemo,
) {
    h.str(&m.id);
    h.i64_le(m.from);
    h.i64_le(m.duration_in_frames);
    h.bool(m.clip);
    h.u8(match m.boolean_mode {
        MaskBooleanMode::Add => 0,
        MaskBooleanMode::Subtract => 1,
        MaskBooleanMode::Intersect => 2,
        MaskBooleanMode::Difference => 3,
    });
    h.f64_le(m.expansion);
    h.bool(m.invert);
    h.f64_le(m.opacity);
    h.f64_le(m.feather);
    h.f64_le(m.corner_radius);
    h.bool(m.aspect_locked);
    hash_mask_shape_kind(h, &m.shape);
    hash_transform_props(h, m.transform.as_ref());
    hash_transform_override(h, m.live.as_ref());
    hash_motion_layers(h, &m.motion_layers);
    hash_motion_modifiers(h, &m.motion_modifiers);
    if let Some(verts) = &m.live_path_vertices {
        h.u8(1);
        h.u64_le(verts.len() as u64);
        for v in verts {
            h.f64_le(v.position[0]);
            h.f64_le(v.position[1]);
            h.f64_le(v.in_handle[0]);
            h.f64_le(v.in_handle[1]);
            h.f64_le(v.out_handle[0]);
            h.f64_le(v.out_handle[1]);
        }
    } else {
        h.u8(0);
    }
    if let Some(kf) = timeline.keyframes(&m.id) {
        h.u8(1);
        hash_item_keyframes(h, kf);
        let mut dep_visited = HashSet::new();
        dep_visited.insert(m.id.clone());
        hash_item_dependencies(h, timeline, kf, &mut dep_visited, memo);
    } else {
        h.u8(0);
    }
    let mut visited = HashSet::new();
    hash_parent_chain(h, timeline, m.parent.as_ref(), &mut visited, memo);
}

fn hash_mask_shape_kind(h: &mut Sha256, shape: &MaskShapeKind) {
    match shape {
        MaskShapeKind::Rectangle => h.u8(0),
        MaskShapeKind::Ellipse => h.u8(1),
        MaskShapeKind::Circle => h.u8(2),
        MaskShapeKind::Triangle(d) => {
            h.u8(3);
            h.u8(match d {
                TriangleDirection::Up => 0,
                TriangleDirection::Down => 1,
                TriangleDirection::Left => 2,
                TriangleDirection::Right => 3,
            });
        }
        MaskShapeKind::Star {
            points,
            inner_radius,
        } => {
            h.u8(4);
            h.f64_le(*points);
            h.f64_le(*inner_radius);
        }
        MaskShapeKind::Polygon { points } => {
            h.u8(5);
            h.f64_le(*points);
        }
        MaskShapeKind::Heart => h.u8(6),
        MaskShapeKind::Path(verts) => {
            h.u8(7);
            h.u64_le(verts.len() as u64);
            for v in verts {
                h.f64_le(v.position[0]);
                h.f64_le(v.position[1]);
                h.f64_le(v.in_handle[0]);
                h.f64_le(v.in_handle[1]);
                h.f64_le(v.out_handle[0]);
                h.f64_le(v.out_handle[1]);
            }
        }
    }
}

pub(super) fn hash_transform_props(h: &mut Sha256, t: Option<&TransformProperties>) {
    let Some(t) = t else {
        h.u8(0);
        return;
    };
    h.u8(1);
    h.option_f64(t.x);
    h.option_f64(t.y);
    h.option_f64(t.width);
    h.option_f64(t.height);
    h.option_f64(t.rotation);
    h.option_f64(t.opacity);
    h.option_f64(t.anchor_x);
    h.option_f64(t.anchor_y);
    h.option_f64(t.corner_radius);
    h.bool(t.flip_horizontal);
    h.bool(t.flip_vertical);
    h.bool(t.aspect_ratio_locked.unwrap_or(true));
}

pub(super) fn hash_transform_3d(h: &mut Sha256, t: &Transform3D) {
    h.bool(t.is_3d);
    for arr in [t.position, t.scale, t.anchor, t.rotation, t.orientation] {
        for v in arr {
            h.f64_le(v);
        }
    }
}

pub(super) fn hash_crop(h: &mut Sha256, c: Option<&CropSettings>) {
    let Some(c) = c else {
        h.u8(0);
        return;
    };
    h.u8(1);
    h.option_f64(c.left);
    h.option_f64(c.right);
    h.option_f64(c.top);
    h.option_f64(c.bottom);
    h.option_f64(c.softness);
}

pub(super) fn hash_pin(h: &mut Sha256, p: Option<&CornerPin>) {
    let Some(p) = p else {
        h.u8(0);
        return;
    };
    h.u8(1);
    for pt in [p.top_left, p.top_right, p.bottom_right, p.bottom_left] {
        h.f64_le(pt[0]);
        h.f64_le(pt[1]);
    }
    h.option_f64(p.reference[0]);
    h.option_f64(p.reference[1]);
}

pub(super) fn hash_transform_override(h: &mut Sha256, o: Option<&TransformOverride>) {
    let Some(o) = o else {
        h.u8(0);
        return;
    };
    h.u8(1);
    h.option_f64(o.x);
    h.option_f64(o.y);
    h.option_f64(o.width);
    h.option_f64(o.height);
    h.option_f64(o.rotation);
    h.option_f64(o.opacity);
    h.option_f64(o.anchor_x);
    h.option_f64(o.anchor_y);
    h.option_f64(o.corner_radius);
}

pub(super) fn hash_item_keyframes(h: &mut Sha256, kf: &ItemKeyframes) {
    let mut lanes: Vec<&KeyframeLane> = kf.lanes.iter().collect();
    lanes.sort_by(|a, b| a.property.cmp(&b.property));
    h.u64_le(lanes.len() as u64);
    for lane in lanes {
        h.str(&format!("{:?}", lane.property));
        h.u64_le(lane.keyframes.len() as u64);
        for k in &lane.keyframes {
            hash_unified_keyframe(h, k);
        }
    }
    h.u64_le(kf.links.len() as u64);
    for l in &kf.links {
        h.str(&format!("{:?}", l.target));
        h.str(&l.source_item);
        h.option_str(l.source.as_ref().map(|p| format!("{p:?}")).as_deref());
        h.bool(l.enabled);
        h.f64_le(l.offset);
    }
    h.u64_le(kf.expressions.len() as u64);
    for e in &kf.expressions {
        h.str(&format!("{:?}", e.target));
        h.str(e.source());
        // Keys of 0.1.11 expressions (and of items with none) stay what they were.
        if e.language() == crate::graph::Language::AfterEffects {
            h.tag(b"ae");
        }
        h.bool(e.enabled);
    }
    if !kf.controls.is_empty() {
        h.tag(b"controls");
        h.u64_le(kf.controls.len() as u64);
        for c in &kf.controls {
            h.str(&c.id);
            h.str(&c.name);
            h.str(c.kind.key());
            hash_property_value(h, &c.value);
        }
    }
}

/// Whether an item runs an After Effects expression, which can read other layers' content (text,
/// shape colours); 0.1.11 expressions read only transforms.
fn reads_content(kf: &ItemKeyframes) -> bool {
    kf.expressions
        .iter()
        .any(|e| e.enabled && e.language() == crate::graph::Language::AfterEffects)
}

pub(super) fn hash_item_dependencies(
    h: &mut Sha256,
    timeline: &Timeline,
    kf: &ItemKeyframes,
    visited: &mut HashSet<String>,
    memo: &DependencyMemo,
) {
    hash_dependency_graph(h, timeline, visited, memo, vec![HashStep::Deps(kf)]);
}

/// The content an expression can read from another layer: its text (`sourceRectAtTime`,
/// `text.sourceText`) and its shape colours.
pub(super) fn hash_expression_inputs(h: &mut Sha256, content: &Content) {
    match content {
        Content::Text(style) => {
            h.u8(1);
            hash_text_style(h, style);
        }
        Content::Shape(style) => {
            h.u8(2);
            hash_shape_style(h, style);
        }
        _ => h.u8(0),
    }
}

/// Hashes what a layer's expressions read outside its own composition (`comp("c").layer(..)`),
/// following links and expressions through its composition. A dynamic lookup may read any layer
/// of any composition, so it hashes them all.
pub(super) fn hash_foreign_reads(
    h: &mut Sha256,
    project: &Project,
    timeline: &Timeline,
    id: &str,
    memo: &DependencyMemo,
) {
    let mut seen = HashSet::new();
    let mut queue = vec![id.to_string()];
    let mut foreign: Vec<(String, String)> = Vec::new();
    let mut dynamic = false;
    while let Some(item) = queue.pop() {
        if !seen.insert(item.clone()) {
            continue;
        }
        let Some(k) = timeline.keyframes(&item) else {
            continue;
        };
        queue.extend(
            k.links
                .iter()
                .filter(|l| l.enabled)
                .map(|l| l.source_item.clone()),
        );
        for e in k.expressions.iter().filter(|e| e.enabled) {
            let references = e.references();
            dynamic |= references.dynamic;
            for (comp, target) in &references.items {
                match comp {
                    None => queue.push(target.clone()),
                    Some(comp) => foreign.push((comp.clone(), target.clone())),
                }
            }
        }
    }
    if dynamic {
        h.tag(b"foreign-any");
        h.bytes(&memo.compositions(project));
        return;
    }
    if foreign.is_empty() {
        // Keys of layers that read no other composition stay what they were.
        return;
    }
    foreign.sort();
    foreign.dedup();
    h.tag(b"foreign");
    h.u64_le(foreign.len() as u64);
    for (comp_id, target) in foreign {
        h.str(&comp_id);
        h.str(&target);
        match project.compositions.get(&comp_id) {
            Some(comp) => hash_read_layer(h, &comp.timeline, &target, memo),
            None => h.u8(0),
        }
    }
}

fn hash_read_layer(h: &mut Sha256, timeline: &Timeline, id: &str, memo: &DependencyMemo) {
    let Some(layer) = timeline.layer(id) else {
        h.u8(0);
        return;
    };
    h.u8(1);
    h.str(&layer.id);
    h.i64_le(layer.from);
    h.i64_le(layer.duration_in_frames);
    hash_transform_props(h, layer.transform.as_ref());
    hash_effects(h, &layer.effects);
    hash_expression_inputs(h, &layer.content);
    match timeline.keyframes(id) {
        Some(k) => {
            h.u8(1);
            hash_item_keyframes(h, k);
            let mut visited = HashSet::from([id.to_string()]);
            hash_item_dependencies(h, timeline, k, &mut visited, memo);
        }
        None => h.u8(0),
    }
}

fn hash_unified_keyframe(h: &mut Sha256, k: &UnifiedKeyframe) {
    h.f64_le(k.frame);
    hash_property_value(h, &k.value);
    hash_keyframe_timing(h, k);
}

fn hash_property_value(h: &mut Sha256, value: &PropertyValue) {
    match value {
        PropertyValue::Scalar(n) => {
            h.u8(0);
            h.f64_le(*n);
        }
        PropertyValue::Vec2(v) => {
            h.u8(1);
            h.f64_le(v[0]);
            h.f64_le(v[1]);
        }
        PropertyValue::Vec3(v) => {
            h.u8(2);
            h.f64_le(v[0]);
            h.f64_le(v[1]);
            h.f64_le(v[2]);
        }
        PropertyValue::ColorRgba(c) => {
            h.u8(3);
            for comp in c {
                h.f64_le(f64::from(*comp));
            }
        }
        PropertyValue::Path(verts) => {
            h.u8(4);
            h.u64_le(verts.len() as u64);
            for v in verts {
                h.f64_le(v.position[0]);
                h.f64_le(v.position[1]);
                h.f64_le(v.in_handle[0]);
                h.f64_le(v.in_handle[1]);
                h.f64_le(v.out_handle[0]);
                h.f64_le(v.out_handle[1]);
            }
        }
        PropertyValue::Bool(b) => {
            h.u8(5);
            h.bool(*b);
        }
        PropertyValue::Enum(s) => {
            h.u8(6);
            h.str(s);
        }
        PropertyValue::Text(s) => {
            h.u8(7);
            h.str(s);
        }
    }
}

fn hash_keyframe_timing(h: &mut Sha256, k: &UnifiedKeyframe) {
    h.u8(match k.easing {
        Easing::Linear => 0,
        Easing::EaseIn => 1,
        Easing::EaseOut => 2,
        Easing::EaseInOut => 3,
        Easing::Hold => 4,
        Easing::CubicBezier => 5,
        Easing::Spring => 6,
    });
    if let Some(cfg) = k.config {
        h.u8(1);
        if let Some(b) = cfg.bezier {
            h.u8(1);
            h.f64_le(b.x1);
            h.f64_le(b.y1);
            h.f64_le(b.x2);
            h.f64_le(b.y2);
        } else {
            h.u8(0);
        }
        if let Some(s) = cfg.spring {
            h.u8(1);
            h.f64_le(s.tension);
            h.f64_le(s.friction);
            h.f64_le(s.mass);
        } else {
            h.u8(0);
        }
    } else {
        h.u8(0);
    }
    for handle in [k.ease_in, k.ease_out] {
        if let Some(th) = handle {
            h.u8(1);
            h.option_f64(th.speed);
            h.option_f64(th.influence);
        } else {
            h.u8(0);
        }
    }
    if let Some(sp) = k.spatial {
        h.u8(1);
        for tangent in [sp.in_tangent, sp.out_tangent] {
            if let Some(t) = tangent {
                h.u8(1);
                h.f64_le(t[0]);
                h.f64_le(t[1]);
            } else {
                h.u8(0);
            }
        }
    } else {
        h.u8(0);
    }
}

pub(super) fn hash_motion_layers(h: &mut Sha256, layers: &[MotionAnimationLayer]) {
    h.u64_le(layers.len() as u64);
    for ml in layers {
        h.bool(ml.enabled);
        h.u64_le(ml.tracks.len() as u64);
        for tr in &ml.tracks {
            h.str(&format!("{:?}", tr.property));
            h.u8(match tr.blend {
                MotionLayerBlendMode::Add => 0,
                MotionLayerBlendMode::Multiply => 1,
            });
            h.u64_le(tr.keyframes.len() as u64);
            for k in &tr.keyframes {
                hash_unified_keyframe(h, k);
            }
        }
    }
}

pub(super) fn hash_motion_modifiers(h: &mut Sha256, modifiers: &[MotionModifier]) {
    h.u64_le(modifiers.len() as u64);
    for mm in modifiers {
        h.u8(match mm.kind {
            MotionModifierKind::FloatDrift => 0,
            MotionModifierKind::BreathPulse => 1,
            MotionModifierKind::MicroShake => 2,
            MotionModifierKind::Sway => 3,
            MotionModifierKind::Spin => 4,
        });
        h.bool(mm.enabled);
        h.f64_le(mm.amplitude);
        h.f64_le(mm.frequency);
        h.f64_le(mm.phase_frames);
        h.f64_le(mm.seed);
        h.option_f64(mm.channel_gains.x);
        h.option_f64(mm.channel_gains.y);
        h.option_f64(mm.channel_gains.width);
        h.option_f64(mm.channel_gains.height);
        h.option_f64(mm.channel_gains.rotation);
        h.option_f64(mm.channel_gains.opacity);
    }
}

pub(super) fn hash_effects(h: &mut Sha256, effects: &[Effect]) {
    h.u64_le(effects.len() as u64);
    for e in effects {
        h.str(&e.id);
        h.str(&e.kind);
        h.bool(e.enabled);
        h.u64_le(e.params.len() as u64);
        for (k, v) in &e.params {
            h.str(k);
            match v {
                Param::Number(n) => {
                    h.u8(0);
                    h.f64_le(*n);
                }
                Param::Bool(b) => {
                    h.u8(1);
                    h.bool(*b);
                }
                Param::Text(s) => {
                    h.u8(2);
                    h.str(s);
                }
            }
        }
    }
}

pub(super) fn hash_layer_styles(h: &mut Sha256, styles: &[LayerStyle]) {
    h.u64_le(styles.len() as u64);
    for s in styles {
        h.str(&s.id);
        h.str(s.kind.as_str());
        h.bool(s.enabled);
        h.bytes(&s.color);
        h.bytes(&s.secondary_color);
        h.f64_le(s.opacity);
        h.f64_le(s.angle_deg);
        h.f64_le(s.distance);
        h.f64_le(s.spread_or_choke);
        h.f64_le(s.size);
        h.f64_le(s.soften);
        h.f64_le(s.depth);
        h.f64_le(s.altitude_deg);
        h.u8(match s.stroke_position {
            StrokePosition::Outside => 0,
            StrokePosition::Center => 1,
            StrokePosition::Inside => 2,
        });
    }
}

pub(super) fn hash_text_style(h: &mut Sha256, style: &TextStyle) {
    h.str(&style.text);
    h.f64_le(style.font_size);
    h.str(&style.font_family);
    h.u32_le(u32::from(style.font_weight));
    h.bytes(&style.color);
    h.f64_le(style.letter_spacing);
    h.f64_le(style.line_height);
    h.u8(style.align as u8);
    h.u8(style.vertical as u8);
    h.f64_le(style.padding);
    hash_text_background(h, style.background);
    h.f64_le(style.background_radius);
    h.bool(style.underline);
    match style.stroke {
        Some((w, c)) => {
            h.u8(1);
            h.f64_le(w);
            h.bytes(&c);
        }
        None => h.u8(0),
    }
    if let Some(sh) = style.shadow {
        h.u8(1);
        h.bytes(&sh.color);
        h.f64_le(sh.offset_x);
        h.f64_le(sh.offset_y);
        h.f64_le(sh.blur);
    } else {
        h.u8(0);
    }
    h.u64_le(style.spans.len() as u64);
    for sp in &style.spans {
        h.str(&sp.text);
        h.bytes(&sp.color);
        h.str(&sp.font.family);
        h.u32_le(u32::from(sp.font.weight));
        h.bool(sp.font.italic);
        h.f64_le(sp.font.size);
        h.bool(sp.underline);
        h.bool(sp.own_size);
        h.f64_le(sp.letter_spacing);
    }
    h.bool(style.inline);
    h.bool(style.preset);
    if let Some(motion) = &style.motion {
        h.u8(1);
        h.str(&format!("{motion:?}"));
    } else {
        h.u8(0);
    }
    // Only when present, so a title without them keeps the key it had before animators existed.
    if !style.animators.is_empty() {
        h.str(&format!("{:?}", style.animators));
    }
    if let Some(path) = &style.path {
        h.str(&format!("{path:?}"));
    }
}

pub(super) fn hash_shape_style(h: &mut Sha256, style: &ShapeStyle) {
    hash_mask_shape_kind(h, &style.shape);
    h.f64_le(style.corner_radius);
    h.bool(style.aspect_locked);
    h.bool(style.path_closed);
    h.bool(style.fill_enabled);
    match style.fill_color {
        Some(c) => {
            h.u8(1);
            h.bytes(&c);
        }
        None => h.u8(0),
    }
    if let Some(grad) = style.fill_gradient {
        h.u8(1);
        h.bytes(&grad.start_color);
        h.bytes(&grad.end_color);
        h.f64_le(grad.angle_degrees);
    } else {
        h.u8(0);
    }
    h.bool(style.stroke_enabled);
    match style.stroke_color {
        Some(c) => {
            h.u8(1);
            h.bytes(&c);
        }
        None => h.u8(0),
    }
    h.f64_le(style.stroke_width);
    h.u8(match style.stroke_cap {
        StrokeCap::Butt => 0,
        StrokeCap::Round => 1,
        StrokeCap::Square => 2,
    });
    h.u8(match style.stroke_join {
        StrokeJoin::Miter => 0,
        StrokeJoin::Round => 1,
        StrokeJoin::Bevel => 2,
    });
    h.f64_le(style.stroke_miter_limit);
    h.f64_le(style.trim_start);
    h.f64_le(style.trim_end);
    h.f64_le(style.trim_offset);
    h.f64_le(style.taper_start_width);
    h.f64_le(style.taper_end_width);
    h.f64_le(style.taper_start_length);
    h.f64_le(style.taper_end_length);
    if let Some(verts) = &style.live_path_vertices {
        h.u8(1);
        h.u64_le(verts.len() as u64);
        for v in verts {
            h.f64_le(v.position[0]);
            h.f64_le(v.position[1]);
            h.f64_le(v.in_handle[0]);
            h.f64_le(v.in_handle[1]);
            h.f64_le(v.out_handle[0]);
            h.f64_le(v.out_handle[1]);
        }
    } else {
        h.u8(0);
    }
}

pub(super) fn hash_subtitle(h: &mut Sha256, seg: &SubtitleSegment) {
    h.u64_le(seg.cues.len() as u64);
    for cue in &seg.cues {
        h.f64_le(cue.start_seconds);
        h.f64_le(cue.end_seconds);
        h.str(&cue.text);
    }
    h.str(&seg.font_family);
    h.f64_le(seg.font_size);
    h.u32_le(u32::from(seg.font_weight));
    h.bool(seg.italic);
    h.bool(seg.underline);
    h.bytes(&seg.color);
    hash_text_background(h, seg.background);
    h.f64_le(seg.background_radius);
    h.u8(seg.align as u8);
    h.u8(seg.vertical as u8);
    h.f64_le(seg.line_height);
    h.f64_le(seg.letter_spacing);
    h.f64_le(seg.padding);
    match seg.stroke {
        Some((w, c)) => {
            h.u8(1);
            h.f64_le(w);
            h.bytes(&c);
        }
        None => h.u8(0),
    }
    if let Some(sh) = seg.shadow {
        h.u8(1);
        h.bytes(&sh.color);
        h.f64_le(sh.offset_x);
        h.f64_le(sh.offset_y);
        h.f64_le(sh.blur);
    } else {
        h.u8(0);
    }
}

pub(super) fn hash_embedded_audio(h: &mut Sha256, a: &EmbeddedAudio) {
    h.bool(a.muted);
    h.f64_le(a.volume);
    h.f64_le(a.speed);
    h.bool(a.is_reversed);
    h.f64_le(a.effective_pitch_semitones());
}

pub(super) fn hash_clip_look(h: &mut Sha256, look: Option<&ClipLook>) {
    let Some(l) = look else {
        h.u8(0);
        return;
    };
    h.u8(1);
    h.str(&l.id);
    h.f64_le(l.intensity);
    h.option_str(l.cube.as_deref());
    h.bool(l.blue_fastest);
}

pub(super) fn hash_stabilization(h: &mut Sha256, stab: Option<&StabilizationSettings>) {
    let Some(s) = stab else {
        h.u8(0);
        return;
    };
    h.u8(1);
    h.bool(s.enabled);
    h.str(&s.method);
    for (k, v) in &s.params {
        h.str(k);
        h.f64_le(*v);
    }
    h.f64_le(s.fov);
    h.f64_le(s.horizon_lock_percent);
    h.f64_le(s.horizon_lock_roll);
    h.f64_le(s.adaptive_zoom_seconds);
    h.option_f64(s.framing_x);
    h.option_f64(s.framing_y);
    h.option_str(s.lens_profile.as_deref());
}

pub(super) fn hash_motion_blur(h: &mut Sha256, mb: Option<&MotionBlurSpec>) {
    let Some(m) = mb else {
        h.u8(0);
        return;
    };
    h.u8(1);
    h.f64_le(m.shutter_degrees);
    h.bool(m.high_detail);
    h.bool(m.nearest_edges);
    if let Some(ssm) = m.smooth_slow_motion {
        h.u8(1);
        h.u8(match ssm {
            SmoothSlowMotion::Blend => 0,
            SmoothSlowMotion::OpticalFlow => 1,
        });
    } else {
        h.u8(0);
    }
}

pub(super) fn hash_shadow_piece(h: &mut Sha256, sp: &ShadowPiece) {
    h.str(&sp.job_id);
    h.i64_le(sp.start_frame);
    h.i64_le(sp.frames);
    h.option_str(sp.file_name.as_deref());
    h.option_str(sp.path.as_deref());
}

pub(super) fn hash_shadow_range(h: &mut Sha256, sr: &ShadowRange) {
    h.str(&sr.job_id);
    h.i64_le(sr.start_frame);
    h.i64_le(sr.end_frame);
}

pub(super) fn hash_metadata_value(h: &mut Sha256, val: &crate::project::MetadataValue) {
    use crate::project::MetadataValue;
    match val {
        MetadataValue::Null => h.u8(0),
        MetadataValue::Bool(b) => {
            h.u8(1);
            h.bool(*b);
        }
        MetadataValue::Number(n) => {
            h.u8(2);
            h.f64_le(*n);
        }
        MetadataValue::String(s) => {
            h.u8(3);
            h.str(s);
        }
        MetadataValue::Array(items) => {
            h.u8(4);
            h.u64_le(items.len() as u64);
            for item in items {
                hash_metadata_value(h, item);
            }
        }
        MetadataValue::Object(map) => {
            h.u8(5);
            h.u64_le(map.len() as u64);
            for (k, v) in map {
                h.str(k);
                hash_metadata_value(h, v);
            }
        }
    }
}
