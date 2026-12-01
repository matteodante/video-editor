//! What one item's transform reads from the others, as 0.1.11 resolves it for each frame it draws
//! (`resolveItemTransformAtFrame` in `runtime/composition-runtime/utils/frame-scene.ts`): its keyframes, then a direct
//! link replacing a property with another layer's (`DirectPropertyLink`), then an expression on top
//! (`crate::expression`), all in `resolveAnimatedTransform` (`features/keyframes/utils/animated-transform-resolver.ts`);
//! then its transform parent's change since the two were bound (`shared/utils/transform-parenting.ts`), up the chain of
//! parents. A null (`controller`) is an item of this graph that draws nothing.
//!
//! Ported in 0.1.11's order with its caches and its guard against cycles, so a cycle (a project can carry one though the
//! editor never makes it) falls back exactly where 0.1.11 does; held to its answers by `tests/transform_graph_oracle.rs`.
//! A link's source is read without the project's frame rate (0.1.11 resolves it without the context that carries it, so
//! a temporal ease there times at 30 fps), and without its own expression; an expression's `prop` reads the other
//! layer's value after its link and expression. Links and parents never leave their composition.

use std::collections::{HashMap, HashSet};

use crate::expression::{self, Value, js_max};
use crate::keyframes::{ItemKeyframes, Property, VectorProperty, interpolate};
use crate::transforms::{ResolvedTransform, TransformOverride};

/// The frame rate a vector lane times its temporal ease at when no project frame rate reaches it
/// (`vector-interpolation.ts`'s `DEFAULT_FPS`).
const DEFAULT_FPS: f64 = 30.0;

/// A property a link or an expression drives or reads (`DirectLinkableProperty`, but a shape's, which v2 refuses).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Linkable {
    Scalar(Property),
    Vector(VectorProperty),
}

impl Linkable {
    /// The property named `name`, if it is a transform's scalar or one of the three vectors.
    pub fn parse(name: &str) -> Option<Linkable> {
        Some(match name {
            "x" => Linkable::Scalar(Property::X),
            "y" => Linkable::Scalar(Property::Y),
            "width" => Linkable::Scalar(Property::Width),
            "height" => Linkable::Scalar(Property::Height),
            "anchorX" => Linkable::Scalar(Property::AnchorX),
            "anchorY" => Linkable::Scalar(Property::AnchorY),
            "rotation" => Linkable::Scalar(Property::Rotation),
            "opacity" => Linkable::Scalar(Property::Opacity),
            "cornerRadius" => Linkable::Scalar(Property::CornerRadius),
            "position" => Linkable::Vector(VectorProperty::Position),
            "scale" => Linkable::Vector(VectorProperty::Scale),
            "anchor" => Linkable::Vector(VectorProperty::Anchor),
            _ => return None,
        })
    }
}

/// `isShapeAnimatableProperty`: a shape's property, which a link or an expression may name and v2 does not read yet.
pub fn is_shape_property(name: &str) -> bool {
    matches!(
        name,
        "trimPathStart"
            | "trimPathEnd"
            | "trimPathOffset"
            | "taperStartWidth"
            | "taperEndWidth"
            | "taperStartLength"
            | "taperEndLength"
    )
}

/// A direct link (`DirectPropertyLink`): `target` follows `source` of the item `source_item`, read `offset` frames
/// earlier; a source no link can read (`None`: another animatable property) leaves the target as it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub target: Linkable,
    pub source_item: String,
    pub source: Option<Linkable>,
    pub enabled: bool,
    pub offset: f64,
}

/// An expression on `target` (`PropertyExpression`).
#[derive(Clone, Debug, PartialEq)]
pub struct Expression {
    pub target: Linkable,
    pub source: String,
    pub enabled: bool,
}

/// A transform's pose kept by a binding (`TransformReference`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reference {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
}

/// A transform parent (`TransformParentBinding`): the parent (none: a detached basis), its pose and the child's local
/// and world poses when they were bound.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub parent: Option<String>,
    pub parent_reference: Option<Reference>,
    pub child_local: Reference,
    pub child_world: Reference,
}

/// A stored `TransformReference`: its five numbers, the size positive (`transformReferenceSchema`).
fn parse_reference(v: &serde_json::Value, what: &str) -> Result<Reference, String> {
    let n = |key: &str| {
        v.get(key)
            .and_then(serde_json::Value::as_f64)
            .ok_or_else(|| format!("{what}: a reference has no `{key}`"))
    };
    let (width, height) = (n("width")?, n("height")?);
    if !(width > 0.0 && height > 0.0) {
        return Err(format!("{what}: a reference of no size"));
    }
    Ok(Reference {
        x: n("x")?,
        y: n("y")?,
        width,
        height,
        rotation: n("rotation")?,
    })
}

/// A stored `transformParent` (`transformParentSchema`).
pub fn parse_binding(v: &serde_json::Value, what: &str) -> Result<Binding, String> {
    parse_binding_with_warnings(v, what, &mut Vec::new())
}

pub fn parse_binding_with_warnings(
    v: &serde_json::Value,
    what: &str,
    warnings: &mut Vec<String>,
) -> Result<Binding, String> {
    let map = v
        .as_object()
        .ok_or_else(|| format!("{what}: `transformParent` is not an object"))?;
    for k in map.keys() {
        if !matches!(
            k.as_str(),
            "parentItemId" | "parentReference" | "childLocalReference" | "childWorldReference"
        ) {
            warnings.push(format!(
                "{what}: `transformParent` has unknown field `{k}` (ignored)"
            ));
        }
    }
    let parent = match map.get("parentItemId") {
        None => None,
        Some(id) => Some(
            id.as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| format!("{what}: a parent's id is not a name"))?
                .to_owned(),
        ),
    };
    Ok(Binding {
        parent,
        parent_reference: map
            .get("parentReference")
            .map(|r| parse_reference(r, what))
            .transpose()?,
        child_local: parse_reference(
            map.get("childLocalReference")
                .unwrap_or(&serde_json::Value::Null),
            what,
        )?,
        child_world: parse_reference(
            map.get("childWorldReference")
                .unwrap_or(&serde_json::Value::Null),
            what,
        )?,
    })
}

/// An item as the graph reads it: its start, its transform before animation (`resolveTransform` with its source's
/// size), its keyframes (lanes, links, expressions), its Motion Library live layers and procedural modifiers, its
/// logical canvas dimensions (for procedural modifiers), its parent and any live preview override.
#[derive(Clone, Copy)]
pub struct Node<'a> {
    pub from: f64,
    pub base: ResolvedTransform,
    pub keyframes: Option<&'a ItemKeyframes>,
    pub motion_layers: &'a [crate::motion::MotionAnimationLayer],
    pub motion_modifiers: &'a [crate::motion::MotionModifier],
    pub canvas: (f64, f64),
    pub binding: Option<&'a Binding>,
    /// What an editor holding the item draws in place of its transform (M4): applied to [`local`]'s result.
    pub live: Option<&'a TransformOverride>,
}

/// The items of one composition, by id (`getItem` with `getKeyframes`).
pub trait Items {
    fn node(&self, id: &str) -> Option<Node<'_>>;
}

/// `hasKeyframeAnimation`: a lane with a keyframe, an enabled link or an enabled expression.
pub fn animates(k: &ItemKeyframes) -> bool {
    k.animates() || k.links.iter().any(|l| l.enabled) || k.expressions.iter().any(|e| e.enabled)
}

/// `resolveItemTransformAtFrame` with both getters: the item `id`'s transform at the composition's `frame`, its
/// keyframes, links and expressions resolved at its own frame, then its parents'. `None` when there is no such item.
pub fn world(items: &dyn Items, id: &str, frame: f64, fps: f64) -> Option<ResolvedTransform> {
    let node = items.node(id)?;
    Some(world_of(items, id, node, frame, fps))
}

/// [`world`] for an item read as `node` rather than as `items` holds it: a transition's participant, its start
/// stretched over the transition's window (`applyRenderTimelineSpan`), its parents and sources as stored.
pub fn world_of(
    items: &dyn Items,
    id: &str,
    node: Node<'_>,
    frame: f64,
    fps: f64,
) -> ResolvedTransform {
    let mut state = Hierarchy::default();
    hierarchy(items, id, Some(node), frame, fps, &mut state).expect("the item's own node")
}

/// `resolveItemTransformAtRelativeFrame` with the context: the item's own transform at the composition's `frame`,
/// before its parents (`animated` -> `motionLayers` -> `motionModifiers` -> `livePreview.transform`).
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
    // an editor holding the item: its values replace the resolved ones, before the parents (0.1.11's preview override)
    if let Some(live) = node.live {
        live.apply(&mut resolved);
    }
    resolved
}

// ---- links and expressions (`animated-transform-resolver.ts`)

/// The composition time a link or an expression is read at (`LinkedPropertyEvaluationContext`): the frame shared by
/// the target and its sources, and the project's frame rate.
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
    Link(String, Linkable),
    Expression(String, Linkable),
}

/// `LinkedTransformEvaluationState`: each cache keyed by the dependency and the frame it was read at.
#[derive(Default)]
struct State {
    scalars: HashMap<(Dependency, u64), f64>,
    vectors: HashMap<(Dependency, u64), [f64; 2]>,
    expressions: HashMap<(Dependency, u64), Value>,
    active: HashSet<Dependency>,
}

fn get(t: &ResolvedTransform, p: Property) -> f64 {
    match p {
        Property::X => t.x,
        Property::Y => t.y,
        Property::Width => t.width,
        Property::Height => t.height,
        Property::AnchorX => t.anchor_x,
        Property::AnchorY => t.anchor_y,
        Property::Rotation => t.rotation,
        Property::Opacity => t.opacity,
        Property::CornerRadius => t.corner_radius,
        _ => unreachable!("only a transform's property is linked"),
    }
}

fn set(t: &mut ResolvedTransform, p: Property, v: f64) {
    match p {
        Property::X => t.x = v,
        Property::Y => t.y = v,
        Property::Width => t.width = v,
        Property::Height => t.height = v,
        Property::AnchorX => t.anchor_x = v,
        Property::AnchorY => t.anchor_y = v,
        Property::Rotation => t.rotation = v,
        Property::Opacity => t.opacity = v,
        Property::CornerRadius => t.corner_radius = v,
        _ => unreachable!("only a transform's property is linked"),
    }
}

const TRANSFORM: [Property; 9] = [
    Property::X,
    Property::Y,
    Property::Width,
    Property::Height,
    Property::AnchorX,
    Property::AnchorY,
    Property::Rotation,
    Property::Opacity,
    Property::CornerRadius,
];

const VECTORS: [VectorProperty; 3] = [
    VectorProperty::Position,
    VectorProperty::Scale,
    VectorProperty::Anchor,
];

fn keyframes_of<'a>(items: &'a dyn Items, id: &str) -> Option<&'a ItemKeyframes> {
    items.node(id).and_then(|n| n.keyframes)
}

fn link_for(k: Option<&ItemKeyframes>, target: Linkable) -> Option<&Link> {
    k?.links.iter().find(|l| l.target == target && l.enabled)
}

fn expression_for(k: Option<&ItemKeyframes>, target: Linkable) -> Option<&Expression> {
    k?.expressions
        .iter()
        .find(|e| e.target == target && e.enabled)
}

/// The item's transform from its own lanes alone, as a link's source is read (`resolveAnimatedTransform` without a
/// context).
fn bare(node: &Node<'_>, frame: f64) -> ResolvedTransform {
    match node.keyframes {
        Some(k) => k.transform(&node.base, frame - node.from, DEFAULT_FPS),
        None => node.base,
    }
}

/// `getPreExpressionValue` for a transform's scalar.
fn pre_expression(node: &Node<'_>, p: Property, c: Context) -> f64 {
    get(&bare(node, c.frame), p)
}

/// `getPreLinkVectorValue`.
fn pre_link_vector(node: &Node<'_>, p: VectorProperty, c: Context) -> [f64; 2] {
    let base = node.base;
    let r = bare(node, c.frame);
    match p {
        VectorProperty::Position => [r.x, r.y],
        VectorProperty::Anchor => [r.anchor_x, r.anchor_y],
        VectorProperty::Scale => [
            if base.width == 0.0 {
                100.0
            } else {
                (r.width / base.width) * 100.0
            },
            if base.height == 0.0 {
                100.0
            } else {
                (r.height / base.height) * 100.0
            },
        ],
    }
}

/// `resolveLinkedPropertyValue`.
fn linked_scalar(
    items: &dyn Items,
    id: &str,
    p: Property,
    pre: f64,
    c: Context,
    s: &mut State,
) -> f64 {
    let dependency = Dependency::Link(id.to_string(), Linkable::Scalar(p));
    let key = (dependency.clone(), c.frame.to_bits());
    if let Some(&v) = s.scalars.get(&key) {
        return v;
    }
    if s.active.contains(&dependency) {
        return pre;
    }
    let Some(link) = link_for(keyframes_of(items, id), Linkable::Scalar(p)) else {
        s.scalars.insert(key, pre);
        return pre;
    };
    let Some(source) = items.node(&link.source_item) else {
        s.scalars.insert(key, pre);
        return pre;
    };
    s.active.insert(dependency.clone());
    let sc = c.offset(link.offset);
    let Some(Linkable::Scalar(sp)) = link.source else {
        s.active.remove(&dependency);
        s.scalars.insert(key, pre);
        return pre;
    };
    let source_pre = pre_expression(&source, sp, sc);
    let value = linked_scalar(items, &link.source_item, sp, source_pre, sc, s);
    s.active.remove(&dependency);
    s.scalars.insert(key, value);
    value
}

/// `resolveLinkedVectorValue`.
fn linked_vector(
    items: &dyn Items,
    id: &str,
    p: VectorProperty,
    pre: [f64; 2],
    c: Context,
    s: &mut State,
) -> [f64; 2] {
    let dependency = Dependency::Link(id.to_string(), Linkable::Vector(p));
    let key = (dependency.clone(), c.frame.to_bits());
    if let Some(&v) = s.vectors.get(&key) {
        return v;
    }
    if s.active.contains(&dependency) {
        return pre;
    }
    let link = link_for(keyframes_of(items, id), Linkable::Vector(p));
    let Some((link, Some(Linkable::Vector(sp)))) = link.map(|l| (l, l.source)) else {
        s.vectors.insert(key, pre);
        return pre;
    };
    let Some(source) = items.node(&link.source_item) else {
        s.vectors.insert(key, pre);
        return pre;
    };
    s.active.insert(dependency.clone());
    let sc = c.offset(link.offset);
    let source_pre = pre_link_vector(&source, sp, sc);
    let value = linked_vector(items, &link.source_item, sp, source_pre, sc, s);
    s.active.remove(&dependency);
    s.vectors.insert(key, value);
    value
}

/// `resolveReferencedExpressionProperty`: what `prop(id, name)` reads.
fn referenced(items: &dyn Items, id: &str, name: &str, c: Context, s: &mut State) -> Option<Value> {
    let node = items.node(id)?;
    match Linkable::parse(name)? {
        Linkable::Vector(p) => {
            let pre = pre_link_vector(&node, p, c);
            let post = linked_vector(items, id, p, pre, c, s);
            Some(expressed(items, id, Linkable::Vector(p), Value::Vector(post), c, s).0)
        }
        Linkable::Scalar(p) => {
            let pre = pre_expression(&node, p, c);
            let post = linked_scalar(items, id, p, pre, c, s);
            Some(expressed(items, id, Linkable::Scalar(p), Value::Scalar(post), c, s).0)
        }
    }
}

/// `resolvePropertyExpressionValue`: the value after the target's expression, or the value before it and why.
fn expressed(
    items: &dyn Items,
    id: &str,
    target: Linkable,
    pre: Value,
    c: Context,
    s: &mut State,
) -> (Value, Option<String>) {
    let Some(e) = expression_for(keyframes_of(items, id), target) else {
        return (pre, None);
    };
    let dependency = Dependency::Expression(id.to_string(), target);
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
    let compatible = matches!(target, Linkable::Vector(_)) == value.is_vector();
    if error.is_some() || !compatible {
        return (
            pre,
            Some(error.unwrap_or_else(|| "Expression result has the wrong value type".into())),
        );
    }
    s.expressions.insert(key, value);
    (value, None)
}

/// `VectorTransformAnimation`: the transform as the coupled lanes leave it, and which of them drive it.
struct Vectors {
    result: ResolvedTransform,
    position: bool,
    scale: bool,
    anchor: bool,
}

impl Vectors {
    fn controls(&self, p: Property) -> bool {
        match p {
            Property::X | Property::Y => self.position,
            Property::Width | Property::Height => self.scale,
            Property::AnchorX | Property::AnchorY => self.anchor,
            _ => false,
        }
    }

    /// `getVectorTransformValue`.
    fn value(&self, p: VectorProperty, base: &ResolvedTransform) -> [f64; 2] {
        let r = &self.result;
        match p {
            VectorProperty::Position => [r.x, r.y],
            VectorProperty::Anchor => [r.anchor_x, r.anchor_y],
            VectorProperty::Scale => [
                if base.width == 0.0 {
                    100.0
                } else {
                    (r.width / base.width) * 100.0
                },
                if base.height == 0.0 {
                    100.0
                } else {
                    (r.height / base.height) * 100.0
                },
            ],
        }
    }

    /// `applyVectorTransformValue`: the value set, and its lane counted as driving it.
    fn apply(&mut self, p: VectorProperty, [x, y]: [f64; 2], base: &ResolvedTransform) {
        match p {
            VectorProperty::Position => {
                (self.result.x, self.result.y) = (x, y);
                self.position = true;
            }
            VectorProperty::Anchor => {
                (self.result.anchor_x, self.result.anchor_y) = (x, y);
                self.anchor = true;
            }
            VectorProperty::Scale => {
                self.result.width = base.width * (x / 100.0);
                self.result.height = base.height * (y / 100.0);
                self.scale = true;
            }
        }
    }
}

/// `resolveAnimatedTransform` with its context (without one it is `ItemKeyframes::transform` at 30 fps, `bare`).
fn animated(
    items: &dyn Items,
    id: &str,
    base: &ResolvedTransform,
    k: &ItemKeyframes,
    frame: f64,
    c: Context,
) -> ResolvedTransform {
    // the coupled lanes alone, then which of them hold a keyframe
    let mut v = Vectors {
        result: vector_lanes(base, k, frame, c.fps),
        position: !k.vector_lane(VectorProperty::Position).is_empty(),
        scale: !k.vector_lane(VectorProperty::Scale).is_empty(),
        anchor: !k.vector_lane(VectorProperty::Anchor).is_empty(),
    };
    let mut s = State::default();
    for p in VECTORS {
        if k.links
            .iter()
            .any(|l| l.target == Linkable::Vector(p) && l.enabled)
        {
            let pre = v.value(p, base);
            let value = linked_vector(items, id, p, pre, c, &mut s);
            v.apply(p, value, base);
        }
    }
    for p in VECTORS {
        if k.expressions
            .iter()
            .any(|e| e.target == Linkable::Vector(p) && e.enabled)
        {
            let pre = Value::Vector(v.value(p, base));
            if let (Value::Vector(value), _) =
                expressed(items, id, Linkable::Vector(p), pre, c, &mut s)
            {
                v.apply(p, value, base);
            }
        }
    }
    for p in TRANSFORM {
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
        let value = match expressed(
            items,
            id,
            Linkable::Scalar(p),
            Value::Scalar(post),
            c,
            &mut s,
        )
        .0
        {
            Value::Scalar(e) => e,
            Value::Vector(_) => post,
        };
        set(&mut v.result, p, value);
    }
    v.result
}

/// `resolveVectorTransformAnimation`'s result: the coupled lanes over the base, the scalar ones untouched.
fn vector_lanes(
    base: &ResolvedTransform,
    k: &ItemKeyframes,
    frame: f64,
    fps: f64,
) -> ResolvedTransform {
    let only_vectors = ItemKeyframes {
        vectors: k.vectors.clone(),
        ..ItemKeyframes::default()
    };
    only_vectors.transform(base, frame, fps)
}

// ---- parents (`transform-parenting.ts`)

const MIN_DIMENSION: f64 = 0.000001;

#[derive(Clone, Copy)]
struct Affine {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

fn multiply(l: Affine, r: Affine) -> Affine {
    Affine {
        a: l.a * r.a + l.c * r.b,
        b: l.b * r.a + l.d * r.b,
        c: l.a * r.c + l.c * r.d,
        d: l.b * r.c + l.d * r.d,
        e: l.a * r.e + l.c * r.f + l.e,
        f: l.b * r.e + l.d * r.f + l.f,
    }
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
    Affine {
        a: cos * t.width,
        b: sin * t.width,
        c: -sin * t.height,
        d: cos * t.height,
        e: t.x,
        f: t.y,
    }
}

fn reference(t: &ResolvedTransform) -> Reference {
    Reference {
        x: t.x,
        y: t.y,
        width: t.width,
        height: t.height,
        rotation: t.rotation,
    }
}

/// V8's `Math.hypot` of two numbers: each normalized by the larger, the squares summed with Kahan's compensation, the
/// square root scaled back (so its last bit follows 0.1.11's, not the C library's `hypot`).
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

/// `applyMatrix`: the local transform placed by `m`, its size, rotation and anchor read back from it (a shear is lost),
/// its anchor and corner radius scaled with it.
fn apply(local: &ResolvedTransform, m: Affine) -> ResolvedTransform {
    let width = js_max(MIN_DIMENSION, js_hypot(m.a, m.b));
    let det = m.a * m.d - m.b * m.c;
    let height = js_max(MIN_DIMENSION, det.abs() / width);
    let scale_x = width / js_max(MIN_DIMENSION, local.width);
    let scale_y = height / js_max(MIN_DIMENSION, local.height);
    ResolvedTransform {
        x: m.e,
        y: m.f,
        width,
        height,
        anchor_x: local.anchor_x * scale_x,
        anchor_y: local.anchor_y * scale_y,
        rotation: (m.b.atan2(m.a) * 180.0) / std::f64::consts::PI,
        corner_radius: local.corner_radius * (scale_x * scale_y).sqrt(),
        ..*local
    }
}

/// `applyTransformParentBinding`.
fn apply_binding(
    local: &ResolvedTransform,
    binding: &Binding,
    parent_world: Option<&ResolvedTransform>,
) -> ResolvedTransform {
    let mut m = match invert(matrix(binding.child_local)) {
        Some(inverse) => multiply(
            matrix(binding.child_world),
            multiply(inverse, matrix(reference(local))),
        ),
        None => matrix(reference(local)),
    };
    if let (Some(world), Some(parent_reference)) = (parent_world, binding.parent_reference)
        && let Some(inverse) = invert(matrix(parent_reference))
    {
        m = multiply(multiply(matrix(reference(world)), inverse), m);
    }
    apply(local, m)
}

#[derive(Default)]
struct Hierarchy {
    cache: HashMap<String, ResolvedTransform>,
    active: HashSet<String>,
}

/// `resolveTransformHierarchy`.
fn hierarchy(
    items: &dyn Items,
    id: &str,
    own: Option<Node<'_>>,
    frame: f64,
    fps: f64,
    state: &mut Hierarchy,
) -> Option<ResolvedTransform> {
    if let Some(t) = state.cache.get(id) {
        return Some(*t);
    }
    let node = match own {
        Some(node) => node,
        None => items.node(id)?,
    };
    let own = local(items, id, node, frame, fps);
    let Some(binding) = node.binding else {
        return Some(own);
    };
    if state.active.contains(id) {
        return Some(own);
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
