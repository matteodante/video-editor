use std::collections::{HashMap, HashSet};

use crate::expression::{self, Value, js_max};
use crate::keyframes::{ItemKeyframes, interpolate};
use crate::property_registry::PropertyRegistry;
use crate::transforms::{Affine, ResolvedTransform, TransformOverride};
use editor_types::property::{PropertyId, PropertyKind};

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub target: PropertyId,
    pub source_item: String,
    pub source: Option<PropertyId>,
    pub enabled: bool,
    pub offset: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expression {
    pub target: PropertyId,
    pub source: String,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reference {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub parent: Option<String>,
    pub parent_reference: Option<Reference>,
    pub child_local: Reference,
    pub child_world: Reference,
}

#[derive(Clone, Copy)]
pub struct Node<'a> {
    pub from: f64,
    pub base: ResolvedTransform,
    pub keyframes: Option<&'a ItemKeyframes>,
    pub motion_layers: &'a [crate::motion::MotionAnimationLayer],
    pub motion_modifiers: &'a [crate::motion::MotionModifier],
    pub canvas: (f64, f64),
    pub binding: Option<&'a Binding>,
    pub live: Option<&'a TransformOverride>,
}

pub trait Items {
    fn node(&self, id: &str) -> Option<Node<'_>>;
}

pub fn animates(k: &ItemKeyframes) -> bool {
    k.animates() || k.links.iter().any(|l| l.enabled) || k.expressions.iter().any(|e| e.enabled)
}

/// Full world transform of an item in the scene graph.
///
/// `affine` maps centered normalized box coordinates `(u, v) in [-0.5, 0.5]^2`
/// into canvas-centered world coordinates, preserving full 2D shear and parent flips
/// across arbitrarily deep parent chains.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldTransform {
    pub resolved: ResolvedTransform,
    pub affine: Affine,
}

pub fn world(items: &dyn Items, id: &str, frame: f64, fps: f64) -> Option<ResolvedTransform> {
    let node = items.node(id)?;
    Some(world_of(items, id, node, frame, fps))
}

pub fn world_of(
    items: &dyn Items,
    id: &str,
    node: Node<'_>,
    frame: f64,
    fps: f64,
) -> ResolvedTransform {
    world_affine_of(items, id, node, frame, fps).resolved
}

pub fn world_affine(items: &dyn Items, id: &str, frame: f64, fps: f64) -> Option<WorldTransform> {
    let node = items.node(id)?;
    Some(world_affine_of(items, id, node, frame, fps))
}

pub fn world_affine_of(
    items: &dyn Items,
    id: &str,
    node: Node<'_>,
    frame: f64,
    fps: f64,
) -> WorldTransform {
    let mut state = Hierarchy::default();
    hierarchy(items, id, Some(node), frame, fps, &mut state).unwrap_or(WorldTransform {
        resolved: node.base,
        affine: Affine::IDENTITY,
    })
}

pub fn local(
    items: &dyn Items,
    id: &str,
    node: Node<'_>,
    frame: f64,
    fps: f64,
) -> ResolvedTransform {
    let relative = frame - node.from;
    let resolved = match node.keyframes {
        Some(k) if k.animates_transform() => {
            animated(items, id, &node.base, k, relative, Context { frame, fps })
        }
        _ => node.base,
    };
    let resolved = crate::motion::apply_motion_layers(resolved, node.motion_layers, relative);
    let mut resolved = crate::motion::apply_motion_modifiers(
        resolved,
        node.motion_modifiers,
        relative,
        fps,
        node.canvas.0,
        node.canvas.1,
    );
    if let Some(live) = node.live {
        live.apply(&mut resolved);
    }
    resolved
}

#[derive(Clone, Copy)]
struct Context {
    frame: f64,
    fps: f64,
}

impl Context {
    fn offset(self, frames: f64) -> Context {
        if frames == 0.0 {
            self
        } else {
            Context {
                frame: self.frame - frames,
                ..self
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Dependency {
    Link(String, PropertyId),
    Expression(String, PropertyId),
}

#[derive(Default)]
struct State {
    scalars: HashMap<(Dependency, u64), f64>,
    vectors: HashMap<(Dependency, u64), [f64; 2]>,
    expressions: HashMap<(Dependency, u64), Value>,
    active: HashSet<Dependency>,
}

fn get(t: &ResolvedTransform, p: &PropertyId) -> f64 {
    match p {
        PropertyId::X => t.x,
        PropertyId::Y => t.y,
        PropertyId::Width => t.width,
        PropertyId::Height => t.height,
        PropertyId::AnchorX => t.anchor_x,
        PropertyId::AnchorY => t.anchor_y,
        PropertyId::Rotation => t.rotation,
        PropertyId::Opacity => t.opacity,
        PropertyId::CornerRadius => t.corner_radius,
        _ => unreachable!("only a transform's property is linked"),
    }
}

fn set(t: &mut ResolvedTransform, p: &PropertyId, v: f64) {
    match p {
        PropertyId::X => t.x = v,
        PropertyId::Y => t.y = v,
        PropertyId::Width => t.width = v,
        PropertyId::Height => t.height = v,
        PropertyId::AnchorX => t.anchor_x = v,
        PropertyId::AnchorY => t.anchor_y = v,
        PropertyId::Rotation => t.rotation = v,
        PropertyId::Opacity => t.opacity = v,
        PropertyId::CornerRadius => t.corner_radius = v,
        _ => unreachable!("only a transform's property is linked"),
    }
}

const TRANSFORM: [PropertyId; 9] = [
    PropertyId::X,
    PropertyId::Y,
    PropertyId::Width,
    PropertyId::Height,
    PropertyId::AnchorX,
    PropertyId::AnchorY,
    PropertyId::Rotation,
    PropertyId::Opacity,
    PropertyId::CornerRadius,
];

const VECTORS: [PropertyId; 3] = [PropertyId::Position, PropertyId::Scale, PropertyId::Anchor];

fn keyframes_of<'a>(items: &'a dyn Items, id: &str) -> Option<&'a ItemKeyframes> {
    items.node(id).and_then(|n| n.keyframes)
}

fn link_for<'a>(k: Option<&'a ItemKeyframes>, target: &PropertyId) -> Option<&'a Link> {
    k?.links.iter().find(|l| &l.target == target && l.enabled)
}

fn expression_for<'a>(k: Option<&'a ItemKeyframes>, target: &PropertyId) -> Option<&'a Expression> {
    k?.expressions
        .iter()
        .find(|e| &e.target == target && e.enabled)
}

fn bare_keyframes(node: &Node<'_>, c: Context) -> ResolvedTransform {
    match node.keyframes {
        Some(k) => k.transform_raw(&node.base, c.frame - node.from, c.fps),
        None => node.base,
    }
}

fn apply_post_motion(
    resolved: ResolvedTransform,
    node: &Node<'_>,
    c: Context,
) -> ResolvedTransform {
    let relative = c.frame - node.from;
    let resolved = crate::motion::apply_motion_layers(resolved, node.motion_layers, relative);
    let mut resolved = crate::motion::apply_motion_modifiers(
        resolved,
        node.motion_modifiers,
        relative,
        c.fps,
        node.canvas.0,
        node.canvas.1,
    );
    if let Some(live) = node.live {
        live.apply(&mut resolved);
    }
    resolved
}

fn vector_of(t: &ResolvedTransform, base: &ResolvedTransform, p: &PropertyId) -> [f64; 2] {
    match p {
        PropertyId::Position => [t.x, t.y],
        PropertyId::Anchor => [t.anchor_x, t.anchor_y],
        PropertyId::Scale => [
            if base.width == 0.0 {
                100.0
            } else {
                (t.width / base.width) * 100.0
            },
            if base.height == 0.0 {
                100.0
            } else {
                (t.height / base.height) * 100.0
            },
        ],
        _ => unreachable!("only vector transform properties"),
    }
}

fn apply_vector(
    t: &mut ResolvedTransform,
    base: &ResolvedTransform,
    p: &PropertyId,
    [x, y]: [f64; 2],
) {
    match p {
        PropertyId::Position => (t.x, t.y) = (x, y),
        PropertyId::Anchor => (t.anchor_x, t.anchor_y) = (x, y),
        PropertyId::Scale => {
            t.width = base.width * (x / 100.0);
            t.height = base.height * (y / 100.0);
        }
        _ => unreachable!("only vector transform properties"),
    }
}

fn parent_vector_of(p: &PropertyId) -> Option<PropertyId> {
    match p {
        PropertyId::X | PropertyId::Y => Some(PropertyId::Position),
        PropertyId::Width | PropertyId::Height => Some(PropertyId::Scale),
        PropertyId::AnchorX | PropertyId::AnchorY => Some(PropertyId::Anchor),
        _ => None,
    }
}

fn vector_components(vp: &PropertyId) -> (PropertyId, PropertyId) {
    match vp {
        PropertyId::Position => (PropertyId::X, PropertyId::Y),
        PropertyId::Scale => (PropertyId::Width, PropertyId::Height),
        PropertyId::Anchor => (PropertyId::AnchorX, PropertyId::AnchorY),
        _ => unreachable!("only vector transform properties"),
    }
}

fn has_graph(k: Option<&ItemKeyframes>, p: &PropertyId) -> bool {
    link_for(k, p).is_some() || expression_for(k, p).is_some()
}

fn anchor_explicit(k: Option<&ItemKeyframes>) -> (bool, bool) {
    let Some(k) = k else {
        return (false, false);
    };
    let vec_anchor =
        !k.lane(&PropertyId::Anchor).is_empty() || has_graph(Some(k), &PropertyId::Anchor);
    let ax = vec_anchor
        || !k.lane(&PropertyId::AnchorX).is_empty()
        || has_graph(Some(k), &PropertyId::AnchorX);
    let ay = vec_anchor
        || !k.lane(&PropertyId::AnchorY).is_empty()
        || has_graph(Some(k), &PropertyId::AnchorY);
    (ax, ay)
}

fn linked_scalar(
    items: &dyn Items,
    id: &str,
    p: &PropertyId,
    pre: f64,
    c: Context,
    s: &mut State,
) -> f64 {
    let dependency = Dependency::Link(id.to_string(), p.clone());
    let key = (dependency.clone(), c.frame.to_bits());
    if let Some(&v) = s.scalars.get(&key) {
        return v;
    }
    if s.active.contains(&dependency) {
        return pre;
    }
    let Some(link) = link_for(keyframes_of(items, id), p) else {
        s.scalars.insert(key, pre);
        return pre;
    };
    if items.node(&link.source_item).is_none() {
        s.scalars.insert(key, pre);
        return pre;
    }
    let Some(ref sp) = link.source else {
        s.scalars.insert(key, pre);
        return pre;
    };
    if sp.kind() != PropertyKind::Scalar {
        s.scalars.insert(key, pre);
        return pre;
    }
    s.active.insert(dependency.clone());
    let sc = c.offset(link.offset);
    let value = match referenced_linkable(items, &link.source_item, sp, sc, s) {
        Some(Value::Scalar(v)) => v,
        _ => pre,
    };
    s.active.remove(&dependency);
    s.scalars.insert(key, value);
    value
}

fn linked_vector(
    items: &dyn Items,
    id: &str,
    p: &PropertyId,
    pre: [f64; 2],
    c: Context,
    s: &mut State,
) -> [f64; 2] {
    let dependency = Dependency::Link(id.to_string(), p.clone());
    let key = (dependency.clone(), c.frame.to_bits());
    if let Some(&v) = s.vectors.get(&key) {
        return v;
    }
    if s.active.contains(&dependency) {
        return pre;
    }
    let link = link_for(keyframes_of(items, id), p);
    let Some((link, Some(sp))) = link.map(|l| (l, &l.source)) else {
        s.vectors.insert(key, pre);
        return pre;
    };
    if sp.kind() != PropertyKind::Vec2 || items.node(&link.source_item).is_none() {
        s.vectors.insert(key, pre);
        return pre;
    }
    s.active.insert(dependency.clone());
    let sc = c.offset(link.offset);
    let value = match referenced_linkable(items, &link.source_item, sp, sc, s) {
        Some(Value::Vector(v)) => v,
        _ => pre,
    };
    s.active.remove(&dependency);
    s.vectors.insert(key, value);
    value
}

fn eval_vector_animated(
    items: &dyn Items,
    id: &str,
    base: &ResolvedTransform,
    t: &ResolvedTransform,
    vp: &PropertyId,
    c: Context,
    s: &mut State,
) -> [f64; 2] {
    let pre = vector_of(t, base, vp);
    let post = linked_vector(items, id, vp, pre, c, s);
    match expressed(items, id, vp, Value::Vector(post), c, s).0 {
        Value::Vector(v) => v,
        Value::Scalar(_) => post,
    }
}

fn eval_scalar_animated(
    items: &dyn Items,
    id: &str,
    p: &PropertyId,
    pre: f64,
    c: Context,
    s: &mut State,
) -> f64 {
    let post = linked_scalar(items, id, p, pre, c, s);
    match expressed(items, id, p, Value::Scalar(post), c, s).0 {
        Value::Scalar(v) => v,
        Value::Vector(_) => post,
    }
}

fn referenced_linkable(
    items: &dyn Items,
    id: &str,
    target: &PropertyId,
    c: Context,
    s: &mut State,
) -> Option<Value> {
    let node = items.node(id)?;
    let k = node.keyframes;
    let mut t = bare_keyframes(&node, c);
    let (ax_explicit, ay_explicit) = anchor_explicit(k);
    if target.kind() == PropertyKind::Vec2 {
        if has_graph(k, target) {
            let v = eval_vector_animated(items, id, &node.base, &t, target, c, s);
            apply_vector(&mut t, &node.base, target, v);
        }
        let (px, py) = vector_components(target);
        for sp in [px, py] {
            if has_graph(k, &sp) {
                let sv = eval_scalar_animated(items, id, &sp, get(&t, &sp), c, s);
                set(&mut t, &sp, sv);
            }
        }
        if *target == PropertyId::Anchor && (!ax_explicit || !ay_explicit) {
            if has_graph(k, &PropertyId::Scale) {
                let v = eval_vector_animated(items, id, &node.base, &t, &PropertyId::Scale, c, s);
                apply_vector(&mut t, &node.base, &PropertyId::Scale, v);
            }
            for sp in [PropertyId::Width, PropertyId::Height] {
                if has_graph(k, &sp) {
                    let sv = eval_scalar_animated(items, id, &sp, get(&t, &sp), c, s);
                    set(&mut t, &sp, sv);
                }
            }
        }
        t.rescale_anchor(&node.base, ax_explicit, ay_explicit, true, true);
        let post = apply_post_motion(t, &node, c);
        Some(Value::Vector(vector_of(&post, &node.base, target)))
    } else {
        if let Some(ref vp) = parent_vector_of(target)
            && has_graph(k, vp)
        {
            let v = eval_vector_animated(items, id, &node.base, &t, vp, c, s);
            apply_vector(&mut t, &node.base, vp, v);
        }
        if has_graph(k, target) {
            let sv = eval_scalar_animated(items, id, target, get(&t, target), c, s);
            set(&mut t, target, sv);
        }
        if matches!(target, PropertyId::AnchorX | PropertyId::AnchorY)
            && ((*target == PropertyId::AnchorX && !ax_explicit)
                || (*target == PropertyId::AnchorY && !ay_explicit))
        {
            if has_graph(k, &PropertyId::Scale) {
                let v = eval_vector_animated(items, id, &node.base, &t, &PropertyId::Scale, c, s);
                apply_vector(&mut t, &node.base, &PropertyId::Scale, v);
            }
            let size_prop = if *target == PropertyId::AnchorX {
                PropertyId::Width
            } else {
                PropertyId::Height
            };
            if has_graph(k, &size_prop) {
                let sv = eval_scalar_animated(items, id, &size_prop, get(&t, &size_prop), c, s);
                set(&mut t, &size_prop, sv);
            }
        }
        t.rescale_anchor(&node.base, ax_explicit, ay_explicit, true, true);
        let post = apply_post_motion(t, &node, c);
        Some(Value::Scalar(get(&post, target)))
    }
}

fn referenced(items: &dyn Items, id: &str, name: &str, c: Context, s: &mut State) -> Option<Value> {
    let target = PropertyRegistry::parse_id(name)
        .filter(PropertyRegistry::is_evaluated_transform_linkable)?;
    referenced_linkable(items, id, &target, c, s)
}

fn expressed(
    items: &dyn Items,
    id: &str,
    target: &PropertyId,
    pre: Value,
    c: Context,
    s: &mut State,
) -> (Value, Option<String>) {
    let Some(e) = expression_for(keyframes_of(items, id), target) else {
        return (pre, None);
    };
    let dependency = Dependency::Expression(id.to_string(), target.clone());
    let key = (dependency.clone(), c.frame.to_bits());
    if let Some(&v) = s.expressions.get(&key) {
        return (v, None);
    }
    if s.active.contains(&dependency) {
        return (pre, Some("Expression dependency cycle".into()));
    }
    s.active.insert(dependency.clone());
    let (value, error) = {
        let mut resolve = |item: &str, name: &str| referenced(items, item, name, c, s);
        expression::evaluate(
            &e.source,
            &mut expression::Context {
                pre_value: pre,
                global_frame: c.frame,
                fps: c.fps,
                resolve: &mut resolve,
            },
        )
    };
    s.active.remove(&dependency);
    let compatible = (target.kind() == PropertyKind::Vec2) == value.is_vector();
    if error.is_some() || !compatible {
        return (
            pre,
            Some(error.unwrap_or_else(|| "Expression result has the wrong value type".into())),
        );
    }
    s.expressions.insert(key, value);
    (value, None)
}

struct Vectors {
    result: ResolvedTransform,
    position: bool,
    scale: bool,
    anchor: bool,
}

impl Vectors {
    fn controls(&self, p: &PropertyId) -> bool {
        match p {
            PropertyId::X | PropertyId::Y => self.position,
            PropertyId::Width | PropertyId::Height => self.scale,
            PropertyId::AnchorX | PropertyId::AnchorY => self.anchor,
            _ => false,
        }
    }

    fn value(&self, p: &PropertyId, base: &ResolvedTransform) -> [f64; 2] {
        vector_of(&self.result, base, p)
    }

    fn apply(&mut self, p: &PropertyId, [x, y]: [f64; 2], base: &ResolvedTransform) {
        match p {
            PropertyId::Position => {
                (self.result.x, self.result.y) = (x, y);
                self.position = true;
            }
            PropertyId::Anchor => {
                (self.result.anchor_x, self.result.anchor_y) = (x, y);
                self.anchor = true;
            }
            PropertyId::Scale => {
                self.result.width = base.width * (x / 100.0);
                self.result.height = base.height * (y / 100.0);
                self.scale = true;
            }
            _ => unreachable!("only vector transform properties"),
        }
    }
}

fn animated(
    items: &dyn Items,
    id: &str,
    base: &ResolvedTransform,
    k: &ItemKeyframes,
    frame: f64,
    c: Context,
) -> ResolvedTransform {
    let mut v = Vectors {
        // Seed from both vector and scalar lanes so vector links/expressions read scalar
        // keyframes when no vector lane exists, while vector lanes still take precedence.
        result: k.transform_raw(base, frame, c.fps),
        position: !k.lane(&PropertyId::Position).is_empty(),
        scale: !k.lane(&PropertyId::Scale).is_empty(),
        anchor: !k.lane(&PropertyId::Anchor).is_empty(),
    };
    let mut s = State::default();
    for p in &VECTORS {
        if k.links.iter().any(|l| &l.target == p && l.enabled) {
            let pre = v.value(p, base);
            let value = linked_vector(items, id, p, pre, c, &mut s);
            v.apply(p, value, base);
        }
    }
    for p in &VECTORS {
        if k.expressions.iter().any(|e| &e.target == p && e.enabled) {
            let pre = Value::Vector(v.value(p, base));
            if let (Value::Vector(value), _) = expressed(items, id, p, pre, c, &mut s) {
                v.apply(p, value, base);
            }
        }
    }
    for p in &TRANSFORM {
        let lane = k.lane(p);
        let controlled = v.controls(p);
        let base_value = if controlled {
            get(&v.result, p)
        } else {
            get(base, p)
        };
        let pre = if controlled {
            base_value
        } else {
            interpolate(lane, frame, base_value)
        };
        let post = linked_scalar(items, id, p, pre, c, &mut s);
        let value = match expressed(items, id, p, Value::Scalar(post), c, &mut s).0 {
            Value::Scalar(e) => e,
            Value::Vector(_) => post,
        };
        set(&mut v.result, p, value);
    }
    let (ax_explicit, ay_explicit) = anchor_explicit(Some(k));
    v.result
        .rescale_anchor(base, ax_explicit, ay_explicit, true, true);
    v.result
}

const MIN_DIMENSION: f64 = 0.000001;

fn multiply(l: Affine, r: Affine) -> Affine {
    l.concat(r)
}

fn invert(m: Affine) -> Option<Affine> {
    let det = m.a * m.d - m.b * m.c;
    if det.abs() < MIN_DIMENSION {
        return None;
    }
    Some(Affine {
        a: m.d / det,
        b: -m.b / det,
        c: -m.c / det,
        d: m.a / det,
        e: (m.c * m.f - m.d * m.e) / det,
        f: (m.b * m.e - m.a * m.f) / det,
    })
}

fn matrix(t: Reference) -> Affine {
    let radians = (t.rotation * std::f64::consts::PI) / 180.0;
    let (cos, sin) = (radians.cos(), radians.sin());
    let fx = if t.flip_horizontal { -1.0 } else { 1.0 };
    let fy = if t.flip_vertical { -1.0 } else { 1.0 };
    let ox = t.anchor_x - t.width / 2.0;
    let oy = t.anchor_y - t.height / 2.0;
    let (e, f) = if ox == 0.0 && oy == 0.0 {
        (t.x, t.y)
    } else {
        (
            (t.x + ox) - cos * (fx * ox) + sin * (fy * oy),
            (t.y + oy) - sin * (fx * ox) - cos * (fy * oy),
        )
    };
    Affine {
        a: cos * fx * t.width,
        b: sin * fx * t.width,
        c: -sin * fy * t.height,
        d: cos * fy * t.height,
        e,
        f,
    }
}

fn reference(t: &ResolvedTransform) -> Reference {
    Reference {
        x: t.x,
        y: t.y,
        width: t.width,
        height: t.height,
        rotation: t.rotation,
        anchor_x: t.anchor_x,
        anchor_y: t.anchor_y,
        flip_horizontal: t.flip_horizontal,
        flip_vertical: t.flip_vertical,
    }
}

fn js_hypot(x: f64, y: f64) -> f64 {
    if x.is_infinite() || y.is_infinite() {
        return f64::INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    let values = [x.abs(), y.abs()];
    let max = values[0].max(values[1]);
    if max == 0.0 {
        return 0.0;
    }
    let (mut sum, mut compensation) = (0.0f64, 0.0f64);
    for v in values {
        let n = v / max;
        let summand = n * n - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}

fn apply(local: &ResolvedTransform, m: Affine) -> ResolvedTransform {
    let width = js_max(MIN_DIMENSION, js_hypot(m.a, m.b));
    let det = m.a * m.d - m.b * m.c;
    let height = js_max(MIN_DIMENSION, det.abs() / width);
    let scale_x = width / js_max(MIN_DIMENSION, local.width);
    let scale_y = height / js_max(MIN_DIMENSION, local.height);
    let anchor_x = local.anchor_x * scale_x;
    let anchor_y = local.anchor_y * scale_y;
    let u_a = if local.width.abs() > MIN_DIMENSION {
        (local.anchor_x - local.width / 2.0) / local.width
    } else {
        0.0
    };
    let v_a = if local.height.abs() > MIN_DIMENSION {
        (local.anchor_y - local.height / 2.0) / local.height
    } else {
        0.0
    };
    let (x, y) = if u_a == 0.0 && v_a == 0.0 {
        (m.e, m.f)
    } else {
        let anchor_world_x = m.a * u_a + m.c * v_a + m.e;
        let anchor_world_y = m.b * u_a + m.d * v_a + m.f;
        (
            anchor_world_x - (anchor_x - width / 2.0),
            anchor_world_y - (anchor_y - height / 2.0),
        )
    };
    let (rotation, flip_horizontal, flip_vertical) = if det < 0.0 {
        let rot_h = ((-m.b).atan2(-m.a) * 180.0) / std::f64::consts::PI;
        let rot_v = (m.b.atan2(m.a) * 180.0) / std::f64::consts::PI;
        if rot_h.abs() <= rot_v.abs() {
            (rot_h, true, false)
        } else {
            (rot_v, false, true)
        }
    } else {
        (
            (m.b.atan2(m.a) * 180.0) / std::f64::consts::PI,
            false,
            false,
        )
    };
    ResolvedTransform {
        x,
        y,
        width,
        height,
        anchor_x,
        anchor_y,
        rotation,
        corner_radius: local.corner_radius * (scale_x * scale_y).sqrt(),
        flip_horizontal,
        flip_vertical,
        ..*local
    }
}

fn apply_binding(
    local: &ResolvedTransform,
    binding: &Binding,
    parent_world: Option<&WorldTransform>,
) -> WorldTransform {
    let local_m = matrix(reference(local));
    let mut m = match invert(matrix(binding.child_local)) {
        Some(inverse) => multiply(matrix(binding.child_world), multiply(inverse, local_m)),
        None => local_m,
    };
    if let (Some(parent), Some(parent_reference)) = (parent_world, binding.parent_reference)
        && let Some(inverse) = invert(matrix(parent_reference))
    {
        m = multiply(multiply(parent.affine, inverse), m);
    }
    WorldTransform {
        resolved: apply(local, m),
        affine: m,
    }
}

#[derive(Default)]
struct Hierarchy {
    cache: HashMap<String, WorldTransform>,
    active: HashSet<String>,
}

fn hierarchy(
    items: &dyn Items,
    id: &str,
    own: Option<Node<'_>>,
    frame: f64,
    fps: f64,
    state: &mut Hierarchy,
) -> Option<WorldTransform> {
    if let Some(t) = state.cache.get(id) {
        return Some(*t);
    }
    let node = match own {
        Some(node) => node,
        None => items.node(id)?,
    };
    let own = local(items, id, node, frame, fps);
    let own_world = WorldTransform {
        resolved: own,
        affine: matrix(reference(&own)),
    };
    let Some(binding) = node.binding else {
        return Some(own_world);
    };
    if state.active.contains(id) {
        return Some(own_world);
    }
    state.active.insert(id.to_string());
    let parent_world = match &binding.parent {
        Some(parent) => hierarchy(items, parent, None, frame, fps, state),
        None => None,
    };
    let resolved = apply_binding(&own, binding, parent_world.as_ref());
    state.active.remove(id);
    state.cache.insert(id.to_string(), resolved);
    Some(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hypot_follows_v8() {
        assert_eq!(js_hypot(3.0, 4.0), 5.0);
        assert_eq!(js_hypot(0.0, -0.0), 0.0);
        assert_eq!(js_hypot(-2.0, 0.0), 2.0);
    }
}
