use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::expression::{
    self, CompInfo, Diagnostic, EffectInfo, Input, Key, LayerInfo, LayerRef, Lookup, Program,
    js_max,
};
use crate::keyframes::{ItemKeyframes, interpolate, interpolate_vector};
use crate::project::{Content, Layer, Project, Timeline};
use crate::property_registry::PropertyRegistry;
use crate::text::{Measurer, TextStyle};
use crate::transforms::{Affine, ResolvedTransform, TransformOverride};
use editor_types::property::{ExpressionControlKind, PropertyId, PropertyKind, PropertyValue};

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub target: PropertyId,
    pub source_item: String,
    pub source: Option<PropertyId>,
    pub enabled: bool,
    pub offset: f64,
}

/// An After Effects expression on one property, compiled once when it is set.
#[derive(Clone, Debug)]
pub struct Expression {
    pub target: PropertyId,
    pub enabled: bool,
    source: String,
    /// `None` for an expression in the 0.1.11 language.
    program: Option<Arc<Result<Program, Diagnostic>>>,
    references: Arc<expression::References>,
}

/// The language an expression is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    /// The 0.1.11 language (`expression::legacy`), which expressions saved before After Effects
    /// expressions keep until they are edited.
    Legacy,
    AfterEffects,
}

impl Expression {
    /// An After Effects expression, compiled once here.
    pub fn new(target: PropertyId, source: impl Into<String>, enabled: bool) -> Self {
        let source = source.into();
        let program = Program::compile(&source);
        let references = program
            .as_ref()
            .map(|p| p.references().clone())
            .unwrap_or_default();
        Self {
            target,
            enabled,
            source,
            program: Some(Arc::new(program)),
            references: Arc::new(references),
        }
    }

    /// An expression in the 0.1.11 language.
    pub fn legacy(target: PropertyId, source: impl Into<String>, enabled: bool) -> Self {
        let source = source.into();
        let references = expression::References {
            items: expression::legacy::referenced_properties(&source)
                .into_iter()
                .map(|(item, _)| (None, item))
                .collect(),
            dynamic: false,
        };
        Self {
            target,
            enabled,
            source,
            program: None,
            references: Arc::new(references),
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn language(&self) -> Language {
        if self.program.is_some() {
            Language::AfterEffects
        } else {
            Language::Legacy
        }
    }

    /// The compiled program, or the syntax error that stopped it compiling; `None` in the 0.1.11
    /// language.
    pub fn program(&self) -> Option<Result<&Program, &Diagnostic>> {
        self.program.as_deref().map(Result::as_ref)
    }

    /// The layers the expression can read beyond its own, known from the source (none when it
    /// does not compile).
    pub fn references(&self) -> &expression::References {
        &self.references
    }
}

impl PartialEq for Expression {
    fn eq(&self, other: &Self) -> bool {
        self.target == other.target
            && self.enabled == other.enabled
            && self.source == other.source
            && self.language() == other.language()
    }
}

/// An Expression Control: a named value on a layer that expressions read with
/// `effect("name")(1)`. Slider, Angle and Point controls keyframe through the item's lanes like
/// any other property; the other kinds hold one value.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub id: String,
    pub name: String,
    pub kind: ExpressionControlKind,
    pub value: PropertyValue,
}

impl Control {
    pub fn property(&self) -> PropertyId {
        PropertyId::ExpressionControl {
            kind: self.kind,
            control_id: self.id.clone(),
        }
    }

    /// Whether the kind keyframes (its value interpolates in `keyframes.rs`).
    pub fn keyframable(kind: ExpressionControlKind) -> bool {
        matches!(
            kind,
            ExpressionControlKind::Slider
                | ExpressionControlKind::Angle
                | ExpressionControlKind::Point
        )
    }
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

    /// The project around these items, for expressions that read more than transforms. Item
    /// sets outside a project answer `None`, and their expressions read transforms only.
    fn scope(&self) -> Option<Scope<'_>> {
        None
    }
}

/// Where a set of items sits: the project, the composition (`None` for the root timeline), its
/// timeline and logical size, and the measurer `sourceRectAtTime` lays text out with.
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub project: &'a Project,
    pub comp: Option<&'a str>,
    pub timeline: &'a Timeline,
    pub logical: (f64, f64),
    pub measurer: Option<&'a dyn Measurer>,
}

pub fn animates(k: &ItemKeyframes) -> bool {
    k.animates()
        || k.links.iter().any(|l| l.enabled)
        || k.expressions.iter().any(|e| e.enabled)
        || !k.controls.is_empty()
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
    world_affine_in(
        items,
        id,
        node,
        Context { frame, fps },
        &mut State::default(),
    )
}

fn world_affine_in(
    items: &dyn Items,
    id: &str,
    node: Node<'_>,
    c: Context,
    s: &mut State,
) -> WorldTransform {
    let mut state = Hierarchy::default();
    hierarchy(items, id, Some(node), c, &mut state, s).unwrap_or(WorldTransform {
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
    local_in(
        items,
        id,
        node,
        Context { frame, fps },
        &mut State::default(),
    )
}

fn local_in(
    items: &dyn Items,
    id: &str,
    node: Node<'_>,
    c: Context,
    s: &mut State,
) -> ResolvedTransform {
    let relative = c.frame - node.from;
    let resolved = match node.keyframes {
        Some(k) if k.animates_transform() => animated(items, id, &node.base, k, relative, c, s),
        _ => node.base,
    };
    apply_post_motion(resolved, &node, c)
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

/// One evaluation's memo and guards. Expressions read through each other with one shared
/// operation budget and one native stack (both reset when a top-level expression starts), a
/// chain-depth limit and a cycle count: a value whose evaluation met a cycle is an error for the
/// expression that read it.
#[derive(Default)]
struct State {
    scalars: HashMap<(Dependency, u64), f64>,
    vectors: HashMap<(Dependency, u64), [f64; 2]>,
    expressions: HashMap<(Dependency, u64), PropertyValue>,
    failures: HashMap<(Dependency, u64), Failure>,
    active: HashSet<Dependency>,
    budget: u64,
    depth: usize,
    cycles: u64,
    /// The evaluator's native depth at the read now running, plus [`NESTED_DEPTH`]: where an
    /// expression that read runs starts.
    native_depth: u32,
    /// An expression this chain read hit the evaluator's recursion cap.
    out_of_stack: bool,
}

impl State {
    /// A top-level expression starts: the whole budget and stack are its own.
    fn top(&mut self) {
        self.budget = expression::MAX_OPERATIONS;
        self.native_depth = 0;
        self.out_of_stack = false;
    }
}

/// An expression's error at one frame, kept for the rest of the resolution: a reader meets it
/// again without running the expression again.
struct Failure {
    error: Diagnostic,
    /// It met a cycle or the chain limit, as each of its readers does.
    cycled: bool,
}

/// How many expressions one expression may read through. It cuts cycles that cross
/// compositions, which the per-composition `active` set cannot see.
const MAX_CHAIN: usize = 8;

/// The graph's own frames between a host read and the expression it runs (the property lookup,
/// links, transform and text resolution), counted in evaluator steps: a nested evaluation starts
/// this much deeper than its reader, so [`MAX_CHAIN`] hops stay inside the stack the evaluator's
/// recursion cap is sized for.
const NESTED_DEPTH: u32 = 16;

const CYCLE: &str = "ReferenceError: expressions read each other in a cycle";
const TOO_DEEP: &str = "RangeError: expressions read through more than 8 other expressions";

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
        Some(PropertyValue::Scalar(v)) => v,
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
        Some(PropertyValue::Vec2(v)) => v,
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
    match expressed(items, id, vp, PropertyValue::Vec2(post), c, s).value {
        PropertyValue::Vec2(v) => v,
        _ => post,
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
    match expressed(items, id, p, PropertyValue::Scalar(post), c, s).value {
        PropertyValue::Scalar(v) => v,
        _ => post,
    }
}

fn referenced_linkable(
    items: &dyn Items,
    id: &str,
    target: &PropertyId,
    c: Context,
    s: &mut State,
) -> Option<PropertyValue> {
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
        Some(PropertyValue::Vec2(vector_of(&post, &node.base, target)))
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
        Some(PropertyValue::Scalar(get(&post, target)))
    }
}

/// What an expression gave: its value, or the value before it with the error that made it fall
/// back.
struct Outcome {
    value: PropertyValue,
    error: Option<Diagnostic>,
}

impl Outcome {
    fn ok(value: PropertyValue) -> Self {
        Self { value, error: None }
    }

    fn failed(pre: PropertyValue, error: Diagnostic) -> Self {
        Self {
            value: pre,
            error: Some(error),
        }
    }
}

fn expressed(
    items: &dyn Items,
    id: &str,
    target: &PropertyId,
    pre: PropertyValue,
    c: Context,
    s: &mut State,
) -> Outcome {
    let Some(e) = expression_for(keyframes_of(items, id), target) else {
        return Outcome::ok(pre);
    };
    let program = match e.program() {
        Some(Ok(program)) => program,
        Some(Err(error)) => return Outcome::failed(pre, error.clone()),
        None => return expressed_legacy(items, id, target, e.source(), pre, c, s),
    };
    let dependency = Dependency::Expression(id.to_string(), target.clone());
    let key = (dependency.clone(), c.frame.to_bits());
    if let Some(v) = s.expressions.get(&key) {
        return Outcome::ok(v.clone());
    }
    if let Some(f) = s.failures.get(&key) {
        // What running it again would do to the reader: spend the rest of the budget or stack,
        // meet the cycle again.
        if f.error.message == expression::BUDGET_MESSAGE {
            s.budget = 0;
        } else if f.error.message == expression::STACK_MESSAGE {
            s.out_of_stack = true;
        }
        if f.cycled {
            s.cycles += 1;
        }
        return Outcome::failed(pre, f.error.clone());
    }
    if s.active.contains(&dependency) || s.depth >= MAX_CHAIN {
        s.cycles += 1;
        let message = if s.depth >= MAX_CHAIN {
            TOO_DEEP
        } else {
            CYCLE
        };
        return Outcome::failed(pre, Diagnostic::whole(message));
    }
    if s.depth == 0 {
        s.top();
    }
    let canvas = items.node(id).map_or((0.0, 0.0), |n| n.canvas);
    let (cycles, native_depth) = (s.cycles, s.native_depth);
    s.active.insert(dependency.clone());
    s.depth += 1;
    let result = program.evaluate(
        &mut GraphHost {
            items,
            c,
            s: &mut *s,
            canvas,
        },
        &Input {
            layer: Rc::from(id),
            property: target,
            frame: c.frame,
            value: &pre,
        },
    );
    s.depth -= 1;
    s.active.remove(&dependency);
    s.native_depth = native_depth;
    match result {
        Ok(value) => {
            s.expressions.insert(key, value.clone());
            Outcome::ok(value)
        }
        Err(error) => {
            let cycled = s.cycles != cycles;
            let ran_out = error.message == expression::BUDGET_MESSAGE
                || error.message == expression::STACK_MESSAGE;
            if error.message == expression::STACK_MESSAGE {
                s.out_of_stack = true;
            }
            // From the top (the whole budget and stack, nothing above it) every error is the one
            // a reader would meet; below it only one that met neither a limit nor a cycle is.
            if s.depth == 0 || !(cycled || ran_out) {
                s.failures.insert(
                    key,
                    Failure {
                        error: error.clone(),
                        cycled,
                    },
                );
            }
            Outcome::failed(pre, error)
        }
    }
}

/// An expression in the 0.1.11 language: native units, reads of evaluated transform properties
/// only, and a result of the target's kind (a number or a 2D vector).
fn expressed_legacy(
    items: &dyn Items,
    id: &str,
    target: &PropertyId,
    source: &str,
    pre: PropertyValue,
    c: Context,
    s: &mut State,
) -> Outcome {
    use expression::legacy::{self, Value};
    let legacy_pre = match pre {
        PropertyValue::Scalar(v) => Value::Scalar(v),
        PropertyValue::Vec2(v) => Value::Vector(v),
        _ => {
            return Outcome::failed(
                pre,
                Diagnostic::whole("Expression target is not a number or a vector"),
            );
        }
    };
    let dependency = Dependency::Expression(id.to_string(), target.clone());
    let key = (dependency.clone(), c.frame.to_bits());
    if let Some(v) = s.expressions.get(&key) {
        return Outcome::ok(v.clone());
    }
    if s.active.contains(&dependency) || s.depth >= MAX_CHAIN {
        s.cycles += 1;
        return Outcome::failed(pre, Diagnostic::whole("Expression dependency cycle"));
    }
    if s.depth == 0 {
        s.top();
    }
    // Its own recursion runs below the expressions it reads.
    let native_depth = s.native_depth;
    s.native_depth = native_depth + NESTED_DEPTH + legacy::MAX_DEPTH as u32;
    s.active.insert(dependency.clone());
    s.depth += 1;
    let (value, error) = {
        let mut resolve = |item: &str, name: &str| {
            let property = PropertyRegistry::parse_id(name)
                .filter(PropertyRegistry::is_evaluated_transform_linkable)?;
            match referenced_linkable(items, item, &property, c, s)? {
                PropertyValue::Scalar(v) => Some(Value::Scalar(v)),
                PropertyValue::Vec2(v) => Some(Value::Vector(v)),
                _ => None,
            }
        };
        legacy::evaluate(
            source,
            &mut legacy::Context {
                pre_value: legacy_pre,
                global_frame: c.frame,
                fps: c.fps,
                resolve: &mut resolve,
            },
        )
    };
    s.depth -= 1;
    s.active.remove(&dependency);
    s.native_depth = native_depth;
    let value = match (value, target.kind()) {
        (Value::Scalar(v), PropertyKind::Scalar) => PropertyValue::Scalar(v),
        (Value::Vector(v), PropertyKind::Vec2) => PropertyValue::Vec2(v),
        _ => {
            return Outcome::failed(
                pre,
                Diagnostic::whole(
                    error.unwrap_or_else(|| "Expression result has the wrong value type".into()),
                ),
            );
        }
    };
    if let Some(error) = error {
        return Outcome::failed(pre, Diagnostic::whole(error));
    }
    s.expressions.insert(key, value.clone());
    Outcome::ok(value)
}

/// The value of a property at `c`, after links and its expression, or before its expression
/// when `pre_expression`. A value that met an expression cycle on the way is an error.
fn property_at(
    items: &dyn Items,
    id: &str,
    property: &PropertyId,
    c: Context,
    s: &mut State,
    pre_expression: bool,
) -> Result<PropertyValue, String> {
    let cycles = s.cycles;
    let value = property_in(items, id, property, c, s, pre_expression);
    if s.cycles != cycles {
        return Err(CYCLE.into());
    }
    value
}

fn property_in(
    items: &dyn Items,
    id: &str,
    property: &PropertyId,
    c: Context,
    s: &mut State,
    pre_expression: bool,
) -> Result<PropertyValue, String> {
    let missing = || format!("ReferenceError: there is no layer {id} in this composition");
    let node = items.node(id).ok_or_else(missing)?;
    if PropertyRegistry::is_evaluated_transform_linkable(property) {
        let value = if pre_expression {
            pre_transform(items, id, &node, property, c, s)
        } else {
            referenced_linkable(items, id, property, c, s)
        };
        return value.ok_or_else(missing);
    }
    let pre = layer_property(items, &node, id, property, c).ok_or_else(|| {
        format!(
            "TypeError: the layer {id} has no property {}",
            PropertyRegistry::canonical_key(property)
        )
    })?;
    if pre_expression {
        return Ok(pre);
    }
    Ok(expressed(items, id, property, pre, c, s).value)
}

/// A transform property's value before its own expression: keyframes, then its link.
fn pre_transform(
    items: &dyn Items,
    id: &str,
    node: &Node<'_>,
    target: &PropertyId,
    c: Context,
    s: &mut State,
) -> Option<PropertyValue> {
    let t = bare_keyframes(node, c);
    if target.kind() == PropertyKind::Vec2 {
        let pre = vector_of(&t, &node.base, target);
        Some(PropertyValue::Vec2(linked_vector(
            items, id, target, pre, c, s,
        )))
    } else {
        let pre = get(&t, target);
        Some(PropertyValue::Scalar(linked_scalar(
            items, id, target, pre, c, s,
        )))
    }
}

/// A property that is not a transform, before its expression: an Expression Control's value,
/// or the layer's content (text, shape, effect parameter, crop) with its keyframes.
fn layer_property(
    items: &dyn Items,
    node: &Node<'_>,
    id: &str,
    property: &PropertyId,
    c: Context,
) -> Option<PropertyValue> {
    let k = node.keyframes;
    let relative = c.frame - node.from;
    if let PropertyId::ExpressionControl { control_id, .. } = property {
        let control = k?.controls.iter().find(|x| &x.id == control_id)?;
        return Some(keyed_value(
            k,
            property,
            control.value.clone(),
            relative,
            c.fps,
        ));
    }
    let layer = items.scope()?.timeline.layer(id)?;
    match &layer.content {
        Content::Text(style) if crate::compose::is_text_property(property) => {
            let style = crate::compose::animated_text(style, k, relative).ok()?;
            crate::compose::text_property(&style, property)
        }
        Content::Shape(style) if crate::compose::is_shape_property(property) => {
            let style = crate::shape::animated_shape(style, k, relative);
            crate::compose::shape_property(&style, property)
        }
        _ => crate::compose::static_property(layer, property)
            .map(|base| keyed_value(k, property, base, relative, c.fps)),
    }
}

/// `base` with the item's keyframes for `property` applied (scalar and 2D lanes interpolate in
/// `keyframes.rs`; other kinds hold their value).
pub(crate) fn keyed_value(
    k: Option<&ItemKeyframes>,
    property: &PropertyId,
    base: PropertyValue,
    relative: f64,
    fps: f64,
) -> PropertyValue {
    let Some(lane) = k.map(|k| k.lane(property)).filter(|l| !l.is_empty()) else {
        return base;
    };
    match base {
        PropertyValue::Scalar(b) => PropertyValue::Scalar(interpolate(lane, relative, b)),
        PropertyValue::Vec2(b) => {
            PropertyValue::Vec2(interpolate_vector(property, lane, relative, b, fps))
        }
        other => other,
    }
}

/// The value of `property` on the item `id` at the composition frame `frame`, with its
/// keyframes, link and expression applied (an expression that fails falls back to the value
/// before it).
pub fn property_value(
    items: &dyn Items,
    id: &str,
    property: &PropertyId,
    frame: f64,
    fps: f64,
) -> Result<PropertyValue, String> {
    property_at(
        items,
        id,
        property,
        Context { frame, fps },
        &mut State::default(),
        false,
    )
}

/// An expression's outcome at one frame, for the editor: the value before and after it, and
/// the error that made it fall back to the value before.
#[derive(Clone, Debug, PartialEq)]
pub struct ExpressionReport {
    pub pre: PropertyValue,
    pub value: PropertyValue,
    pub error: Option<Diagnostic>,
}

pub fn expression_report(
    items: &dyn Items,
    id: &str,
    property: &PropertyId,
    frame: f64,
    fps: f64,
) -> Option<ExpressionReport> {
    let node = items.node(id)?;
    let expression = node
        .keyframes?
        .expressions
        .iter()
        .find(|e| &e.target == property)?;
    let c = Context { frame, fps };
    let mut s = State::default();
    let pre = match property_at(items, id, property, c, &mut s, true) {
        Ok(pre) => pre,
        Err(message) => {
            return Some(ExpressionReport {
                pre: PropertyValue::Scalar(0.0),
                value: PropertyValue::Scalar(0.0),
                error: Some(Diagnostic::whole(message)),
            });
        }
    };
    if !expression.enabled {
        return Some(ExpressionReport {
            value: pre.clone(),
            pre,
            error: expression.program().and_then(Result::err).cloned(),
        });
    }
    let out = expressed(items, id, property, pre.clone(), c, &mut s);
    Some(ExpressionReport {
        pre,
        value: out.value,
        error: out.error,
    })
}

/// The text style a layer draws at `frame`: its keyframes, then its text properties'
/// expressions (`sourceText`, `textColor`, `fontSize`, ...).
pub fn text_style(
    items: &dyn Items,
    layer: &Layer,
    style: &TextStyle,
    frame: f64,
    fps: f64,
) -> Result<TextStyle, String> {
    text_style_in(
        items,
        layer,
        style,
        Context { frame, fps },
        &mut State::default(),
    )
}

fn text_style_in(
    items: &dyn Items,
    layer: &Layer,
    style: &TextStyle,
    c: Context,
    s: &mut State,
) -> Result<TextStyle, String> {
    let k = items.node(&layer.id).and_then(|n| n.keyframes);
    let mut out = crate::compose::animated_text(style, k, c.frame - layer.from as f64)?;
    for e in k.map_or(&[][..], |k| k.expressions.as_slice()) {
        if !e.enabled || !crate::compose::is_text_property(&e.target) {
            continue;
        }
        let Some(pre) = crate::compose::text_property(&out, &e.target) else {
            continue;
        };
        let value = expressed(items, &layer.id, &e.target, pre, c, s).value;
        crate::compose::set_text_property(&mut out, &e.target, &value);
    }
    Ok(out)
}

/// The shape style a layer draws at `frame`: its keyframes, then its shape properties'
/// expressions (`fillColor`, `strokeColor`, `trimPathEnd`, ...).
pub fn shape_style(
    items: &dyn Items,
    layer: &Layer,
    style: &crate::shape::ShapeStyle,
    frame: f64,
    fps: f64,
) -> crate::shape::ShapeStyle {
    let c = Context { frame, fps };
    let mut s = State::default();
    let k = items.node(&layer.id).and_then(|n| n.keyframes);
    let mut out = crate::shape::animated_shape(style, k, frame - layer.from as f64);
    for e in k.map_or(&[][..], |k| k.expressions.as_slice()) {
        if !e.enabled || !crate::compose::is_shape_property(&e.target) {
            continue;
        }
        let Some(pre) = crate::compose::shape_property(&out, &e.target) else {
            continue;
        };
        let value = expressed(items, &layer.id, &e.target, pre, c, &mut s).value;
        crate::compose::set_shape_property(&mut out, &e.target, &value);
    }
    out
}

/// A layer's effect parameters at `frame` with their expressions applied.
pub fn expressed_effects(
    items: &dyn Items,
    layer_id: &str,
    effects: &mut [crate::effects::Effect],
    frame: f64,
    fps: f64,
) {
    let Some(k) = items.node(layer_id).and_then(|n| n.keyframes) else {
        return;
    };
    let c = Context { frame, fps };
    let mut s = State::default();
    for e in k.expressions.iter().filter(|e| e.enabled) {
        let PropertyId::Effect {
            effect_id,
            param_key,
            ..
        } = &e.target
        else {
            continue;
        };
        let Some(effect) = effects.iter_mut().find(|x| &x.id == effect_id) else {
            continue;
        };
        let Some(pre) = effect
            .params
            .get(param_key)
            .and_then(|p| effect_param_value_for(&effect.kind, param_key, p))
            .or_else(|| {
                crate::effects::color_param_default(&effect.kind, param_key)
                    .map(PropertyValue::ColorRgba)
            })
        else {
            continue;
        };
        let value = expressed(items, layer_id, &e.target, pre, c, &mut s).value;
        if let Some(param) = param_of_value(&value) {
            effect.params.insert(param_key.clone(), param);
        }
    }
}

pub(crate) fn effect_param_value_for(
    effect_kind: &str,
    param_key: &str,
    param: &crate::effects::Param,
) -> Option<PropertyValue> {
    use crate::effects::Param;
    if let (Param::Text(hex), Some(fallback)) = (
        param,
        crate::effects::color_param_default(effect_kind, param_key),
    ) {
        return Some(PropertyValue::ColorRgba(crate::cube::parse_hex_color_rgba(
            hex, fallback,
        )));
    }
    Some(match param {
        Param::Number(v) => PropertyValue::Scalar(*v),
        Param::Bool(v) => PropertyValue::Bool(*v),
        Param::Text(v) => PropertyValue::Text(v.clone()),
    })
}

fn param_of_value(value: &PropertyValue) -> Option<crate::effects::Param> {
    use crate::effects::Param;
    Some(match value {
        PropertyValue::Scalar(v) => Param::Number(*v),
        PropertyValue::Bool(v) => Param::Bool(*v),
        PropertyValue::Text(v) | PropertyValue::Enum(v) => Param::Text(v.clone()),
        PropertyValue::ColorRgba([r, g, b, a]) => {
            let byte = |v: f32| (f64::from(v).clamp(0.0, 1.0) * 255.0).round() as u8;
            let (rb, gb, bb, ab) = (byte(*r), byte(*g), byte(*b), byte(*a));
            if ab == 255 {
                Param::Text(format!("#{rb:02x}{gb:02x}{bb:02x}"))
            } else {
                Param::Text(format!("#{rb:02x}{gb:02x}{bb:02x}{ab:02x}"))
            }
        }
        _ => return None,
    })
}

/// The `Host` an expression reads the project through. Reads in the composition being
/// evaluated share its memo and guards; reads in another composition run on that
/// composition's items with a fresh memo but the same budget, depth and cycle count.
struct GraphHost<'i, 's> {
    items: &'i dyn Items,
    c: Context,
    s: &'s mut State,
    /// The evaluated item's composition size, for item sets without a scope.
    canvas: (f64, f64),
}

/// The items a `LayerRef` names: the evaluated composition's, or another composition's.
enum Place<'p> {
    Here,
    There(crate::compose::Scene<'p>),
}

impl<'i> GraphHost<'i, '_> {
    fn place(&self, comp: Option<&str>) -> Option<Place<'i>> {
        let items: &'i dyn Items = self.items;
        let Some(comp) = comp else {
            return Some(Place::Here);
        };
        let scope = items.scope()?;
        if scope.comp == Some(comp) {
            return Some(Place::Here);
        }
        crate::compose::Scene::composition(scope.project, comp, scope.measurer).map(Place::There)
    }

    /// Runs `f` on the items `comp` names, at that composition's frame rate.
    fn on<R>(
        &mut self,
        comp: Option<&str>,
        f: impl FnOnce(&dyn Items, &mut State, f64) -> R,
    ) -> Option<R> {
        match self.place(comp)? {
            Place::Here => Some(f(self.items, self.s, self.c.fps)),
            Place::There(scene) => {
                let mut sub = State {
                    budget: self.s.budget,
                    depth: self.s.depth,
                    native_depth: self.s.native_depth,
                    out_of_stack: self.s.out_of_stack,
                    ..State::default()
                };
                let out = f(&scene, &mut sub, scene.fps);
                self.s.budget = sub.budget;
                self.s.cycles += sub.cycles;
                self.s.out_of_stack |= sub.out_of_stack;
                Some(out)
            }
        }
    }

    fn here_comp(&self) -> CompInfo {
        match self.items.scope() {
            Some(scope) => comp_info(&scope, self.c.fps),
            None => CompInfo {
                name: String::new(),
                width: self.canvas.0,
                height: self.canvas.1,
                fps: self.c.fps,
                duration_frames: 0.0,
                num_layers: 0,
            },
        }
    }
}

fn comp_info(scope: &Scope<'_>, fps: f64) -> CompInfo {
    let duration = match scope.comp.and_then(|id| scope.project.compositions.get(id)) {
        Some(comp) => comp.duration_in_frames as f64,
        None => scope.project.length_in_frames() as f64,
    };
    CompInfo {
        name: scope.comp.unwrap_or_default().to_string(),
        width: scope.logical.0,
        height: scope.logical.1,
        fps,
        duration_frames: duration,
        num_layers: scope.timeline.layers().len(),
    }
}

/// A timeline's layers in After Effects index order: the top of the stack first (tracks by
/// ascending order, then by start frame).
fn indexed_layers(timeline: &Timeline) -> Vec<&Layer> {
    let order = |track: &str| {
        timeline
            .tracks
            .iter()
            .find(|t| t.id == track)
            .map_or(0.0, |t| t.order)
    };
    let mut layers: Vec<&Layer> = timeline.layers().iter().collect();
    layers.sort_by(|a, b| {
        order(&a.track_id)
            .total_cmp(&order(&b.track_id))
            .then(a.from.cmp(&b.from))
    });
    layers
}

fn layer_info(items: &dyn Items, id: &str) -> Option<LayerInfo> {
    let node = items.node(id)?;
    let timeline = items.scope().map(|scope| scope.timeline);
    let layer = timeline.and_then(|t| t.layer(id));
    let index = timeline
        .and_then(|t| indexed_layers(t).iter().position(|l| l.id == id))
        .map_or(0, |i| i + 1);
    let duration = layer.map_or(0.0, |l| l.duration_in_frames as f64);
    Some(LayerInfo {
        name: id.to_string(),
        index,
        in_frame: node.from,
        out_frame: node.from + duration,
        start_frame: node.from,
        width: node.base.width,
        height: node.base.height,
        parent: node.binding.and_then(|b| b.parent.as_deref()).map(Rc::from),
    })
}

fn keys_in(items: &dyn Items, s: &mut State, id: &str, p: &PropertyId, fps: f64) -> Vec<Key> {
    let Some(node) = items.node(id) else {
        return Vec::new();
    };
    let Some(k) = node.keyframes else {
        return Vec::new();
    };
    let own = k.lane(p);
    if !own.is_empty() {
        return own
            .iter()
            .map(|kf| Key {
                frame: kf.frame + node.from,
                value: kf.value.clone(),
            })
            .collect();
    }
    // A 2D transform property keyed through its components: one key per component key.
    let components = match p {
        PropertyId::Position | PropertyId::Scale | PropertyId::Anchor => {
            let (a, b) = vector_components(p);
            [a, b]
        }
        _ => return Vec::new(),
    };
    let mut frames: Vec<f64> = components
        .iter()
        .flat_map(|c| k.lane(c).iter().map(|kf| kf.frame))
        .collect();
    frames.sort_by(f64::total_cmp);
    frames.dedup();
    frames
        .into_iter()
        .filter_map(|f| {
            let frame = f + node.from;
            property_at(items, id, p, Context { frame, fps }, s, true)
                .ok()
                .map(|value| Key { frame, value })
        })
        .collect()
}

fn effects_of(items: &dyn Items, id: &str) -> Vec<(String, EffectInfo)> {
    let mut list = Vec::new();
    if let Some(layer) = items.scope().and_then(|scope| scope.timeline.layer(id)) {
        for e in &layer.effects {
            let params = e
                .params
                .keys()
                .map(|key| {
                    (
                        key.clone(),
                        PropertyId::Effect {
                            gpu_effect_type: e.kind.clone(),
                            effect_id: e.id.clone(),
                            param_key: key.clone(),
                        },
                    )
                })
                .collect();
            list.push((
                e.id.clone(),
                EffectInfo {
                    name: e.kind.clone(),
                    params,
                },
            ));
        }
    }
    if let Some(k) = items.node(id).and_then(|n| n.keyframes) {
        for control in &k.controls {
            list.push((
                control.id.clone(),
                EffectInfo {
                    name: control.name.clone(),
                    params: vec![(control.kind.param_name().to_string(), control.property())],
                },
            ));
        }
    }
    list
}

fn source_rect_in(items: &dyn Items, s: &mut State, id: &str, c: Context) -> Option<[f64; 4]> {
    let node = items.node(id)?;
    let local = local_in(items, id, node, c, s);
    let scope = items.scope();
    let Some(layer) = scope.and_then(|scope| scope.timeline.layer(id)) else {
        return Some([0.0, 0.0, local.width, local.height]);
    };
    match &layer.content {
        Content::Text(style) => {
            let m = scope?.measurer?;
            let style = text_style_in(items, layer, style, c, s).ok()?;
            Some(crate::compose::text_rect(
                &style,
                local.width,
                local.height,
                m,
            ))
        }
        _ => Some([0.0, 0.0, local.width, local.height]),
    }
}

fn layer_to_comp_in(
    items: &dyn Items,
    s: &mut State,
    id: &str,
    c: Context,
    comp: (f64, f64),
) -> Option<[f64; 6]> {
    let node = items.node(id)?;
    let (w, h) = (node.base.width, node.base.height);
    if w.abs() < MIN_DIMENSION || h.abs() < MIN_DIMENSION {
        return None;
    }
    // The world affine maps the centred unit box; layer space counts pixels of the unscaled box
    // from its top-left corner and composition space from the composition's top-left corner.
    let m = world_affine_in(items, id, node, c, s).affine;
    Some([
        m.a / w,
        m.b / w,
        m.c / h,
        m.d / h,
        m.e - (m.a + m.c) / 2.0 + comp.0 / 2.0,
        m.f - (m.b + m.d) / 2.0 + comp.1 / 2.0,
    ])
}

impl expression::Host for GraphHost<'_, '_> {
    fn charge(&mut self, operations: u64) -> bool {
        if self.s.budget >= operations {
            self.s.budget -= operations;
            true
        } else {
            self.s.budget = 0;
            false
        }
    }

    fn native_depth(&mut self) -> u32 {
        self.s.native_depth
    }

    fn reading_at(&mut self, native_depth: u32) {
        self.s.native_depth = native_depth.saturating_add(NESTED_DEPTH);
    }

    fn out_of_stack(&mut self) -> bool {
        self.s.out_of_stack
    }

    fn comp(&mut self, comp: Option<&str>) -> Option<CompInfo> {
        match self.place(comp)? {
            Place::Here => Some(self.here_comp()),
            Place::There(scene) => scene.scope().map(|scope| comp_info(&scope, scene.fps)),
        }
    }

    fn layer_id(&mut self, comp: Option<&str>, key: Lookup<'_>) -> Option<Rc<str>> {
        self.on(comp, |items, _, _| match key {
            Lookup::Name(name) => items.node(name).map(|_| Rc::from(name)),
            Lookup::Index(index) => {
                let timeline = items.scope()?.timeline;
                indexed_layers(timeline)
                    .get(index.checked_sub(1)?)
                    .map(|l| Rc::from(l.id.as_str()))
            }
        })
        .flatten()
    }

    fn layer(&mut self, layer: &LayerRef) -> Option<LayerInfo> {
        self.on(layer.comp.as_deref(), |items, _, _| {
            layer_info(items, &layer.item)
        })
        .flatten()
    }

    fn value(
        &mut self,
        layer: &LayerRef,
        property: &PropertyId,
        frame: f64,
        pre_expression: bool,
    ) -> Result<PropertyValue, String> {
        self.on(layer.comp.as_deref(), |items, s, fps| {
            property_at(
                items,
                &layer.item,
                property,
                Context { frame, fps },
                s,
                pre_expression,
            )
        })
        .unwrap_or_else(|| {
            Err(format!(
                "ReferenceError: there is no composition {}",
                layer.comp.as_deref().unwrap_or_default()
            ))
        })
    }

    fn keys(&mut self, layer: &LayerRef, property: &PropertyId) -> Vec<Key> {
        self.on(layer.comp.as_deref(), |items, s, fps| {
            keys_in(items, s, &layer.item, property, fps)
        })
        .unwrap_or_default()
    }

    fn effect(&mut self, layer: &LayerRef, key: Lookup<'_>) -> Option<EffectInfo> {
        self.on(layer.comp.as_deref(), |items, _, _| {
            let list = effects_of(items, &layer.item);
            match key {
                Lookup::Name(name) => list
                    .into_iter()
                    .find(|(id, info)| info.name == name || id == name)
                    .map(|(_, info)| info),
                Lookup::Index(index) => list
                    .into_iter()
                    .nth(index.checked_sub(1)?)
                    .map(|(_, info)| info),
            }
        })
        .flatten()
    }

    fn source_rect(
        &mut self,
        layer: &LayerRef,
        frame: f64,
        _include_extents: bool,
    ) -> Option<[f64; 4]> {
        self.on(layer.comp.as_deref(), |items, s, fps| {
            source_rect_in(items, s, &layer.item, Context { frame, fps })
        })
        .flatten()
    }

    fn layer_to_comp(&mut self, layer: &LayerRef, frame: f64) -> Option<[f64; 6]> {
        let size = self
            .comp(layer.comp.as_deref())
            .map(|c| (c.width, c.height))?;
        self.on(layer.comp.as_deref(), |items, s, fps| {
            layer_to_comp_in(items, s, &layer.item, Context { frame, fps }, size)
        })
        .flatten()
    }

    fn property_id(&mut self, key: &str) -> Option<PropertyId> {
        PropertyRegistry::parse_id(key)
    }

    fn property_key(&mut self, property: &PropertyId) -> String {
        PropertyRegistry::canonical_key(property)
    }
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
    s: &mut State,
) -> ResolvedTransform {
    let mut v = Vectors {
        // Seed from both vector and scalar lanes so vector links/expressions read scalar
        // keyframes when no vector lane exists, while vector lanes still take precedence.
        result: k.transform_raw(base, frame, c.fps),
        position: !k.lane(&PropertyId::Position).is_empty(),
        scale: !k.lane(&PropertyId::Scale).is_empty(),
        anchor: !k.lane(&PropertyId::Anchor).is_empty(),
    };
    for p in &VECTORS {
        if k.links.iter().any(|l| &l.target == p && l.enabled) {
            let pre = v.value(p, base);
            let value = linked_vector(items, id, p, pre, c, s);
            v.apply(p, value, base);
        }
    }
    for p in &VECTORS {
        if k.expressions.iter().any(|e| &e.target == p && e.enabled) {
            let pre = PropertyValue::Vec2(v.value(p, base));
            if let PropertyValue::Vec2(value) = expressed(items, id, p, pre, c, s).value {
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
        let post = linked_scalar(items, id, p, pre, c, s);
        let value = match expressed(items, id, p, PropertyValue::Scalar(post), c, s).value {
            PropertyValue::Scalar(e) => e,
            _ => post,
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
    c: Context,
    state: &mut Hierarchy,
    s: &mut State,
) -> Option<WorldTransform> {
    if let Some(t) = state.cache.get(id) {
        return Some(*t);
    }
    let node = match own {
        Some(node) => node,
        None => items.node(id)?,
    };
    let own = local_in(items, id, node, c, s);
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
        Some(parent) => hierarchy(items, parent, None, c, state, s),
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
