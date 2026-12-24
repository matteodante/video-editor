use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::expression::{
    self, CompInfo, Diagnostic, EffectInfo, Input, Key, LayerInfo, LayerRef, Lookup, Program,
    js_hypot, js_max,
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

/// Evaluate world transform with optional Auto-Orient Along Path tangent rotation applied.
pub fn world_with_auto_orient(
    items: &dyn Items,
    id: &str,
    frame: f64,
    fps: f64,
    mode: crate::auto_orient::AutoOrientMode,
) -> Option<ResolvedTransform> {
    let node = items.node(id)?;
    let already_applied = items
        .scope()
        .and_then(|sc| sc.timeline.layer(id))
        .is_some_and(|l| {
            l.auto_orient == mode && mode == crate::auto_orient::AutoOrientMode::AlongPath
        });
    let resolved = world_of(items, id, node, frame, fps);
    if already_applied {
        Some(resolved)
    } else {
        Some(crate::auto_orient::apply_auto_orient(
            resolved,
            node.keyframes,
            frame - node.from,
            fps,
            mode,
        ))
    }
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

fn world_affine_in<'a>(
    items: &'a dyn Items,
    id: &'a str,
    node: Node<'a>,
    c: Context,
    s: &mut State,
) -> WorldTransform {
    hierarchy(items, id, Some(node), c, s).unwrap_or(WorldTransform {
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
    let mut resolved = apply_post_motion(resolved, &node, c);
    if let Some(mode) = items
        .scope()
        .and_then(|sc| sc.timeline.layer(id))
        .map(|l| l.auto_orient)
        && mode == crate::auto_orient::AutoOrientMode::AlongPath
    {
        resolved =
            crate::auto_orient::apply_auto_orient(resolved, node.keyframes, relative, c.fps, mode);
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

/// One evaluation's memo and guards. Expressions read through each other with one shared
/// operation budget and one native stack (both reset when a top-level expression starts), a
/// chain-depth limit, a cycle count, and a too-deep count: a value whose evaluation met a cycle
/// or the chain-depth limit is an error for the expression that read it.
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
    too_deep: u64,
    /// The evaluator's native depth at the read now running, plus [`NESTED_DEPTH`]: where an
    /// expression that read runs starts.
    native_depth: u32,
    /// An expression this chain read hit the evaluator's recursion cap.
    out_of_stack: bool,
    /// An expression or chain walk exhausted the shared operation budget.
    out_of_budget: bool,
}

impl State {
    /// A top-level expression starts: the whole budget and stack are its own.
    fn top(&mut self) {
        self.budget = expression::MAX_OPERATIONS;
        self.native_depth = 0;
        self.out_of_stack = false;
        self.out_of_budget = false;
    }

    /// Charges one hop of a parent or property-link chain walk when running inside an expression.
    fn spend_hop(&mut self) -> bool {
        if self.budget > 0 {
            self.budget -= 1;
            true
        } else {
            self.out_of_budget = true;
            false
        }
    }
}

/// An expression's error at one frame, kept for the rest of the resolution: a reader meets it
/// again without running the expression again.
struct Failure {
    error: Diagnostic,
    /// It met a cycle, as each of its readers does.
    cycled: bool,
    /// It hit the expression chain-depth limit, as each of its readers does.
    too_deep: bool,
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

#[derive(Clone, Copy)]
enum LinkPre {
    Scalar(f64),
    Vec2([f64; 2]),
}

impl LinkPre {
    fn into_value(self) -> PropertyValue {
        match self {
            Self::Scalar(v) => PropertyValue::Scalar(v),
            Self::Vec2(v) => PropertyValue::Vec2(v),
        }
    }

    fn kind(self) -> PropertyKind {
        match self {
            Self::Scalar(_) => PropertyKind::Scalar,
            Self::Vec2(_) => PropertyKind::Vec2,
        }
    }
}

/// Compact representation of the 12 transform properties that participate in linkable resolution.
#[derive(Clone, Copy)]
enum TransformProp {
    X,
    Y,
    Width,
    Height,
    AnchorX,
    AnchorY,
    Rotation,
    Opacity,
    CornerRadius,
    Position,
    Scale,
    Anchor,
}

impl TransformProp {
    fn from_id(p: &PropertyId) -> Option<Self> {
        Some(match p {
            PropertyId::X => Self::X,
            PropertyId::Y => Self::Y,
            PropertyId::Width => Self::Width,
            PropertyId::Height => Self::Height,
            PropertyId::AnchorX => Self::AnchorX,
            PropertyId::AnchorY => Self::AnchorY,
            PropertyId::Rotation => Self::Rotation,
            PropertyId::Opacity => Self::Opacity,
            PropertyId::CornerRadius => Self::CornerRadius,
            PropertyId::Position => Self::Position,
            PropertyId::Scale => Self::Scale,
            PropertyId::Anchor => Self::Anchor,
            _ => return None,
        })
    }

    fn to_id(self) -> PropertyId {
        match self {
            Self::X => PropertyId::X,
            Self::Y => PropertyId::Y,
            Self::Width => PropertyId::Width,
            Self::Height => PropertyId::Height,
            Self::AnchorX => PropertyId::AnchorX,
            Self::AnchorY => PropertyId::AnchorY,
            Self::Rotation => PropertyId::Rotation,
            Self::Opacity => PropertyId::Opacity,
            Self::CornerRadius => PropertyId::CornerRadius,
            Self::Position => PropertyId::Position,
            Self::Scale => PropertyId::Scale,
            Self::Anchor => PropertyId::Anchor,
        }
    }
}

struct LinkFrame {
    key: (Dependency, u64),
    pre: LinkPre,
}

struct ReferencedFrame<'a> {
    id: &'a str,
    node: Node<'a>,
    target: PropertyId,
    c: Context,
    t: ResolvedTransform,
    ax_explicit: bool,
    ay_explicit: bool,
    steps: [Option<TransformProp>; 6],
    step_count: usize,
    next_step: usize,
    awaiting: Option<TransformProp>,
}

impl ReferencedFrame<'_> {
    fn finish_step(
        &mut self,
        items: &dyn Items,
        prop: &PropertyId,
        post: PropertyValue,
        s: &mut State,
    ) {
        let base = &self.node.base;
        let val = expressed(items, self.id, prop, post.clone(), self.c, s).value;
        if prop.kind() == PropertyKind::Vec2 {
            let v = match (val, post) {
                (PropertyValue::Vec2(v), _) | (_, PropertyValue::Vec2(v)) => v,
                _ => vector_of(&self.t, base, prop),
            };
            apply_vector(&mut self.t, base, prop, v);
        } else {
            let v = match (val, post) {
                (PropertyValue::Scalar(v), _) | (_, PropertyValue::Scalar(v)) => v,
                _ => get(&self.t, prop),
            };
            set(&mut self.t, prop, v);
        }
    }

    fn finalize(mut self) -> PropertyValue {
        self.t.rescale_anchor(
            &self.node.base,
            self.ax_explicit,
            self.ay_explicit,
            true,
            true,
        );
        let post = apply_post_motion(self.t, &self.node, self.c);
        transform_prop_value(&post, &self.node.base, &self.target)
    }
}

enum LinkStart<'a> {
    Resolved(PropertyValue),
    Push(Box<(LinkFrame, ReferencedFrame<'a>)>),
}

enum WorkFrame<'a> {
    Link(Box<LinkFrame>),
    Referenced(Box<ReferencedFrame<'a>>),
}

fn transform_prop_value(
    t: &ResolvedTransform,
    base: &ResolvedTransform,
    prop: &PropertyId,
) -> PropertyValue {
    if prop.kind() == PropertyKind::Vec2 {
        PropertyValue::Vec2(vector_of(t, base, prop))
    } else {
        PropertyValue::Scalar(get(t, prop))
    }
}

fn transform_prop_pre(
    t: &ResolvedTransform,
    base: &ResolvedTransform,
    prop: &PropertyId,
) -> LinkPre {
    if prop.kind() == PropertyKind::Vec2 {
        LinkPre::Vec2(vector_of(t, base, prop))
    } else {
        LinkPre::Scalar(get(t, prop))
    }
}

fn referenced_steps(
    k: Option<&ItemKeyframes>,
    target: &PropertyId,
    ax_explicit: bool,
    ay_explicit: bool,
) -> ([Option<TransformProp>; 6], usize) {
    let mut steps: [Option<TransformProp>; 6] = [None; 6];
    let mut len = 0usize;
    let mut push = |p: &PropertyId| {
        if has_graph(k, p)
            && let Some(tp) = TransformProp::from_id(p)
            && let Some(slot) = steps.get_mut(len)
        {
            *slot = Some(tp);
            len += 1;
        }
    };
    if target.kind() == PropertyKind::Vec2 {
        push(target);
        let (px, py) = vector_components(target);
        push(&px);
        push(&py);
        if *target == PropertyId::Anchor && (!ax_explicit || !ay_explicit) {
            push(&PropertyId::Scale);
            push(&PropertyId::Width);
            push(&PropertyId::Height);
        }
    } else {
        if let Some(vp) = parent_vector_of(target) {
            push(&vp);
        }
        push(target);
        if matches!(target, PropertyId::AnchorX | PropertyId::AnchorY)
            && ((*target == PropertyId::AnchorX && !ax_explicit)
                || (*target == PropertyId::AnchorY && !ay_explicit))
        {
            push(&PropertyId::Scale);
            let size_prop = if *target == PropertyId::AnchorX {
                PropertyId::Width
            } else {
                PropertyId::Height
            };
            push(&size_prop);
        }
    }
    (steps, len)
}

fn build_referenced_frame<'a>(
    id: &'a str,
    node: Node<'a>,
    target: &PropertyId,
    c: Context,
) -> ReferencedFrame<'a> {
    let k = node.keyframes;
    let t = bare_keyframes(&node, c);
    let (ax_explicit, ay_explicit) = anchor_explicit(k);
    let (steps, step_count) = referenced_steps(k, target, ax_explicit, ay_explicit);
    ReferencedFrame {
        id,
        node,
        target: target.clone(),
        c,
        t,
        ax_explicit,
        ay_explicit,
        steps,
        step_count,
        next_step: 0,
        awaiting: None,
    }
}

fn start_link<'a>(
    items: &'a dyn Items,
    id: &'a str,
    p: &PropertyId,
    pre: LinkPre,
    c: Context,
    s: &mut State,
) -> LinkStart<'a> {
    let Some(link) = link_for(keyframes_of(items, id), p) else {
        return LinkStart::Resolved(pre.into_value());
    };
    let dependency = Dependency::Link(id.to_string(), p.clone());
    let key = (dependency.clone(), c.frame.to_bits());
    match pre {
        LinkPre::Scalar(_) => {
            if let Some(&v) = s.scalars.get(&key) {
                return LinkStart::Resolved(PropertyValue::Scalar(v));
            }
        }
        LinkPre::Vec2(_) => {
            if let Some(&v) = s.vectors.get(&key) {
                return LinkStart::Resolved(PropertyValue::Vec2(v));
            }
        }
    }
    if s.active.contains(&dependency) {
        return LinkStart::Resolved(pre.into_value());
    }
    let cache_pre = |s: &mut State, key: (Dependency, u64), pre: LinkPre| match pre {
        LinkPre::Scalar(v) => {
            s.scalars.insert(key, v);
        }
        LinkPre::Vec2(v) => {
            s.vectors.insert(key, v);
        }
    };
    let Some(source_node) = items.node(&link.source_item) else {
        cache_pre(s, key, pre);
        return LinkStart::Resolved(pre.into_value());
    };
    let Some(ref sp) = link.source else {
        cache_pre(s, key, pre);
        return LinkStart::Resolved(pre.into_value());
    };
    if sp.kind() != pre.kind() {
        cache_pre(s, key, pre);
        return LinkStart::Resolved(pre.into_value());
    }
    if s.depth > 0 && (s.out_of_stack || s.out_of_budget || !s.spend_hop()) {
        return LinkStart::Resolved(pre.into_value());
    }
    s.active.insert(dependency);
    let sc = c.offset(link.offset);
    let ref_frame = build_referenced_frame(&link.source_item, source_node, sp, sc);
    LinkStart::Push(Box::new((LinkFrame { key, pre }, ref_frame)))
}

/// Evaluates a property-link chain iteratively on an explicit heap stack so arbitrarily deep
/// link chains consume O(1) native call stack.
fn run_link_stack<'a>(
    items: &'a dyn Items,
    mut stack: Vec<WorkFrame<'a>>,
    s: &mut State,
) -> Option<PropertyValue> {
    let mut returned: Option<PropertyValue> = None;
    while let Some(top) = stack.last_mut() {
        let aborted = s.depth > 0 && (s.out_of_stack || s.out_of_budget);
        match top {
            WorkFrame::Link(link) => {
                let value = match (returned.take(), link.pre) {
                    (Some(PropertyValue::Vec2(v)), LinkPre::Vec2(_)) => {
                        if !aborted {
                            s.vectors.insert(link.key.clone(), v);
                        }
                        PropertyValue::Vec2(v)
                    }
                    (Some(PropertyValue::Scalar(v)), LinkPre::Scalar(_)) => {
                        if !aborted {
                            s.scalars.insert(link.key.clone(), v);
                        }
                        PropertyValue::Scalar(v)
                    }
                    (_, LinkPre::Vec2(v)) => {
                        if !aborted {
                            s.vectors.insert(link.key.clone(), v);
                        }
                        PropertyValue::Vec2(v)
                    }
                    (_, LinkPre::Scalar(v)) => {
                        if !aborted {
                            s.scalars.insert(link.key.clone(), v);
                        }
                        PropertyValue::Scalar(v)
                    }
                };
                s.active.remove(&link.key.0);
                stack.pop();
                returned = Some(value);
            }
            WorkFrame::Referenced(frame) => {
                if aborted {
                    stack.pop();
                    returned = None;
                    continue;
                }
                if let Some(tp) = frame.awaiting.take() {
                    let prop = tp.to_id();
                    let post = returned
                        .take()
                        .unwrap_or_else(|| transform_prop_value(&frame.t, &frame.node.base, &prop));
                    frame.finish_step(items, &prop, post, s);
                }
                let mut pushed: Option<Box<(LinkFrame, ReferencedFrame<'a>)>> = None;
                while frame.next_step < frame.step_count {
                    if s.depth > 0 && (s.out_of_stack || s.out_of_budget) {
                        break;
                    }
                    let tp = frame.steps.get(frame.next_step).copied().flatten();
                    frame.next_step += 1;
                    let Some(tp) = tp else {
                        continue;
                    };
                    let prop = tp.to_id();
                    let pre = transform_prop_pre(&frame.t, &frame.node.base, &prop);
                    match start_link(items, frame.id, &prop, pre, frame.c, s) {
                        LinkStart::Resolved(post) => {
                            if s.depth > 0 && (s.out_of_stack || s.out_of_budget) {
                                break;
                            }
                            frame.finish_step(items, &prop, post, s);
                        }
                        LinkStart::Push(pair) => {
                            frame.awaiting = Some(tp);
                            pushed = Some(pair);
                            break;
                        }
                    }
                }
                if let Some(pair) = pushed {
                    let (link_frame, ref_frame) = *pair;
                    stack.push(WorkFrame::Link(Box::new(link_frame)));
                    stack.push(WorkFrame::Referenced(Box::new(ref_frame)));
                    continue;
                }
                if let Some(WorkFrame::Referenced(done)) = stack.pop() {
                    returned = if s.depth > 0 && (s.out_of_stack || s.out_of_budget) {
                        None
                    } else {
                        Some(done.finalize())
                    };
                }
            }
        }
    }
    returned
}

fn linked_scalar<'a>(
    items: &'a dyn Items,
    id: &'a str,
    p: &PropertyId,
    pre: f64,
    c: Context,
    s: &mut State,
) -> f64 {
    match start_link(items, id, p, LinkPre::Scalar(pre), c, s) {
        LinkStart::Resolved(PropertyValue::Scalar(v)) => v,
        LinkStart::Resolved(_) => pre,
        LinkStart::Push(pair) => {
            let (link_frame, ref_frame) = *pair;
            let stack = vec![
                WorkFrame::Link(Box::new(link_frame)),
                WorkFrame::Referenced(Box::new(ref_frame)),
            ];
            match run_link_stack(items, stack, s) {
                Some(PropertyValue::Scalar(v)) => v,
                _ => pre,
            }
        }
    }
}

fn linked_vector<'a>(
    items: &'a dyn Items,
    id: &'a str,
    p: &PropertyId,
    pre: [f64; 2],
    c: Context,
    s: &mut State,
) -> [f64; 2] {
    match start_link(items, id, p, LinkPre::Vec2(pre), c, s) {
        LinkStart::Resolved(PropertyValue::Vec2(v)) => v,
        LinkStart::Resolved(_) => pre,
        LinkStart::Push(pair) => {
            let (link_frame, ref_frame) = *pair;
            let stack = vec![
                WorkFrame::Link(Box::new(link_frame)),
                WorkFrame::Referenced(Box::new(ref_frame)),
            ];
            match run_link_stack(items, stack, s) {
                Some(PropertyValue::Vec2(v)) => v,
                _ => pre,
            }
        }
    }
}

fn referenced_linkable<'a>(
    items: &'a dyn Items,
    id: &'a str,
    target: &PropertyId,
    c: Context,
    s: &mut State,
) -> Option<PropertyValue> {
    let node = items.node(id)?;
    let frame = build_referenced_frame(id, node, target, c);
    if frame.step_count == 0 {
        return Some(frame.finalize());
    }
    run_link_stack(items, vec![WorkFrame::Referenced(Box::new(frame))], s)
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
        // meet the cycle or chain-depth limit again.
        if f.error.message == expression::BUDGET_MESSAGE {
            s.budget = 0;
            s.out_of_budget = true;
        } else if f.error.message == expression::STACK_MESSAGE {
            s.out_of_stack = true;
        }
        if f.cycled {
            s.cycles += 1;
        }
        if f.too_deep {
            s.too_deep += 1;
        }
        return Outcome::failed(pre, f.error.clone());
    }
    if s.active.contains(&dependency) {
        s.cycles += 1;
        return Outcome::failed(pre, Diagnostic::whole(CYCLE));
    }
    if s.depth >= MAX_CHAIN {
        s.too_deep += 1;
        return Outcome::failed(pre, Diagnostic::whole(TOO_DEEP));
    }
    if s.depth == 0 {
        s.top();
    }
    let canvas = items.node(id).map_or((0.0, 0.0), |n| n.canvas);
    let (cycles, too_deep, native_depth) = (s.cycles, s.too_deep, s.native_depth);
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
            let hit_depth = s.too_deep != too_deep;
            let ran_out = error.message == expression::BUDGET_MESSAGE
                || error.message == expression::STACK_MESSAGE;
            if error.message == expression::BUDGET_MESSAGE {
                s.out_of_budget = true;
            } else if error.message == expression::STACK_MESSAGE {
                s.out_of_stack = true;
            }
            // From the top (the whole budget and stack, nothing above it) every error is the one
            // a reader would meet; below it only one that met neither a limit nor a cycle is.
            if s.depth == 0 || !(cycled || hit_depth || ran_out) {
                s.failures.insert(
                    key,
                    Failure {
                        error: error.clone(),
                        cycled,
                        too_deep: hit_depth,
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
    if s.active.contains(&dependency) {
        s.cycles += 1;
        return Outcome::failed(pre, Diagnostic::whole("Expression dependency cycle"));
    }
    if s.depth >= MAX_CHAIN {
        s.too_deep += 1;
        return Outcome::failed(pre, Diagnostic::whole(TOO_DEEP));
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
/// when `pre_expression`. A value that met an expression cycle or the chain-depth limit on the
/// way is an error.
fn property_at(
    items: &dyn Items,
    id: &str,
    property: &PropertyId,
    c: Context,
    s: &mut State,
    pre_expression: bool,
) -> Result<PropertyValue, String> {
    let cycles = s.cycles;
    let too_deep = s.too_deep;
    let value = property_in(items, id, property, c, s, pre_expression);
    if s.cycles != cycles {
        return Err(CYCLE.into());
    }
    if s.too_deep != too_deep {
        return Err(TOO_DEEP.into());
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
    if matches!(property, PropertyId::X | PropertyId::Y)
        && let Some(light) = items.scope().and_then(|sc| sc.timeline.light(id))
    {
        let rel = c.frame - node.from;
        let base_vec = crate::scene3d_lights::light_vec3_pre_scalar(
            node.keyframes,
            rel,
            c.fps,
            light.position,
            &PropertyId::LightPosition,
            Some(&PropertyId::Position),
        );
        let axis = usize::from(*property == PropertyId::Y);
        let pre_kf = match node
            .keyframes
            .map(|k| k.lane(property))
            .filter(|l| !l.is_empty())
        {
            Some(lane) => interpolate(lane, rel, base_vec[axis]),
            None => base_vec[axis],
        };
        let linked = PropertyValue::Scalar(linked_scalar(items, id, property, pre_kf, c, s));
        if pre_expression {
            return Ok(linked);
        }
        return Ok(expressed(items, id, property, linked, c, s).value);
    }
    if PropertyRegistry::is_evaluated_transform_linkable(property) {
        let value = if pre_expression {
            pre_transform(items, id, &node, property, c, s)
        } else {
            referenced_linkable(items, id, property, c, s)
        };
        return value.ok_or_else(missing);
    }
    let mut pre = layer_property(items, &node, id, property, c).ok_or_else(|| {
        format!(
            "TypeError: the layer {id} has no property {}",
            PropertyRegistry::canonical_key(property)
        )
    })?;
    if let PropertyValue::Scalar(v) = pre {
        pre = PropertyValue::Scalar(linked_scalar(items, id, property, v, c, s));
    }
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
    let scope = items.scope()?;
    if let Some(light) = scope.timeline.light(id) {
        let light_pre = match property {
            PropertyId::Z => {
                let v = crate::scene3d_lights::light_vec3_pre_scalar(
                    k,
                    relative,
                    c.fps,
                    light.position,
                    &PropertyId::LightPosition,
                    Some(&PropertyId::Position),
                );
                Some(keyed_value(
                    k,
                    property,
                    PropertyValue::Scalar(v[2]),
                    relative,
                    c.fps,
                ))
            }
            PropertyId::LightTargetX | PropertyId::LightTargetY | PropertyId::LightTargetZ => {
                let v = crate::scene3d_lights::light_vec3_pre_scalar(
                    k,
                    relative,
                    c.fps,
                    light.target,
                    &PropertyId::LightTarget,
                    None,
                );
                let idx = match property {
                    PropertyId::LightTargetX => 0,
                    PropertyId::LightTargetY => 1,
                    _ => 2,
                };
                Some(keyed_value(
                    k,
                    property,
                    PropertyValue::Scalar(v[idx]),
                    relative,
                    c.fps,
                ))
            }
            PropertyId::LightDirectionX
            | PropertyId::LightDirectionY
            | PropertyId::LightDirectionZ => {
                let v = crate::scene3d_lights::light_vec3_pre_scalar(
                    k,
                    relative,
                    c.fps,
                    light.direction,
                    &PropertyId::LightDirection,
                    None,
                );
                let idx = match property {
                    PropertyId::LightDirectionX => 0,
                    PropertyId::LightDirectionY => 1,
                    _ => 2,
                };
                Some(keyed_value(
                    k,
                    property,
                    PropertyValue::Scalar(v[idx]),
                    relative,
                    c.fps,
                ))
            }
            PropertyId::LightPosition => Some(PropertyValue::Vec3(
                crate::scene3d_lights::light_vec3_pre_scalar(
                    k,
                    relative,
                    c.fps,
                    light.position,
                    &PropertyId::LightPosition,
                    Some(&PropertyId::Position),
                ),
            )),
            PropertyId::LightTarget => Some(PropertyValue::Vec3(
                crate::scene3d_lights::light_vec3_pre_scalar(
                    k,
                    relative,
                    c.fps,
                    light.target,
                    &PropertyId::LightTarget,
                    None,
                ),
            )),
            PropertyId::LightDirection => Some(PropertyValue::Vec3(
                crate::scene3d_lights::light_vec3_pre_scalar(
                    k,
                    relative,
                    c.fps,
                    light.direction,
                    &PropertyId::LightDirection,
                    None,
                ),
            )),
            PropertyId::LightColor => {
                let rgb = crate::scene3d_lights::eval_light_color_lane(k, relative, light.color);
                Some(PropertyValue::ColorRgba([
                    rgb[0] as f32,
                    rgb[1] as f32,
                    rgb[2] as f32,
                    1.0,
                ]))
            }
            _ => None,
        };
        if let Some(val) = light_pre {
            return Some(val);
        }
    }
    if let Some(base) = crate::scene3d_property::stored(&scope, id, property) {
        let base = PropertyValue::Scalar(base);
        return Some(keyed_value(k, property, base, relative, c.fps));
    }
    let layer = scope.timeline.layer(id)?;
    if let Some(spec) = crate::particles::ParticleSystemSpec::from_layer(layer) {
        let particle_val = match property {
            PropertyId::ParticleBirthRate => Some(keyed_value(
                k,
                property,
                PropertyValue::Scalar(f64::from(spec.birth_rate)),
                relative,
                c.fps,
            )),
            PropertyId::ParticleLongevity => Some(keyed_value(
                k,
                property,
                PropertyValue::Scalar(f64::from(spec.lifetime_sec)),
                relative,
                c.fps,
            )),
            PropertyId::ParticleVelocity => Some(keyed_value(
                k,
                property,
                PropertyValue::Scalar(f64::from(spec.initial_speed)),
                relative,
                c.fps,
            )),
            PropertyId::ParticleGravity => Some(keyed_value(
                k,
                property,
                PropertyValue::Scalar(f64::from(spec.physics.gravity[1])),
                relative,
                c.fps,
            )),
            PropertyId::ParticleSize => Some(keyed_value(
                k,
                property,
                PropertyValue::Scalar(crate::particles_animated::peak_particle_size(&spec)),
                relative,
                c.fps,
            )),
            PropertyId::ParticleSeed => Some(keyed_value(
                k,
                property,
                PropertyValue::Scalar(f64::from(spec.seed)),
                relative,
                c.fps,
            )),
            PropertyId::ParticleColor => {
                let base = crate::particles_animated::base_particle_color(&spec);
                let rgba = k.map_or(base, |kf| {
                    crate::particles_animated::eval_particle_color_lane(
                        kf.lane(property),
                        relative,
                        base,
                    )
                });
                Some(PropertyValue::ColorRgba(rgba))
            }
            _ => None,
        };
        if let Some(val) = particle_val {
            return Some(val);
        }
    }
    match property {
        PropertyId::CropLeft
        | PropertyId::CropRight
        | PropertyId::CropTop
        | PropertyId::CropBottom
        | PropertyId::CropSoftness => {
            let dims = match &layer.content {
                Content::Composition { id: comp_id, .. } => scope
                    .project
                    .compositions
                    .get(comp_id)
                    .map(|comp| (comp.width.max(1.0), comp.height.max(1.0))),
                _ => None,
            }
            .unwrap_or_else(|| {
                (
                    layer
                        .source_size
                        .map(|s| s.0)
                        .or(layer.transform.and_then(|t| t.width))
                        .unwrap_or(scope.logical.0)
                        .max(1.0),
                    layer
                        .source_size
                        .map(|s| s.1)
                        .or(layer.transform.and_then(|t| t.height))
                        .unwrap_or(scope.logical.1)
                        .max(1.0),
                )
            });
            let base = crate::keyframes::crop_property_pixels(layer.crop.as_ref(), property, dims)?;
            return Some(keyed_value(
                k,
                property,
                PropertyValue::Scalar(base),
                relative,
                c.fps,
            ));
        }
        PropertyId::FramingX | PropertyId::FramingY => {
            let Content::Video { stabilization, .. } = &layer.content else {
                return None;
            };
            let base = match property {
                PropertyId::FramingX => stabilization
                    .as_deref()
                    .and_then(|s| s.framing_x)
                    .unwrap_or(0.0),
                PropertyId::FramingY => stabilization
                    .as_deref()
                    .and_then(|s| s.framing_y)
                    .unwrap_or(0.0),
                _ => 0.0,
            };
            return Some(keyed_value(
                k,
                property,
                PropertyValue::Scalar(base),
                relative,
                c.fps,
            ));
        }
        PropertyId::TimeRemap => {
            let base = match &layer.content {
                Content::Composition { id: comp_id, .. } => {
                    if let Some(t) = layer.time_remap {
                        t
                    } else if let Some(comp) = scope.project.compositions.get(comp_id)
                        && comp.fps.is_finite()
                        && comp.fps > 0.0
                    {
                        let natural = crate::timeline::precomp::natural_frame(
                            layer,
                            comp,
                            relative.round() as i64,
                            c.fps,
                        )?;
                        natural as f64 / comp.fps
                    } else {
                        0.0
                    }
                }
                _ => layer.time_remap.unwrap_or(0.0),
            };
            return Some(keyed_value(
                k,
                property,
                PropertyValue::Scalar(base),
                relative,
                c.fps,
            ));
        }
        _ => {}
    }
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

/// Evaluates a scalar property on `id` at fractional composition `frame` with its keyframe lane,
/// link, and expression applied, falling back to `base`.
pub fn eval_scalar(
    items: &dyn Items,
    id: &str,
    from: f64,
    property: &PropertyId,
    base: f64,
    frame: f64,
    fps: f64,
) -> f64 {
    let c = Context { frame, fps };
    let mut s = State::default();
    let pre_kf = items
        .node(id)
        .and_then(|n| n.keyframes)
        .map(|k| k.lane(property))
        .filter(|l| !l.is_empty())
        .map_or(base, |l| interpolate(l, frame - from, base));
    let pre = linked_scalar(items, id, property, pre_kf, c, &mut s);
    expressed(items, id, property, PropertyValue::Scalar(pre), c, &mut s)
        .value
        .as_scalar()
        .unwrap_or(pre)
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
    There(Box<crate::compose::Scene<'p>>),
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
        crate::compose::Scene::composition(scope.project, comp, scope.measurer)
            .map(|s| Place::There(Box::new(s)))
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
                    out_of_budget: self.s.out_of_budget,
                    ..State::default()
                };
                let out = f(scene.as_ref(), &mut sub, scene.fps);
                self.s.budget = sub.budget;
                self.s.cycles += sub.cycles;
                self.s.too_deep += sub.too_deep;
                self.s.out_of_stack |= sub.out_of_stack;
                self.s.out_of_budget |= sub.out_of_budget;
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
            self.s.out_of_budget = true;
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

    fn out_of_budget(&mut self) -> bool {
        self.s.out_of_budget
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

/// Walks a layer's parent chain iteratively so arbitrarily deep hierarchies consume O(1) native
/// call stack.
fn hierarchy<'a>(
    items: &'a dyn Items,
    id: &'a str,
    own: Option<Node<'a>>,
    c: Context,
    s: &mut State,
) -> Option<WorldTransform> {
    let mut active: HashSet<&'a str> = HashSet::new();
    let mut chain: Vec<(ResolvedTransform, &'a Binding)> = Vec::new();
    let mut current_id = id;
    let mut current_node = own;
    let mut parent_world: Option<WorldTransform> = loop {
        let node = match current_node.take() {
            Some(node) => node,
            None => match items.node(current_id) {
                Some(node) => node,
                None => break None,
            },
        };
        let local = local_in(items, current_id, node, c, s);
        let own_world = WorldTransform {
            resolved: local,
            affine: matrix(reference(&local)),
        };
        let Some(binding) = node.binding else {
            break Some(own_world);
        };
        if !active.insert(current_id) {
            break Some(own_world);
        }
        if s.depth > 0 && (s.out_of_stack || s.out_of_budget || !s.spend_hop()) {
            break Some(own_world);
        }
        chain.push((local, binding));
        match binding.parent.as_deref() {
            Some(parent) => current_id = parent,
            None => break None,
        }
    };
    while let Some((local, binding)) = chain.pop() {
        parent_world = Some(apply_binding(&local, binding, parent_world.as_ref()));
    }
    parent_world
}

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;
