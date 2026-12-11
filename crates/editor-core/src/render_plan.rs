use crate::compose::Scene;
use crate::effects::{Effect, Param};
use crate::graph::{Binding, Reference};
use crate::keyframes::{Easing, ItemKeyframes, KeyframeLane, UnifiedKeyframe};
use crate::motion::{
    MotionAnimationLayer, MotionLayerBlendMode, MotionModifier, MotionModifierKind,
};
use crate::pin::CornerPin;
use crate::project::{
    AdjustmentLayer, AutoOrientMode, ClipLook, Content, Draw, EmbeddedAudio, Layer, LayerStyle,
    MaskBooleanMode, MaskLayer, MaskShapeKind, MotionBlurSpec, Project, ShadowPiece, ShadowRange,
    StabilizationSettings, Timeline, TrackMatteMode, Transform3D, TransitionDraw,
    TriangleDirection,
};
use crate::shape::ShapeStyle;
use crate::subtitle::SubtitleSegment;
use crate::text::TextStyle;
use crate::timeline::motion_blur::SmoothSlowMotion;
use crate::timeline::video::source_seconds;
use crate::transforms::{CropSettings, TransformOverride, TransformProperties};
use crate::transitions::{Property as TransitionProperty, Timing as TransitionTiming};
use editor_types::layer::StrokePosition;
use editor_types::property::PropertyValue;
use editor_types::text::{StrokeCap, StrokeJoin};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;

/// Deterministic 256-bit Merkle content hash for a [`RenderNode`].
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentHash(pub [u8; 32]);

impl ContentHash {
    pub const ZERO: Self = Self([0u8; 32]);

    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(64);
        for byte in self.0 {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        out
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let bytes = s.as_bytes();
        if bytes.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        let (chunks, _) = bytes.as_chunks::<2>();
        for (idx, pair) in chunks.iter().enumerate() {
            let hi = hex_nibble(pair[0])?;
            let lo = hex_nibble(pair[1])?;
            out[idx] = (hi << 4) | lo;
        }
        Some(Self(out))
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentHash({})", self.to_hex())
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Reserved key inside `media_fingerprints` holding the content/metadata fingerprint of a custom
/// `.ocio` config file so edits to the `.ocio` file invalidate every colour-managed render node.
pub const COLOR_CONFIG_FINGERPRINT_KEY: &str = "__color_config__";

/// Computes the deterministic FIPS 180-4 SHA-256 hex digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.bytes(bytes);
    h.finish().to_hex()
}

/// Host file fingerprint passed cleanly across the pure `editor-core` boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFingerprint {
    pub path: String,
    pub byte_len: u64,
    pub modified_unix_secs: u64,
    pub modified_nanos: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RenderNodeId(pub usize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderGraphError {
    EmptyGraph,
    MissingRoot,
    InvalidEdge {
        from: RenderNodeId,
        to: RenderNodeId,
    },
    CycleDetected,
    CompositionCycle {
        composition_id: String,
    },
}

impl fmt::Display for RenderGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyGraph => f.write_str("render graph has no nodes"),
            Self::MissingRoot => f.write_str("render graph has no root output node"),
            Self::InvalidEdge { from, to } => {
                write!(f, "invalid edge from node {} to {}", from.0, to.0)
            }
            Self::CycleDetected => f.write_str("cycle detected in render graph"),
            Self::CompositionCycle { composition_id } => {
                write!(
                    f,
                    "composition `{composition_id}` recursively references itself"
                )
            }
        }
    }
}

impl std::error::Error for RenderGraphError {}

#[derive(Clone, Debug, PartialEq)]
pub enum RenderNodeKind {
    Layer {
        comp_id: Option<String>,
        draw_index: usize,
        layer_id: String,
        frame: i64,
        omit_guide_layers: bool,
        subcomp_root: Option<RenderNodeId>,
        has_effects: bool,
    },
    Transition {
        comp_id: Option<String>,
        draw_index: usize,
        transition_id: String,
        frame: i64,
        omit_guide_layers: bool,
    },
    CompositePrefix {
        comp_id: Option<String>,
        inputs: Vec<RenderNodeId>,
        canvas: (u32, u32),
        background: Option<[u8; 3]>,
    },
    Adjustment {
        comp_id: Option<String>,
        draw_index: usize,
        adjustment_id: String,
        input: RenderNodeId,
        frame: i64,
    },
    Output {
        comp_id: Option<String>,
        inputs: Vec<RenderNodeId>,
        canvas: (u32, u32),
    },
    /// The layer `layer_id` drawn alone as another layer's track matte: in its own place on a canvas-size picture,
    /// with its masks, effects and styles but no blend mode and no track matte of its own. `drawn` is false when the
    /// layer draws nothing at `frame` (outside its time, or a null): an empty matte. A dependency of the
    /// [`RenderNodeKind::Layer`] that shows through it.
    MatteSource {
        comp_id: Option<String>,
        layer_id: String,
        frame: i64,
        subcomp_root: Option<RenderNodeId>,
        drawn: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderNode {
    pub id: RenderNodeId,
    pub kind: RenderNodeKind,
    pub deps: Vec<RenderNodeId>,
    pub hash: ContentHash,
    pub cacheable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderGraph {
    pub nodes: Vec<RenderNode>,
    pub root: Option<RenderNodeId>,
    pub canvas: (u32, u32),
    pub format_tag: u32,
}

impl RenderGraph {
    pub fn node(&self, id: RenderNodeId) -> Option<&RenderNode> {
        self.nodes.get(id.0)
    }

    /// Validates DAG acyclicity, valid edge indices, and root presence via Kahn's algorithm,
    /// returning dependency-before-dependent topological order.
    pub fn validate(&self) -> Result<Vec<RenderNodeId>, RenderGraphError> {
        let count = self.nodes.len();
        if count == 0 {
            return Err(RenderGraphError::EmptyGraph);
        }
        let Some(root) = self.root else {
            return Err(RenderGraphError::MissingRoot);
        };
        if root.0 >= count {
            return Err(RenderGraphError::MissingRoot);
        }

        let mut indegree = vec![0usize; count];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); count];

        for (idx, node) in self.nodes.iter().enumerate() {
            if node.id.0 != idx {
                return Err(RenderGraphError::InvalidEdge {
                    from: node.id,
                    to: RenderNodeId(idx),
                });
            }
            for &dep in &node.deps {
                if dep.0 >= count {
                    return Err(RenderGraphError::InvalidEdge {
                        from: node.id,
                        to: dep,
                    });
                }
                if dep == node.id {
                    return Err(RenderGraphError::CycleDetected);
                }
                indegree[idx] = indegree[idx].saturating_add(1);
                dependents[dep.0].push(idx);
            }
        }

        let mut queue = VecDeque::new();
        for (idx, &deg) in indegree.iter().enumerate() {
            if deg == 0 {
                queue.push_back(idx);
            }
        }

        let mut order = Vec::with_capacity(count);
        while let Some(curr) = queue.pop_front() {
            order.push(RenderNodeId(curr));
            for &next in &dependents[curr] {
                if let Some(d) = indegree.get_mut(next) {
                    *d = d.saturating_sub(1);
                    if *d == 0 {
                        queue.push_back(next);
                    }
                }
            }
        }

        if order.len() != count {
            return Err(RenderGraphError::CycleDetected);
        }
        Ok(order)
    }
}

/// Compiles a validated acyclic DAG [`RenderGraph`] for `project` at `frame` and output `size`.
pub fn compile_render_graph(
    project: &Project,
    frame: i64,
    size: (u32, u32),
    format_tag: u32,
    omit_guide_layers: bool,
    media_fingerprints: &HashMap<String, MediaFingerprint>,
) -> Result<RenderGraph, RenderGraphError> {
    let mut builder = GraphBuilder {
        project,
        format_tag,
        omit_guide_layers,
        media_fingerprints,
        nodes: Vec::new(),
        active_comps: HashSet::new(),
        active_refs: HashSet::new(),
        memo: DependencyMemo::default(),
    };
    let logical = (f64::from(project.width), f64::from(project.height));
    let root = builder.compile_scene(
        None,
        &project.timeline,
        frame,
        size,
        logical,
        project.fps,
        Some(project.background),
    )?;
    let graph = RenderGraph {
        nodes: builder.nodes,
        root: Some(root),
        canvas: size,
        format_tag,
    };
    graph.validate()?;
    Ok(graph)
}

struct GraphBuilder<'a> {
    project: &'a Project,
    format_tag: u32,
    omit_guide_layers: bool,
    media_fingerprints: &'a HashMap<String, MediaFingerprint>,
    nodes: Vec<RenderNode>,
    active_comps: HashSet<String>,
    /// Layers (by composition and id) whose cross-layer effect inputs are being resolved, so a layer reading itself,
    /// or two layers reading each other, reads nothing instead of recursing (the drawer skips those passes too).
    active_refs: HashSet<(Option<String>, String)>,
    memo: DependencyMemo,
}

struct LayerParts {
    deps: Vec<RenderNodeId>,
    subcomp_root: Option<RenderNodeId>,
    has_effects: bool,
    hash: ContentHash,
    cacheable: bool,
}

/// Digests reused while one graph compiles: what every item of a timeline shows expressions,
/// and the same over every composition. A dynamic expression (one that may read any layer)
/// hashes these instead of walking the whole timeline again for each layer that reaches it.
/// Timelines are keyed by address, which is stable while the project stays borrowed.
#[derive(Default)]
struct DependencyMemo {
    timelines: std::cell::RefCell<HashMap<usize, [u8; 32]>>,
    compositions: std::cell::Cell<Option<[u8; 32]>>,
}

impl DependencyMemo {
    /// Every layer, controller and mask of `timeline` with what an expression reads of it: its
    /// timing, transform, effects, readable content, keyframes (links and expressions included)
    /// and parent. Covering every item makes following dependencies unnecessary.
    fn timeline(&self, timeline: &Timeline) -> [u8; 32] {
        let key = std::ptr::from_ref(timeline) as usize;
        if let Some(digest) = self.timelines.borrow().get(&key) {
            return *digest;
        }
        let mut h = Sha256::new();
        h.tag(b"timeline-items");
        let item = |h: &mut Sha256, id: &str| match timeline.keyframes(id) {
            Some(k) => {
                h.u8(1);
                hash_item_keyframes(h, k);
            }
            None => h.u8(0),
        };
        let parent = |h: &mut Sha256, binding: Option<&Binding>| match binding {
            Some(b) => {
                h.u8(1);
                h.option_str(b.parent.as_deref());
                hash_reference(h, b.parent_reference.as_ref());
                hash_reference(h, Some(&b.child_local));
                hash_reference(h, Some(&b.child_world));
            }
            None => h.u8(0),
        };
        h.u64_le(timeline.layers.len() as u64);
        for l in &timeline.layers {
            h.str(&l.id);
            h.i64_le(l.from);
            h.i64_le(l.duration_in_frames);
            hash_transform_props(&mut h, l.transform.as_ref());
            hash_transform_override(&mut h, l.live.as_ref());
            hash_motion_layers(&mut h, &l.motion_layers);
            hash_motion_modifiers(&mut h, &l.motion_modifiers);
            hash_effects(&mut h, &l.effects);
            hash_expression_inputs(&mut h, &l.content);
            item(&mut h, &l.id);
            parent(&mut h, l.parent.as_ref());
        }
        h.u64_le(timeline.controllers.len() as u64);
        for c in &timeline.controllers {
            h.str(&c.id);
            h.i64_le(c.from);
            h.i64_le(c.duration_in_frames);
            hash_transform_props(&mut h, c.transform.as_ref());
            hash_transform_override(&mut h, c.live.as_ref());
            hash_motion_layers(&mut h, &c.motion_layers);
            hash_motion_modifiers(&mut h, &c.motion_modifiers);
            item(&mut h, &c.id);
            parent(&mut h, c.parent.as_ref());
        }
        h.u64_le(timeline.masks.len() as u64);
        for m in &timeline.masks {
            h.str(&m.id);
            h.i64_le(m.from);
            h.i64_le(m.duration_in_frames);
            hash_transform_props(&mut h, m.transform.as_ref());
            hash_transform_override(&mut h, m.live.as_ref());
            hash_motion_layers(&mut h, &m.motion_layers);
            hash_motion_modifiers(&mut h, &m.motion_modifiers);
            item(&mut h, &m.id);
            parent(&mut h, m.parent.as_ref());
        }
        let digest = h.finish().0;
        self.timelines.borrow_mut().insert(key, digest);
        digest
    }

    /// Every composition's items, for a lookup that may read any composition.
    fn compositions(&self, project: &Project) -> [u8; 32] {
        if let Some(digest) = self.compositions.get() {
            return digest;
        }
        let mut h = Sha256::new();
        h.tag(b"compositions-items");
        let mut ids: Vec<&String> = project.compositions.keys().collect();
        ids.sort();
        for id in ids {
            if let Some(comp) = project.compositions.get(id) {
                h.str(id);
                h.bytes(&self.timeline(&comp.timeline));
            }
        }
        let digest = h.finish().0;
        self.compositions.set(Some(digest));
        digest
    }
}

impl<'a> GraphBuilder<'a> {
    /// What every node's hash starts from besides its content: the canvas format tag, and a colour-managed project's
    /// pipeline (whose input transforms change every leaf layer's pixels). A project without colour management
    /// hashes as it did before colour management existed.
    fn salt(&self, h: &mut Sha256) {
        h.u32_le(self.format_tag);
        if self.project.working_format != editor_types::WorkingFormat::Float16 {
            h.tag(b"working_format");
            h.str(self.project.working_format.as_str());
        }
        if let Some(color) = &self.project.color_management {
            // v2: invalidates disk-cache entries written before picked/effect colour parameters
            // entered the working space and includes custom `.ocio` file content fingerprints.
            h.tag(b"color_management_v2");
            for part in [
                &color.config,
                &color.working_space,
                &color.display,
                &color.view,
                &color.hdr_view,
            ] {
                h.str(part);
            }
            if let Some(fp) = self.media_fingerprints.get(COLOR_CONFIG_FINGERPRINT_KEY) {
                h.tag(b"color_config_fingerprint");
                h.str(&fp.path);
                h.u64_le(fp.byte_len);
                h.u64_le(fp.modified_unix_secs);
                h.u32_le(fp.modified_nanos);
            }
        }
    }

    fn push_node(
        &mut self,
        kind: RenderNodeKind,
        deps: Vec<RenderNodeId>,
        hash: ContentHash,
        cacheable: bool,
    ) -> RenderNodeId {
        let id = RenderNodeId(self.nodes.len());
        self.nodes.push(RenderNode {
            id,
            kind,
            deps,
            hash,
            cacheable,
        });
        id
    }

    fn node_hash(&self, id: RenderNodeId) -> ContentHash {
        self.nodes.get(id.0).map_or(ContentHash::ZERO, |n| n.hash)
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_scene(
        &mut self,
        comp_id: Option<&str>,
        timeline: &Timeline,
        frame: i64,
        canvas: (u32, u32),
        logical: (f64, f64),
        fps: f64,
        background: Option<[u8; 3]>,
    ) -> Result<RenderNodeId, RenderGraphError> {
        let draws = if self.omit_guide_layers {
            timeline.draws_for_export(frame)
        } else {
            timeline.draws_at(frame)
        };
        let mut active_draws: Vec<RenderNodeId> = Vec::new();
        for (draw_index, draw) in draws.iter().enumerate() {
            match draw {
                Draw::Layer(layer) => {
                    if let Some(node_id) = self.compile_layer(
                        comp_id, timeline, layer, frame, canvas, logical, fps, draw_index,
                    )? {
                        active_draws.push(node_id);
                    }
                }
                Draw::Transition(t) => {
                    let node_id = self.compile_transition(
                        comp_id, timeline, t, frame, canvas, logical, fps, draw_index,
                    )?;
                    active_draws.push(node_id);
                }
                Draw::Adjustment(adj) => {
                    let effects = timeline.adjustment_effects(adj, frame);
                    if effects.is_empty() || active_draws.is_empty() {
                        continue;
                    }
                    let inputs = std::mem::take(&mut active_draws);
                    let prefix_hash = self.hash_composite_prefix(comp_id, &inputs, canvas, None);
                    let prefix_id = self.push_node(
                        RenderNodeKind::CompositePrefix {
                            comp_id: comp_id.map(str::to_owned),
                            inputs: inputs.clone(),
                            canvas,
                            background: None,
                        },
                        inputs,
                        prefix_hash,
                        true,
                    );
                    let adj_hash = self.hash_adjustment(
                        comp_id,
                        adj,
                        &effects,
                        prefix_hash,
                        canvas,
                        logical,
                        fps,
                        frame,
                    );
                    let adj_hash = self.with_layer_inputs(
                        adj_hash,
                        (comp_id, &adj.id),
                        timeline,
                        &effects,
                        (frame, canvas, logical, fps),
                    )?;
                    let adj_id = self.push_node(
                        RenderNodeKind::Adjustment {
                            comp_id: comp_id.map(str::to_owned),
                            draw_index,
                            adjustment_id: adj.id.clone(),
                            input: prefix_id,
                            frame,
                        },
                        vec![prefix_id],
                        adj_hash,
                        true,
                    );
                    active_draws.push(adj_id);
                }
            }
        }

        // Factor draws[0..len-1] into a cacheable `CompositePrefix` whenever there are >= 2 draws
        // so editing only the top draw (e.g., top title) reuses the full lower-stack cache entry.
        // Keep `background: None` on the prefix so alpha stays intact until final Output compositing.
        let final_inputs = if active_draws.len() >= 2 {
            let split_at = active_draws.len().saturating_sub(1);
            let top = active_draws[split_at];
            let lower = active_draws[..split_at].to_vec();
            let prefix_hash = self.hash_composite_prefix(comp_id, &lower, canvas, None);
            let prefix_id = self.push_node(
                RenderNodeKind::CompositePrefix {
                    comp_id: comp_id.map(str::to_owned),
                    inputs: lower.clone(),
                    canvas,
                    background: None,
                },
                lower,
                prefix_hash,
                true,
            );
            vec![prefix_id, top]
        } else {
            active_draws
        };

        let out_hash = self.hash_output(comp_id, &final_inputs, canvas, background);
        let root_id = self.push_node(
            RenderNodeKind::Output {
                comp_id: comp_id.map(str::to_owned),
                inputs: final_inputs.clone(),
                canvas,
            },
            final_inputs,
            out_hash,
            false,
        );
        Ok(root_id)
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_layer(
        &mut self,
        comp_id: Option<&str>,
        timeline: &Timeline,
        layer: &Layer,
        frame: i64,
        canvas: (u32, u32),
        logical: (f64, f64),
        fps: f64,
        draw_index: usize,
    ) -> Result<Option<RenderNodeId>, RenderGraphError> {
        let Some(mut parts) =
            self.layer_parts(comp_id, timeline, layer, frame, canvas, logical, fps)?
        else {
            return Ok(None);
        };
        if let Some((matte_id, mode)) =
            self.compile_track_matte(comp_id, timeline, layer, frame, canvas, logical, fps)?
        {
            let mut h = Sha256::new();
            h.tag(b"track_matte");
            h.bytes(&parts.hash.0);
            h.bytes(&self.node_hash(matte_id).0);
            h.str(mode.as_str());
            parts.hash = h.finish();
            parts.deps.push(matte_id);
        }
        let node_id = self.push_node(
            RenderNodeKind::Layer {
                comp_id: comp_id.map(str::to_owned),
                draw_index,
                layer_id: layer.id.clone(),
                frame,
                omit_guide_layers: self.omit_guide_layers,
                subcomp_root: parts.subcomp_root,
                has_effects: parts.has_effects,
            },
            parts.deps,
            parts.hash,
            parts.cacheable,
        );
        Ok(Some(node_id))
    }

    /// The [`RenderNodeKind::MatteSource`] node of the layer `layer` shows through ([`Timeline::track_matte_of`]) and
    /// what it reads from it; `None` when it has no track matte. The source is compiled without a track matte of its
    /// own, so mattes never chain or cycle.
    #[allow(clippy::too_many_arguments)]
    fn compile_track_matte(
        &mut self,
        comp_id: Option<&str>,
        timeline: &Timeline,
        layer: &Layer,
        frame: i64,
        canvas: (u32, u32),
        logical: (f64, f64),
        fps: f64,
    ) -> Result<Option<(RenderNodeId, TrackMatteMode)>, RenderGraphError> {
        let Some((source, mode)) = timeline.track_matte_of(layer) else {
            return Ok(None);
        };
        let in_time = frame >= source.from && frame < source.from + source.duration_in_frames;
        let parts = if in_time {
            self.layer_parts(comp_id, timeline, source, frame, canvas, logical, fps)?
        } else {
            None
        };
        let mut h = Sha256::new();
        h.tag(b"matte_source");
        h.opt_str(comp_id);
        self.salt(&mut h);
        h.str(&source.id);
        h.u32_le(canvas.0);
        h.u32_le(canvas.1);
        match &parts {
            None => h.u8(0),
            Some(p) => {
                h.u8(1);
                h.bytes(&p.hash.0);
            }
        }
        let hash = h.finish();
        let drawn = parts.is_some();
        let cacheable = parts.as_ref().is_none_or(|p| p.cacheable);
        let (deps, subcomp_root) = parts.map_or((Vec::new(), None), |p| (p.deps, p.subcomp_root));
        let id = self.push_node(
            RenderNodeKind::MatteSource {
                comp_id: comp_id.map(str::to_owned),
                layer_id: source.id.clone(),
                frame,
                subcomp_root,
                drawn,
            },
            deps,
            hash,
            cacheable,
        );
        Ok(Some((id, mode)))
    }

    /// Everything a layer's node needs but its place in the draw list: its nested composition (compiled), its hash
    /// and whether it bakes onto an effect canvas. `None` when the layer draws nothing at `frame`.
    #[allow(clippy::too_many_arguments)]
    fn layer_parts(
        &mut self,
        comp_id: Option<&str>,
        timeline: &Timeline,
        layer: &Layer,
        frame: i64,
        canvas: (u32, u32),
        logical: (f64, f64),
        fps: f64,
    ) -> Result<Option<LayerParts>, RenderGraphError> {
        if matches!(layer.content, Content::Null) {
            return Ok(None);
        }
        let mut deps = Vec::new();
        let mut subcomp_root = None;
        if let Content::Composition {
            id, width, height, ..
        } = &layer.content
            && let Some(comp) = self.project.compositions.get(id)
        {
            if self.active_comps.contains(id) {
                return Err(RenderGraphError::CompositionCycle {
                    composition_id: id.clone(),
                });
            }
            let scene = Scene {
                timeline,
                canvas: (f64::from(canvas.0), f64::from(canvas.1)),
                logical,
                fps,
                ..Scene::root(self.project)
            };
            let Some((inner, local)) = scene.inside(self.project, layer, frame) else {
                return Ok(None);
            };
            let comp_canvas = (
                inner.canvas.0.round().max(2.0) as u32,
                inner.canvas.1.round().max(2.0) as u32,
            );
            self.active_comps.insert(id.clone());
            let comp_res = self.compile_scene(
                Some(id),
                &comp.timeline,
                local,
                comp_canvas,
                (*width, *height),
                comp.fps,
                None,
            );
            self.active_comps.remove(id);
            let child_root = comp_res?;
            subcomp_root = Some(child_root);
            deps.push(child_root);
        }

        let effects = timeline.effects_for(layer, frame);
        // Layer styles bake onto the same canvas as effects, after them.
        let has_effects = crate::compose::needs_effect_pass(layer, &effects);
        let sub_hash = subcomp_root.map(|r| self.node_hash(r));
        let hash = self.hash_layer(
            comp_id, timeline, layer, &effects, frame, canvas, logical, fps, sub_hash,
        );
        let hash = self.with_layer_inputs(
            hash,
            (comp_id, &layer.id),
            timeline,
            &effects,
            (frame, canvas, logical, fps),
        )?;
        let cacheable = has_effects
            || subcomp_root.is_some()
            || matches!(
                layer.content,
                Content::Text(_) | Content::Shape(_) | Content::Subtitle(_)
            );
        Ok(Some(LayerParts {
            deps,
            subcomp_root,
            has_effects,
            hash,
            cacheable,
        }))
    }

    /// Folds the layers that `owner`'s cross-layer effects read into `hash`, so the owner's cached picture changes when
    /// they do, the way the drawer reads them: a source that is no layer of the composition, or that is already being
    /// resolved (a layer reading itself, or two reading each other), is read as nothing and its pass skipped; a source
    /// outside its time at `frame` is read as a transparent canvas. A composition source's nested scene is compiled for
    /// its hash only and its nodes dropped again (the drawer draws the source itself), so the graph keeps no node that
    /// nothing depends on. Returns `hash` unchanged when no effect reads another layer.
    fn with_layer_inputs(
        &mut self,
        hash: ContentHash,
        (comp_id, owner): (Option<&str>, &str),
        timeline: &Timeline,
        effects: &[Effect],
        (frame, canvas, logical, fps): (i64, (u32, u32), (f64, f64), f64),
    ) -> Result<ContentHash, RenderGraphError> {
        let refs: Vec<&str> = effects
            .iter()
            .filter_map(crate::effects::layer_ref)
            .collect();
        if refs.is_empty() {
            return Ok(hash);
        }
        let key = (comp_id.map(str::to_owned), owner.to_owned());
        let fresh = self.active_refs.insert(key.clone());
        let mut h = Sha256::new();
        h.tag(b"layer_inputs");
        h.bytes(&hash.0);
        h.u64_le(refs.len() as u64);
        let mut failed = None;
        for id in refs {
            h.str(id);
            let source = timeline.layer(id).filter(|l| {
                !self
                    .active_refs
                    .contains(&(comp_id.map(str::to_owned), l.id.clone()))
            });
            match source {
                None => h.u8(0),
                Some(l) if frame < l.from || frame >= l.from + l.duration_in_frames => h.u8(1),
                Some(l) => {
                    // Nodes are numbered by their place in `nodes` and none before `compiled` refers to one after it.
                    let compiled = self.nodes.len();
                    let parts = self.layer_parts(comp_id, timeline, l, frame, canvas, logical, fps);
                    self.nodes.truncate(compiled);
                    match parts {
                        Ok(None) => h.u8(1),
                        Ok(Some(parts)) => {
                            h.u8(2);
                            h.bytes(&parts.hash.0);
                        }
                        Err(e) => {
                            failed = Some(e);
                            break;
                        }
                    }
                }
            }
        }
        if fresh {
            self.active_refs.remove(&key);
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(h.finish()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_transition(
        &mut self,
        comp_id: Option<&str>,
        timeline: &Timeline,
        draw: &TransitionDraw<'_>,
        frame: i64,
        canvas: (u32, u32),
        logical: (f64, f64),
        fps: f64,
        draw_index: usize,
    ) -> Result<RenderNodeId, RenderGraphError> {
        let mut deps = Vec::new();
        let left_node = self.compile_layer(
            comp_id, timeline, &draw.left, frame, canvas, logical, fps, draw_index,
        )?;
        let right_node = self.compile_layer(
            comp_id,
            timeline,
            &draw.right,
            frame,
            canvas,
            logical,
            fps,
            draw_index,
        )?;
        let left_hash = left_node.map(|id| {
            deps.push(id);
            self.node_hash(id)
        });
        let right_hash = right_node.map(|id| {
            deps.push(id);
            self.node_hash(id)
        });
        let mut h = Sha256::new();
        h.tag(b"transition");
        h.opt_str(comp_id);
        self.salt(&mut h);
        h.bool(self.omit_guide_layers);
        h.i64_le(frame);
        h.f64_le(logical.0);
        h.f64_le(logical.1);
        h.f64_le(fps);
        h.str(&draw.transition.id);
        h.str(&draw.transition.presentation);
        hash_transition_timing(&mut h, draw.transition.timing);
        h.f64_le(draw.transition.duration_in_frames);
        h.u32_le(draw.transition.direction);
        h.option_f64(draw.transition.alignment);
        h.i64_le(draw.left_span.0);
        h.i64_le(draw.left_span.1);
        h.i64_le(draw.right_span.0);
        h.i64_le(draw.right_span.1);
        h.f64_le(draw.progress);
        for (k, v) in &draw.transition.properties {
            h.str(k);
            match v {
                TransitionProperty::Number(n) => {
                    h.u8(0);
                    h.f64_le(*n);
                }
                TransitionProperty::List(items) => {
                    h.u8(1);
                    h.u64_le(items.len() as u64);
                    for item in items {
                        h.option_f64(*item);
                    }
                }
            }
        }
        h.option_hash(left_hash);
        h.option_hash(right_hash);
        let hash = h.finish();
        Ok(self.push_node(
            RenderNodeKind::Transition {
                comp_id: comp_id.map(str::to_owned),
                draw_index,
                transition_id: draw.transition.id.clone(),
                frame,
                omit_guide_layers: self.omit_guide_layers,
            },
            deps,
            hash,
            true,
        ))
    }

    fn hash_composite_prefix(
        &self,
        comp_id: Option<&str>,
        inputs: &[RenderNodeId],
        canvas: (u32, u32),
        background: Option<[u8; 3]>,
    ) -> ContentHash {
        let mut h = Sha256::new();
        h.tag(b"composite_prefix");
        h.opt_str(comp_id);
        self.salt(&mut h);
        h.u32_le(canvas.0);
        h.u32_le(canvas.1);
        match background {
            Some(bg) => {
                h.u8(1);
                h.bytes(&bg);
            }
            None => h.u8(0),
        }
        h.u64_le(inputs.len() as u64);
        for &id in inputs {
            h.bytes(&self.node_hash(id).0);
        }
        h.finish()
    }

    #[allow(clippy::too_many_arguments)]
    fn hash_adjustment(
        &self,
        comp_id: Option<&str>,
        adj: &AdjustmentLayer,
        effects: &[Effect],
        input_hash: ContentHash,
        canvas: (u32, u32),
        logical: (f64, f64),
        fps: f64,
        frame: i64,
    ) -> ContentHash {
        let mut h = Sha256::new();
        h.tag(b"adjustment");
        h.opt_str(comp_id);
        self.salt(&mut h);
        h.u32_le(canvas.0);
        h.u32_le(canvas.1);
        h.f64_le(logical.0);
        h.f64_le(logical.1);
        h.f64_le(fps);
        h.i64_le(frame);
        h.str(&adj.id);
        h.bytes(&input_hash.0);
        hash_effects(&mut h, effects);
        h.finish()
    }

    fn hash_output(
        &self,
        comp_id: Option<&str>,
        inputs: &[RenderNodeId],
        canvas: (u32, u32),
        background: Option<[u8; 3]>,
    ) -> ContentHash {
        let mut h = Sha256::new();
        h.tag(b"output");
        h.opt_str(comp_id);
        self.salt(&mut h);
        h.u32_le(canvas.0);
        h.u32_le(canvas.1);
        match background {
            Some(bg) => {
                h.u8(1);
                h.bytes(&bg);
            }
            None => h.u8(0),
        }
        h.u64_le(inputs.len() as u64);
        for &id in inputs {
            h.bytes(&self.node_hash(id).0);
        }
        h.finish()
    }

    #[allow(clippy::too_many_arguments)]
    fn hash_layer(
        &self,
        comp_id: Option<&str>,
        timeline: &Timeline,
        layer: &Layer,
        effects: &[Effect],
        frame: i64,
        canvas: (u32, u32),
        logical: (f64, f64),
        fps: f64,
        subcomp_hash: Option<ContentHash>,
    ) -> ContentHash {
        let mut h = Sha256::new();
        h.tag(b"layer");
        h.opt_str(comp_id);
        self.salt(&mut h);
        h.bool(self.omit_guide_layers);
        h.u32_le(self.project.width);
        h.u32_le(self.project.height);
        h.u32_le(canvas.0);
        h.u32_le(canvas.1);
        h.f64_le(logical.0);
        h.f64_le(logical.1);
        h.f64_le(fps);
        h.i64_le(frame);
        h.str(&layer.id);
        h.str(&layer.track_id);
        h.i64_le(layer.from);
        h.i64_le(layer.duration_in_frames);
        h.u32_le(layer.blend_mode);
        h.bool(layer.is_guide);
        h.u8(match layer.auto_orient {
            AutoOrientMode::Off => 0,
            AutoOrientMode::TowardsPointOfInterest => 1,
            AutoOrientMode::AlongPath => 2,
            AutoOrientMode::TowardsCamera => 3,
        });
        h.option_f64(layer.time_remap);
        h.f64_le(layer.fade_in_seconds);
        h.f64_le(layer.fade_out_seconds);
        match layer.source_size {
            Some((w, height)) => {
                h.u8(1);
                h.f64_le(w);
                h.f64_le(height);
            }
            None => h.u8(0),
        }
        hash_transform_props(&mut h, layer.transform.as_ref());
        hash_transform_3d(&mut h, &layer.transform_3d);
        h.u8(u8::from(layer.collapse_transformations));
        hash_crop(&mut h, layer.crop.as_ref());
        hash_pin(&mut h, layer.pin.as_ref());
        hash_transform_override(&mut h, layer.live.as_ref());
        hash_motion_layers(&mut h, &layer.motion_layers);
        hash_motion_modifiers(&mut h, &layer.motion_modifiers);
        if let Some(kf) = timeline.keyframes(&layer.id) {
            h.u8(1);
            hash_item_keyframes(&mut h, kf);
            let mut dep_visited = HashSet::new();
            dep_visited.insert(layer.id.clone());
            hash_item_dependencies(&mut h, timeline, kf, &mut dep_visited, &self.memo);
            hash_foreign_reads(&mut h, self.project, timeline, &layer.id, &self.memo);
        } else {
            h.u8(0);
        }
        let mut visited_parents = HashSet::new();
        hash_parent_chain(
            &mut h,
            timeline,
            layer.parent.as_ref(),
            &mut visited_parents,
            &self.memo,
        );
        let masks = timeline.masks_over(layer, frame);
        h.u64_le(masks.len() as u64);
        for m in masks {
            hash_mask_layer(&mut h, timeline, m, &self.memo);
        }
        hash_effects(&mut h, effects);
        hash_layer_styles(&mut h, &layer.layer_styles);
        if let Some(meta) = &layer.metadata {
            h.tag(b"layer_metadata");
            hash_metadata_value(&mut h, meta);
        }
        h.option_hash(subcomp_hash);
        match &layer.content {
            Content::Null => h.u8(0),
            Content::Image { media_id } => {
                h.u8(1);
                self.hash_media_ref(&mut h, media_id);
            }
            Content::Composition {
                id,
                width,
                height,
                source_start,
                speed,
                source_fps,
                ..
            } => {
                h.u8(2);
                h.str(id);
                h.f64_le(*width);
                h.f64_le(*height);
                h.i64_le(*source_start);
                h.f64_le(*speed);
                h.option_f64(*source_fps);
            }
            Content::Text(style) => {
                h.u8(3);
                hash_text_style(&mut h, style);
            }
            Content::Lottie { media_id, timing } => {
                h.u8(4);
                self.hash_media_ref(&mut h, media_id);
                h.bool(timing.looped);
                h.bool(timing.reversed);
                h.f64_le(timing.speed);
                h.f64_le(timing.frame_rate);
                h.f64_le(timing.total_frames);
            }
            Content::Video {
                media_id,
                clip,
                speaks,
                embedded_audio,
                input_color,
                look,
                stabilization,
                motion_blur,
                shadow_pieces,
                shadow_ranges,
            } => {
                h.u8(5);
                self.hash_media_ref(&mut h, media_id);
                h.f64_le(source_seconds(clip, frame, fps));
                h.option_f64(clip.source_fps);
                h.option_f64(clip.timing.source_start);
                h.option_f64(clip.timing.source_end);
                h.option_f64(clip.timing.duration_in_frames);
                h.option_f64(clip.timing.speed);
                h.bool(clip.timing.reversed);
                h.bool(*speaks);
                hash_embedded_audio(&mut h, embedded_audio);
                h.option_str(input_color.as_deref());
                hash_clip_look(&mut h, look.as_ref());
                hash_stabilization(&mut h, stabilization.as_deref());
                hash_motion_blur(&mut h, motion_blur.as_ref());
                h.u64_le(shadow_pieces.len() as u64);
                for sp in shadow_pieces {
                    hash_shadow_piece(&mut h, sp);
                }
                h.u64_le(shadow_ranges.len() as u64);
                for sr in shadow_ranges {
                    hash_shadow_range(&mut h, sr);
                }
            }
            Content::Shape(style) => {
                h.u8(6);
                hash_shape_style(&mut h, style);
            }
            Content::Subtitle(seg) => {
                h.u8(7);
                hash_subtitle(&mut h, seg);
            }
            Content::GltfModel(model) => {
                h.u8(8);
                self.hash_media_ref(&mut h, &model.media_id);
                h.f64_le(model.scale);
                h.f64_le(model.ibl_intensity);
                h.bool(model.casts_shadows);
                h.bool(model.receives_shadows);
                if let Some(m) = model.metallic_override {
                    h.u8(1);
                    h.f64_le(m);
                } else {
                    h.u8(0);
                }
                if let Some(r) = model.roughness_override {
                    h.u8(1);
                    h.f64_le(r);
                } else {
                    h.u8(0);
                }
                for c in model.base_color_tint {
                    h.f64_le(c);
                }
            }
        }
        h.finish()
    }

    fn hash_media_ref(&self, h: &mut Sha256, media_id: &str) {
        h.str(media_id);
        h.option_str(self.project.media.get(media_id).map(String::as_str));
        if let Some(fp) = self.media_fingerprints.get(media_id) {
            h.u8(1);
            h.str(&fp.path);
            h.u64_le(fp.byte_len);
            h.u64_le(fp.modified_unix_secs);
            h.u32_le(fp.modified_nanos);
        } else {
            h.u8(0);
        }
    }
}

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

fn hash_transition_timing(h: &mut Sha256, timing: TransitionTiming) {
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

fn hash_parent_chain(
    h: &mut Sha256,
    timeline: &Timeline,
    binding: Option<&Binding>,
    visited: &mut HashSet<String>,
    memo: &DependencyMemo,
) {
    hash_dependency_graph(h, timeline, visited, memo, vec![HashStep::Parent(binding)]);
}

fn hash_reference(h: &mut Sha256, r: Option<&Reference>) {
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

fn hash_mask_layer(h: &mut Sha256, timeline: &Timeline, m: &MaskLayer, memo: &DependencyMemo) {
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

fn hash_transform_props(h: &mut Sha256, t: Option<&TransformProperties>) {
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

fn hash_transform_3d(h: &mut Sha256, t: &Transform3D) {
    h.bool(t.is_3d);
    for arr in [t.position, t.scale, t.anchor, t.rotation, t.orientation] {
        for v in arr {
            h.f64_le(v);
        }
    }
}

fn hash_crop(h: &mut Sha256, c: Option<&CropSettings>) {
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

fn hash_pin(h: &mut Sha256, p: Option<&CornerPin>) {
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

fn hash_transform_override(h: &mut Sha256, o: Option<&TransformOverride>) {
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

fn hash_item_keyframes(h: &mut Sha256, kf: &ItemKeyframes) {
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

fn hash_item_dependencies(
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
fn hash_expression_inputs(h: &mut Sha256, content: &Content) {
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
fn hash_foreign_reads(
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

fn hash_motion_layers(h: &mut Sha256, layers: &[MotionAnimationLayer]) {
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

fn hash_motion_modifiers(h: &mut Sha256, modifiers: &[MotionModifier]) {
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

fn hash_effects(h: &mut Sha256, effects: &[Effect]) {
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

fn hash_layer_styles(h: &mut Sha256, styles: &[LayerStyle]) {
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

fn hash_text_style(h: &mut Sha256, style: &TextStyle) {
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

fn hash_shape_style(h: &mut Sha256, style: &ShapeStyle) {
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

fn hash_subtitle(h: &mut Sha256, seg: &SubtitleSegment) {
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

fn hash_embedded_audio(h: &mut Sha256, a: &EmbeddedAudio) {
    h.bool(a.muted);
    h.f64_le(a.volume);
    h.f64_le(a.speed);
    h.bool(a.is_reversed);
    h.f64_le(a.pitch_semitones);
}

fn hash_clip_look(h: &mut Sha256, look: Option<&ClipLook>) {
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

fn hash_stabilization(h: &mut Sha256, stab: Option<&StabilizationSettings>) {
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

fn hash_motion_blur(h: &mut Sha256, mb: Option<&MotionBlurSpec>) {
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

fn hash_shadow_piece(h: &mut Sha256, sp: &ShadowPiece) {
    h.str(&sp.job_id);
    h.i64_le(sp.start_frame);
    h.i64_le(sp.frames);
    h.option_str(sp.file_name.as_deref());
    h.option_str(sp.path.as_deref());
}

fn hash_shadow_range(h: &mut Sha256, sr: &ShadowRange) {
    h.str(&sr.job_id);
    h.i64_le(sr.start_frame);
    h.i64_le(sr.end_frame);
}

fn hash_metadata_value(h: &mut Sha256, val: &crate::project::MetadataValue) {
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

/// Pure-Rust SHA-256 implementation (FIPS 180-4) with zero external crate dependencies
/// so `editor-core` produces 100% deterministic content hashes across processes and platforms.
struct Sha256 {
    state: [u32; 8],
    len_bits: u64,
    buf: [u8; 64],
    buf_len: usize,
}

impl Sha256 {
    const INIT: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];

    fn new() -> Self {
        Self {
            state: Self::INIT,
            len_bits: 0,
            buf: [0u8; 64],
            buf_len: 0,
        }
    }

    fn tag(&mut self, tag: &[u8]) {
        self.str_bytes(tag);
    }

    fn str(&mut self, s: &str) {
        self.str_bytes(s.as_bytes());
    }

    fn opt_str(&mut self, s: Option<&str>) {
        self.option_str(s);
    }

    fn option_str(&mut self, s: Option<&str>) {
        match s {
            Some(v) => {
                self.u8(1);
                self.str(v);
            }
            None => self.u8(0),
        }
    }

    fn str_bytes(&mut self, bytes: &[u8]) {
        self.u64_le(bytes.len() as u64);
        self.bytes(bytes);
    }

    fn u8(&mut self, v: u8) {
        self.bytes(&[v]);
    }

    fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }

    fn u32_le(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }

    fn u64_le(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }

    fn i64_le(&mut self, v: i64) {
        self.bytes(&v.to_le_bytes());
    }

    fn f64_le(&mut self, v: f64) {
        let canonical = if v == 0.0 {
            0.0f64.to_bits()
        } else {
            v.to_bits()
        };
        self.u64_le(canonical);
    }

    fn option_f64(&mut self, v: Option<f64>) {
        match v {
            Some(n) => {
                self.u8(1);
                self.f64_le(n);
            }
            None => self.u8(0),
        }
    }

    fn option_hash(&mut self, h: Option<ContentHash>) {
        match h {
            Some(v) => {
                self.u8(1);
                self.bytes(&v.0);
            }
            None => self.u8(0),
        }
    }

    fn bytes(&mut self, data: &[u8]) {
        self.len_bits = self
            .len_bits
            .wrapping_add((data.len() as u64).wrapping_mul(8));
        let mut offset = 0usize;
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            offset += take;
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while offset + 64 <= data.len() {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[offset..offset + 64]);
            Self::compress(&mut self.state, &block);
            offset += 64;
        }
        if offset < data.len() {
            let rem = data.len() - offset;
            self.buf[..rem].copy_from_slice(&data[offset..]);
            self.buf_len = rem;
        }
    }

    fn finish(mut self) -> ContentHash {
        let total_bits = self.len_bits;
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            Self::compress(&mut self.state, &block);
            self.buf_len = 0;
        }
        for b in &mut self.buf[self.buf_len..56] {
            *b = 0;
        }
        self.buf[56..64].copy_from_slice(&total_bits.to_be_bytes());
        let block = self.buf;
        Self::compress(&mut self.state, &block);

        let mut out = [0u8; 32];
        for (idx, word) in self.state.iter().enumerate() {
            out[idx * 4..idx * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        ContentHash(out)
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        let (chunks, _) = block.as_chunks::<4>();
        for (i, chunk) in chunks.iter().enumerate() {
            w[i] = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for (k, &wi) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(*k)
                .wrapping_add(wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    fn verify_dag_cycle_detection() {
        let a: usize = kani::any();
        let b: usize = kani::any();
        kani::assume(a < 4 && b < 4);
        let mut nodes = Vec::new();
        for i in 0..4 {
            let mut deps = Vec::new();
            if i == a {
                deps.push(RenderNodeId(b));
            }
            if i == b {
                deps.push(RenderNodeId(a));
            }
            nodes.push(RenderNode {
                id: RenderNodeId(i),
                kind: RenderNodeKind::Output {
                    comp_id: None,
                    inputs: deps.clone(),
                    canvas: (64, 64),
                },
                deps,
                hash: ContentHash([i as u8; 32]),
                cacheable: false,
            });
        }
        let graph = RenderGraph {
            nodes,
            root: Some(RenderNodeId(0)),
            canvas: (64, 64),
            format_tag: 1,
        };
        assert_eq!(graph.validate(), Err(RenderGraphError::CycleDetected));
    }

    #[kani::proof]
    fn verify_topological_order() {
        let edge_01: bool = kani::any();
        let edge_12: bool = kani::any();
        let edge_02: bool = kani::any();
        let deps0 = Vec::new();
        let mut deps1 = Vec::new();
        let mut deps2 = Vec::new();
        if edge_01 {
            deps1.push(RenderNodeId(0));
        }
        if edge_12 {
            deps2.push(RenderNodeId(1));
        }
        if edge_02 {
            deps2.push(RenderNodeId(0));
        }
        let graph = RenderGraph {
            nodes: vec![
                RenderNode {
                    id: RenderNodeId(0),
                    kind: RenderNodeKind::Output {
                        comp_id: None,
                        inputs: deps0.clone(),
                        canvas: (32, 32),
                    },
                    deps: deps0,
                    hash: ContentHash([0; 32]),
                    cacheable: false,
                },
                RenderNode {
                    id: RenderNodeId(1),
                    kind: RenderNodeKind::Output {
                        comp_id: None,
                        inputs: deps1.clone(),
                        canvas: (32, 32),
                    },
                    deps: deps1,
                    hash: ContentHash([1; 32]),
                    cacheable: false,
                },
                RenderNode {
                    id: RenderNodeId(2),
                    kind: RenderNodeKind::Output {
                        comp_id: None,
                        inputs: deps2.clone(),
                        canvas: (32, 32),
                    },
                    deps: deps2,
                    hash: ContentHash([2; 32]),
                    cacheable: false,
                },
            ],
            root: Some(RenderNodeId(2)),
            canvas: (32, 32),
            format_tag: 1,
        };
        let order = graph.validate().expect("acyclic 3-node DAG");
        assert_eq!(order.len(), 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::SCHEMA_VERSION;
    use proptest::prelude::*;
    use serde_json::json;

    #[test]
    fn sha256_matches_standard_vector_and_hex_roundtrips() {
        let mut h = Sha256::new();
        h.bytes(b"abc");
        let digest = h.finish();
        assert_eq!(
            digest.to_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(ContentHash::from_hex(&digest.to_hex()), Some(digest));
        assert_eq!(ContentHash::from_hex("bad"), None);
    }

    fn five_layer_nested_project(title: &str) -> Project {
        let json = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "p-dag",
            "name": "DAG Test",
            "metadata": {
                "width": 640,
                "height": 360,
                "fps": 30,
                "backgroundColor": "#101018"
            },
            "timeline": {
                "tracks": [
                    {"id": "v5", "name": "V5", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                    {"id": "v4", "name": "V4", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                    {"id": "v3", "name": "V3", "kind": "video", "order": 2, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                    {"id": "v2", "name": "V2", "kind": "video", "order": 3, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                    {"id": "v1", "name": "V1", "kind": "video", "order": 4, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
                ],
                "items": [
                    {
                        "id": "bg-comp", "type": "composition", "trackId": "v1",
                        "compositionId": "sub-1", "from": 0, "durationInFrames": 60,
                        "compositionWidth": 640, "compositionHeight": 360, "sourceStart": 0, "speed": 1,
                        "transform": {"x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1}
                    },
                    {
                        "id": "mid-rect", "type": "shape", "trackId": "v2",
                        "from": 0, "durationInFrames": 60,
                        "shapeType": "rectangle", "fillColor": "#884422",
                        "transform": {"x": -40, "y": 20, "width": 220, "height": 120, "rotation": 0, "opacity": 0.9}
                    },
                    {
                        "id": "mid-adj", "type": "adjustment", "trackId": "v3",
                        "from": 0, "durationInFrames": 60,
                        "effects": [{"id": "fx1", "enabled": true, "effect": {"type": "gpu-effect", "gpuEffectType": "gpu-contrast", "params": {"contrast": 1.15}}}]
                    },
                    {
                        "id": "badge-star", "type": "shape", "trackId": "v4",
                        "from": 0, "durationInFrames": 60,
                        "shapeType": "star", "fillColor": "#eedd55", "points": 5, "innerRadius": 0.4,
                        "transform": {"x": 120, "y": -60, "width": 90, "height": 90, "rotation": 0, "opacity": 1}
                    },
                    {
                        "id": "top-title", "type": "text", "trackId": "v5",
                        "from": 0, "durationInFrames": 60,
                        "text": title, "color": "#ffffff", "fontSize": 32,
                        "transform": {"x": 0, "y": 110, "width": 400, "height": 60, "rotation": 0, "opacity": 1}
                    }
                ],
                "transitions": [],
                "keyframes": [],
                "compositions": [
                    {
                        "id": "sub-1",
                        "name": "Sub",
                        "fps": 30,
                        "width": 640,
                        "height": 360,
                        "durationInFrames": 60,
                        "transitions": [],
                        "keyframes": [],
                        "tracks": [
                            {"id": "st2", "name": "S2", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []},
                            {"id": "st1", "name": "S1", "kind": "video", "order": 1, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}
                        ],
                        "items": [
                            {
                                "id": "sub-shape-1", "type": "shape", "trackId": "st1",
                                "from": 0, "durationInFrames": 60,
                                "shapeType": "rectangle", "fillColor": "#112233",
                                "transform": {"x": 0, "y": 0, "width": 640, "height": 360, "rotation": 0, "opacity": 1}
                            },
                            {
                                "id": "sub-shape-2", "type": "shape", "trackId": "st2",
                                "from": 0, "durationInFrames": 60,
                                "shapeType": "circle", "fillColor": "#445566",
                                "transform": {"x": 20, "y": -10, "width": 160, "height": 160, "rotation": 0, "opacity": 1}
                            }
                        ]
                    }
                ]
            }
        });
        Project::parse(&json.to_string()).expect("valid nested project")
    }

    fn layer_hash(g: &RenderGraph, id: &str) -> ContentHash {
        g.nodes
            .iter()
            .find(|n| matches!(&n.kind, RenderNodeKind::Layer { layer_id, .. } if layer_id == id))
            .map(|n| n.hash)
            .unwrap_or_else(|| panic!("no layer node for `{id}`"))
    }

    #[test]
    fn a_layer_drawn_on_a_different_canvas_has_a_different_hash() {
        // The node cache keeps one picture per hash, so a layer drawn at two sizes must not share one.
        let p = five_layer_nested_project("T");
        let fp = HashMap::new();
        let full = compile_render_graph(&p, 5, (640, 360), 1, false, &fp).expect("full");
        let half = compile_render_graph(&p, 5, (320, 180), 1, false, &fp).expect("half");
        for id in ["top-title", "badge-star", "bg-comp", "sub-shape-1"] {
            assert_ne!(layer_hash(&full, id), layer_hash(&half, id), "`{id}`");
        }
        let again = compile_render_graph(&p, 5, (640, 360), 1, false, &fp).expect("again");
        assert_eq!(
            layer_hash(&full, "top-title"),
            layer_hash(&again, "top-title")
        );
    }

    fn cross_layer_project(a_reads: &str, b_reads: &str, b_color: &str, b_from: i64) -> Project {
        let displace = |reads: &str| {
            json!([{"id": "fx", "enabled": true, "effect": {"type": "gpu-effect",
                "gpuEffectType": "gpu-displacement-map", "params": {"layer": reads, "maxHorizontal": 12}}}])
        };
        let json = json!({
            "schemaVersion": SCHEMA_VERSION,
            "metadata": {"width": 320, "height": 180, "fps": 30},
            "timeline": {
                "tracks": [
                    {"id": "t2", "name": "T2", "kind": "video", "order": 0, "items": []},
                    {"id": "t1", "name": "T1", "kind": "video", "order": 1, "items": []}
                ],
                "items": [
                    {"id": "a", "type": "shape", "trackId": "t2", "from": 0, "durationInFrames": 30,
                     "shapeType": "rectangle", "fillColor": "#ffffff", "effects": displace(a_reads),
                     "transform": {"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}},
                    {"id": "b", "type": "shape", "trackId": "t1", "from": b_from, "durationInFrames": 30,
                     "shapeType": "circle", "fillColor": b_color, "effects": displace(b_reads),
                     "transform": {"x": 0, "y": 0, "width": 80, "height": 80, "rotation": 0, "opacity": 1}}
                ],
                "transitions": [], "keyframes": [], "compositions": []
            }
        });
        Project::parse(&json.to_string()).expect("valid cross-layer project")
    }

    #[test]
    fn a_cross_layer_effect_folds_its_source_into_the_owners_hash_and_reads_cycles_as_nothing() {
        let fp = HashMap::new();
        let graph =
            |p: &Project| compile_render_graph(p, 5, (320, 180), 1, false, &fp).expect("graph");
        let base = graph(&cross_layer_project("b", "", "#ff0000", 0));
        let recolored = graph(&cross_layer_project("b", "", "#00ff00", 0));
        assert_ne!(
            layer_hash(&base, "a"),
            layer_hash(&recolored, "a"),
            "a reads b's pixels"
        );
        // A layer outside its time at the frame reads as a transparent canvas, so its colour no longer matters; a
        // name that is no layer reads as nothing (the pass is skipped), which is not the same picture.
        let later = graph(&cross_layer_project("b", "", "#ff0000", 20));
        let later_recolored = graph(&cross_layer_project("b", "", "#00ff00", 20));
        assert_eq!(layer_hash(&later, "a"), layer_hash(&later_recolored, "a"));
        assert_ne!(layer_hash(&later, "a"), layer_hash(&base, "a"));
        let missing = graph(&cross_layer_project("gone", "", "#ff0000", 0));
        assert_ne!(layer_hash(&missing, "a"), layer_hash(&base, "a"));
        assert_ne!(layer_hash(&missing, "a"), layer_hash(&later, "a"));
        // A layer reading itself, or two reading each other, compiles (no recursion) and stays deterministic.
        let mutual = graph(&cross_layer_project("b", "a", "#ff0000", 0));
        let again = graph(&cross_layer_project("b", "a", "#ff0000", 0));
        assert_eq!(layer_hash(&mutual, "a"), layer_hash(&again, "a"));
        assert_ne!(
            layer_hash(&mutual, "a"),
            layer_hash(&base, "a"),
            "b now reads a"
        );
        let selfish = graph(&cross_layer_project("a", "", "#ff0000", 0));
        assert!(selfish.validate().is_ok());
        // An effect with no layer chosen leaves the hash as plain effects make it.
        let unset = graph(&cross_layer_project("", "", "#ff0000", 0));
        let unset_recolored = graph(&cross_layer_project("", "", "#00ff00", 0));
        assert_eq!(layer_hash(&unset, "a"), layer_hash(&unset_recolored, "a"));
    }

    /// `matte` is the fill layer's `trackMatte` as its layer id and mode.
    fn matte_project(matte: Option<(&str, &str)>, matte_color: &str, matte_from: i64) -> Project {
        let matte = matte.map(|(layer, mode)| json!({"layerId": layer, "mode": mode}));
        let json = json!({
            "schemaVersion": SCHEMA_VERSION,
            "metadata": {"width": 320, "height": 180, "fps": 30},
            "timeline": {
                "tracks": [
                    {"id": "t2", "name": "T2", "kind": "video", "order": 0, "items": []},
                    {"id": "t1", "name": "T1", "kind": "video", "order": 1, "visible": false, "items": []}
                ],
                "items": [
                    {"id": "fill", "type": "shape", "trackId": "t2", "from": 0, "durationInFrames": 30,
                     "shapeType": "rectangle", "fillColor": "#ffffff", "trackMatte": matte,
                     "transform": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1}},
                    {"id": "matte", "type": "shape", "trackId": "t1", "from": matte_from, "durationInFrames": 30,
                     "shapeType": "circle", "fillColor": matte_color,
                     "transform": {"x": 0, "y": 0, "width": 80, "height": 80, "rotation": 0, "opacity": 1}}
                ],
                "transitions": [], "keyframes": [], "compositions": []
            }
        });
        Project::parse(&json.to_string()).expect("valid track matte project")
    }

    #[test]
    fn a_track_matte_is_an_edge_of_its_layer_and_its_layer_is_not_drawn() {
        let fp = HashMap::new();
        let graph =
            |p: &Project| compile_render_graph(p, 5, (320, 180), 1, false, &fp).expect("graph");
        let luma = Some(("matte", "luma"));
        let base = graph(&matte_project(luma, "#808080", 0));
        assert!(base.validate().is_ok());
        let fill = base
            .nodes
            .iter()
            .find(
                |n| matches!(&n.kind, RenderNodeKind::Layer { layer_id, .. } if layer_id == "fill"),
            )
            .expect("the filled layer's node");
        let matte = fill
            .deps
            .iter()
            .filter_map(|d| base.node(*d))
            .find_map(|n| match &n.kind {
                RenderNodeKind::MatteSource {
                    layer_id, drawn, ..
                } => Some((layer_id.clone(), *drawn, n.cacheable)),
                _ => None,
            });
        assert_eq!(matte, Some(("matte".to_owned(), true, true)));
        // The matte layer (on a hidden track, which a matte ignores) has no node of its own.
        assert!(!base.nodes.iter().any(
            |n| matches!(&n.kind, RenderNodeKind::Layer { layer_id, .. } if layer_id == "matte")
        ));
        // The matte's pixels and the mode reach the layer's hash.
        let recolored = graph(&matte_project(luma, "#ffffff", 0));
        assert_ne!(layer_hash(&base, "fill"), layer_hash(&recolored, "fill"));
        let inverted = graph(&matte_project(
            Some(("matte", "lumaInverted")),
            "#808080",
            0,
        ));
        assert_ne!(layer_hash(&base, "fill"), layer_hash(&inverted, "fill"));
        // Outside its time the matte is empty, whatever its colour.
        let later = graph(&matte_project(luma, "#808080", 20));
        let later_recolored = graph(&matte_project(luma, "#ffffff", 20));
        assert_eq!(
            layer_hash(&later, "fill"),
            layer_hash(&later_recolored, "fill")
        );
        assert!(
            later
                .nodes
                .iter()
                .any(|n| matches!(&n.kind, RenderNodeKind::MatteSource { drawn: false, .. }))
        );
        // A matte naming no layer, or the layer itself, is no matte: the layer hashes as it does without one.
        let none = graph(&matte_project(None, "#808080", 0));
        for orphan in ["gone", "fill"] {
            let g = graph(&matte_project(Some((orphan, "alpha")), "#808080", 0));
            assert_eq!(
                layer_hash(&g, "fill"),
                layer_hash(&none, "fill"),
                "`{orphan}`"
            );
            assert!(
                !g.nodes
                    .iter()
                    .any(|n| matches!(&n.kind, RenderNodeKind::MatteSource { .. }))
            );
        }
    }

    #[test]
    fn a_composition_read_only_as_a_cross_layer_source_leaves_no_node_that_nothing_depends_on() {
        // `a` displaces by the composition layer `src`, which sits on a hidden track: it is drawn only as `a`'s input.
        let project = |fill: &str| {
            let json = json!({
                "schemaVersion": SCHEMA_VERSION,
                "metadata": {"width": 320, "height": 180, "fps": 30},
                "timeline": {
                    "tracks": [
                        {"id": "hidden", "name": "H", "kind": "video", "order": 0, "visible": false, "items": []},
                        {"id": "t1", "name": "T1", "kind": "video", "order": 1, "items": []}
                    ],
                    "items": [
                        {"id": "src", "type": "composition", "trackId": "hidden", "from": 0, "durationInFrames": 30,
                         "compositionId": "inner", "compositionWidth": 320, "compositionHeight": 180,
                         "transform": {"x": 0, "y": 0, "width": 320, "height": 180, "rotation": 0, "opacity": 1}},
                        {"id": "a", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 30,
                         "shapeType": "rectangle", "fillColor": "#ffffff",
                         "effects": [{"id": "fx", "enabled": true, "effect": {"type": "gpu-effect",
                            "gpuEffectType": "gpu-displacement-map", "params": {"layer": "src", "maxHorizontal": 12}}}],
                         "transform": {"x": 0, "y": 0, "width": 100, "height": 60, "rotation": 0, "opacity": 1}}
                    ],
                    "transitions": [], "keyframes": [],
                    "compositions": [{
                        "id": "inner", "name": "Inner", "width": 320, "height": 180, "fps": 30, "durationInFrames": 30,
                        "tracks": [{"id": "it", "name": "IT", "kind": "video", "order": 0}],
                        "items": [{"id": "disc", "type": "shape", "trackId": "it", "from": 0, "durationInFrames": 30,
                            "shapeType": "circle", "fillColor": fill,
                            "transform": {"x": 0, "y": 0, "width": 80, "height": 80, "rotation": 0, "opacity": 1}}]
                    }]
                }
            });
            Project::parse(&json.to_string()).expect("valid cross-layer composition project")
        };
        let fp = HashMap::new();
        let graph = |fill: &str| {
            compile_render_graph(&project(fill), 5, (320, 180), 1, false, &fp).expect("graph")
        };
        let white = graph("#ffffff");
        let mut reached = vec![false; white.nodes.len()];
        let mut stack = vec![white.root.expect("a root")];
        while let Some(id) = stack.pop() {
            if !std::mem::replace(&mut reached[id.0], true) {
                stack.extend(white.nodes[id.0].deps.iter().copied());
            }
        }
        let orphans: Vec<_> = white
            .nodes
            .iter()
            .filter(|n| !reached[n.id.0])
            .map(|n| &n.kind)
            .collect();
        assert!(orphans.is_empty(), "nodes nothing depends on: {orphans:?}");
        assert!(
            white
                .nodes
                .iter()
                .all(|n| n.deps.iter().all(|d| d.0 < white.nodes.len()))
        );
        // The source's content still reaches the reader's hash.
        assert_ne!(layer_hash(&white, "a"), layer_hash(&graph("#ff0000"), "a"));
    }

    #[test]
    fn enabled_layer_styles_bake_the_layer_on_an_effect_canvas_and_disabled_ones_do_not() {
        let fp = HashMap::new();
        let with_drop_shadow = |enabled: bool| {
            let mut p = five_layer_nested_project("T");
            let star = p
                .timeline
                .layers
                .iter_mut()
                .find(|l| l.id == "badge-star")
                .unwrap();
            star.layer_styles = vec![crate::project::LayerStyle {
                enabled,
                ..crate::project::LayerStyle::with_defaults(
                    "ds",
                    editor_types::layer::LayerStyleKind::DropShadow,
                )
            }];
            p
        };
        let off = with_drop_shadow(false);
        let on = with_drop_shadow(true);
        let effects_of = |p: &Project| {
            let g = compile_render_graph(p, 5, (640, 360), 1, false, &fp).expect("graph");
            g.nodes
                .iter()
                .find_map(|n| match &n.kind {
                    RenderNodeKind::Layer {
                        layer_id,
                        has_effects,
                        ..
                    } if layer_id == "badge-star" => Some((*has_effects, n.cacheable, n.hash)),
                    _ => None,
                })
                .unwrap()
        };
        let (off_fx, _, off_hash) = effects_of(&off);
        let (on_fx, on_cache, on_hash) = effects_of(&on);
        assert!(!off_fx && on_fx && on_cache);
        assert_ne!(off_hash, on_hash);
    }

    #[test]
    fn top_title_edit_preserves_lower_prefix_and_subcomp_hashes() {
        let p1 = five_layer_nested_project("ORIGINAL TITLE");
        let p2 = five_layer_nested_project("UPDATED TITLE");
        let fp = HashMap::new();

        let g1 = compile_render_graph(&p1, 5, (640, 360), 1, false, &fp).expect("g1");
        let g2 = compile_render_graph(&p2, 5, (640, 360), 1, false, &fp).expect("g2");
        assert_eq!(g1.nodes.len(), g2.nodes.len());

        let prefix1 = g1
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, RenderNodeKind::CompositePrefix { .. }))
            .map(|n| n.hash)
            .collect::<Vec<_>>();
        let prefix2 = g2
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, RenderNodeKind::CompositePrefix { .. }))
            .map(|n| n.hash)
            .collect::<Vec<_>>();
        assert!(!prefix1.is_empty());
        assert_eq!(prefix1, prefix2, "lower prefixes must match byte-for-byte");

        let root1 = g1.node(g1.root.unwrap()).unwrap().hash;
        let root2 = g2.node(g2.root.unwrap()).unwrap().hash;
        assert_ne!(root1, root2, "root hash must change when top title changes");
    }

    #[test]
    fn motion_layers_modifiers_and_temporal_handles_invalidate_node_hash() {
        let mut p1 = five_layer_nested_project("A");
        let fp = HashMap::new();
        let g1 = compile_render_graph(&p1, 5, (640, 360), 1, false, &fp).expect("g1");

        // Adding a motion modifier to a layer must change its node hash.
        let mut p_mod = p1.clone();
        p_mod.timeline.layers[0]
            .motion_modifiers
            .push(crate::motion::MotionModifier {
                kind: crate::motion::MotionModifierKind::Sway,
                enabled: true,
                amplitude: 12.0,
                frequency: 1.5,
                phase_frames: 0.0,
                seed: 7.0,
                channel_gains: Default::default(),
            });
        let g_mod = compile_render_graph(&p_mod, 5, (640, 360), 1, false, &fp).expect("g_mod");
        assert_ne!(
            g1.node(g1.root.unwrap()).unwrap().hash,
            g_mod.node(g_mod.root.unwrap()).unwrap().hash
        );

        // Changing keyframe ease_in / spatial handles must also invalidate the node hash.
        p1.timeline.layers[0].live = None;
        let layer_id = p1.timeline.layers[0].id.clone();
        let mut kf = crate::keyframes::ItemKeyframes::default();
        kf.lanes.push(crate::keyframes::KeyframeLane {
            property: editor_types::property::PropertyId::X,
            keyframes: vec![crate::keyframes::UnifiedKeyframe {
                frame: 0.0,
                value: editor_types::property::PropertyValue::Scalar(10.0),
                easing: crate::keyframes::Easing::Linear,
                config: None,
                ease_in: Some(crate::keyframes::TemporalHandle {
                    speed: Some(0.5),
                    influence: Some(33.0),
                }),
                ease_out: None,
                spatial: Some(crate::keyframes::Spatial {
                    in_tangent: Some([1.0, 2.0]),
                    out_tangent: None,
                }),
            }],
        });
        p1.timeline.keyframes.insert(layer_id.clone(), kf);
        let g_kf1 = compile_render_graph(&p1, 5, (640, 360), 1, false, &fp).expect("g_kf1");

        p1.timeline.keyframes.get_mut(&layer_id).unwrap().lanes[0].keyframes[0].spatial =
            Some(crate::keyframes::Spatial {
                in_tangent: Some([9.0, 2.0]),
                out_tangent: None,
            });
        let g_kf2 = compile_render_graph(&p1, 5, (640, 360), 1, false, &fp).expect("g_kf2");
        assert_ne!(
            g_kf1.node(g_kf1.root.unwrap()).unwrap().hash,
            g_kf2.node(g_kf2.root.unwrap()).unwrap().hash
        );
    }

    #[test]
    fn validate_rejects_cycles_self_edges_and_out_of_bounds_edges() {
        let mut g = compile_render_graph(
            &five_layer_nested_project("A"),
            0,
            (640, 360),
            1,
            false,
            &HashMap::new(),
        )
        .unwrap();
        let last = g.nodes.len() - 1;
        g.nodes[0].deps.push(RenderNodeId(last));
        assert_eq!(g.validate(), Err(RenderGraphError::CycleDetected));

        g.nodes[0].deps = vec![RenderNodeId(0)];
        assert_eq!(g.validate(), Err(RenderGraphError::CycleDetected));

        g.nodes[0].deps = vec![RenderNodeId(999)];
        assert!(matches!(
            g.validate(),
            Err(RenderGraphError::InvalidEdge { .. })
        ));
    }

    proptest! {
        #[test]
        fn random_dag_validates_topologically_and_back_edge_cycles_fail(
            edge_mask in proptest::collection::vec(any::<bool>(), 28)
        ) {
            let n = 8usize;
            let mut nodes = Vec::with_capacity(n);
            let mut idx = 0usize;
            for i in 0..n {
                let mut deps = Vec::new();
                for j in 0..i {
                    if edge_mask.get(idx).copied().unwrap_or(false) {
                        deps.push(RenderNodeId(j));
                    }
                    idx += 1;
                }
                nodes.push(RenderNode {
                    id: RenderNodeId(i),
                    kind: RenderNodeKind::Output {
                        comp_id: None,
                        inputs: deps.clone(),
                        canvas: (64, 64),
                    },
                    deps,
                    hash: ContentHash([i as u8; 32]),
                    cacheable: true,
                });
            }
            let graph = RenderGraph {
                nodes: nodes.clone(),
                root: Some(RenderNodeId(n - 1)),
                canvas: (64, 64),
                format_tag: 1,
            };
            let order = graph.validate().expect("lower-index DAG must validate");
            prop_assert_eq!(order.len(), n);
            let mut pos = vec![0usize; n];
            for (p, nid) in order.iter().enumerate() {
                pos[nid.0] = p;
            }
            for node in &graph.nodes {
                for dep in &node.deps {
                    prop_assert!(pos[dep.0] < pos[node.id.0]);
                }
            }

            let mut cyclic = graph;
            for (i, node) in cyclic.nodes.iter_mut().enumerate().skip(1) {
                if !node.deps.contains(&RenderNodeId(i - 1)) {
                    node.deps.push(RenderNodeId(i - 1));
                }
            }
            cyclic.nodes[0].deps.push(RenderNodeId(n - 1));
            prop_assert_eq!(cyclic.validate(), Err(RenderGraphError::CycleDetected));
        }
    }

    #[test]
    fn linked_and_expression_controller_keyframes_invalidate_layer_node_hash() {
        let base_json = serde_json::json!({
            "schemaVersion": "2.1",
            "id": "dep-hash",
            "name": "Dep Hash",
            "metadata": {"width": 640, "height": 360, "fps": 30},
            "timeline": {
                "tracks": [{"id": "t0", "kind": "video", "visible": true, "order": 0, "items": []}],
                "items": [
                    {
                        "id": "ctrl",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "type": "controller",
                        "controllerKind": "null",
                        "transform": {"x": 0, "y": 0}
                    },
                    {
                        "id": "link-box",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "type": "shape",
                        "shapeType": "rectangle",
                        "fillColor": "#ffffff",
                        "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1}
                    },
                    {
                        "id": "expr-box",
                        "trackId": "t0",
                        "from": 0,
                        "durationInFrames": 30,
                        "type": "shape",
                        "shapeType": "rectangle",
                        "fillColor": "#00ff00",
                        "transform": {"x": 0, "y": 0, "width": 100, "height": 100, "rotation": 0, "opacity": 1}
                    }
                ],
                "transitions": [],
                "keyframes": [
                    {
                        "itemId": "ctrl",
                        "lanes": [{
                            "property": "x",
                            "keyframes": [{"frame": 0, "value": 10, "easing": "linear"}]
                        }]
                    },
                    {
                        "itemId": "link-box",
                        "lanes": [],
                        "links": [{
                            "type": "link",
                            "targetProperty": "x",
                            "sourceItemId": "ctrl",
                            "sourceProperty": "x",
                            "enabled": true
                        }]
                    },
                    {
                        "itemId": "expr-box",
                        "lanes": [],
                        "expressions": [{
                            "type": "expression",
                            "targetProperty": "y",
                            "source": "prop('ctrl', 'x') * 2",
                            "enabled": true
                        }]
                    }
                ],
                "compositions": []
            }
        });
        let p1 = Project::parse(&base_json.to_string()).expect("p1");
        let mut p2 = p1.clone();
        p2.timeline.keyframes.get_mut("ctrl").unwrap().lanes[0].keyframes[0].value =
            editor_types::property::PropertyValue::Scalar(250.0);

        let fp = HashMap::new();
        let g1 = compile_render_graph(&p1, 0, (640, 360), 1, false, &fp).expect("g1");
        let g2 = compile_render_graph(&p2, 0, (640, 360), 1, false, &fp).expect("g2");

        let hash_for = |g: &RenderGraph, lid: &str| {
            g.nodes
                .iter()
                .find(|n| matches!(&n.kind, RenderNodeKind::Layer { layer_id, .. } if layer_id == lid))
                .expect("layer node")
                .hash
        };
        assert_ne!(hash_for(&g1, "link-box"), hash_for(&g2, "link-box"));
        assert_ne!(hash_for(&g1, "expr-box"), hash_for(&g2, "expr-box"));
    }

    /// A root layer reads a layer of another composition through a dynamic lookup (`toComp`,
    /// `.parent`, a Layer Control): moving that layer changes the reader's key, so no stale frame
    /// is served, and a frame where nothing it reads moved keeps its key.
    #[test]
    fn dynamic_expression_reads_of_another_composition_change_the_reader_key() {
        let track = |id: &str, order: u32| {
            json!({"id": id, "kind": "video", "order": order, "visible": true, "muted": false,
                   "solo": false, "volume": 0, "items": []})
        };
        let shape = |id: &str, track: &str, x: f64| {
            json!({"id": id, "type": "shape", "trackId": track, "from": 0, "durationInFrames": 30,
                   "shapeType": "rectangle", "fillColor": "#884422",
                   "transform": {"x": x, "y": 0, "width": 100, "height": 50, "rotation": 0, "opacity": 1}})
        };
        let project = |source: &str, logo_x: f64| {
            let mut child = shape("child", "o2", 10.0);
            child["transformParent"] = json!({"parentItemId": "logo",
                "parentReference": {"x": logo_x, "y": 0, "width": 100, "height": 50, "rotation": 0},
                "childLocalReference": {"x": 10, "y": 0, "width": 100, "height": 50, "rotation": 0},
                "childWorldReference": {"x": 10, "y": 0, "width": 100, "height": 50, "rotation": 0}});
            let json = json!({
                "schemaVersion": SCHEMA_VERSION, "id": "p", "name": "p",
                "metadata": {"width": 640, "height": 360, "fps": 30, "backgroundColor": "#000000"},
                "timeline": {
                    "tracks": [track("v1", 0)],
                    "items": [shape("reader", "v1", 0.0)],
                    "transitions": [],
                    "keyframes": [{"itemId": "reader", "lanes": [], "expressions": [{
                        "type": "expression", "targetProperty": "position", "source": source,
                        "enabled": true, "language": "ae"}]}],
                    "compositions": [{
                        "id": "other", "name": "other", "fps": 30, "width": 640, "height": 360,
                        "durationInFrames": 30, "transitions": [],
                        "tracks": [track("o1", 0), track("o2", 1), track("o3", 2)],
                        "items": [shape("logo", "o1", logo_x), child, shape("holder", "o3", -50.0)],
                        "keyframes": [{"itemId": "holder", "lanes": [], "controls": [
                            {"id": "target", "name": "Target", "kind": "layer", "value": "logo"}]}]
                    }]
                }
            });
            Project::parse(&json.to_string()).expect("valid project")
        };
        let reader_key = |p: &Project| {
            compile_render_graph(p, 5, (640, 360), 1, false, &HashMap::new())
                .expect("graph")
                .nodes
                .iter()
                .find(|n| {
                    matches!(&n.kind, RenderNodeKind::Layer { comp_id: None, layer_id, .. } if layer_id == "reader")
                })
                .expect("the reader's node")
                .hash
        };
        for source in [
            "comp('other').layer('logo').toComp([0, 0])",
            "comp('other').layer('child').parent.transform.position",
            "comp('other').layer('holder').effect('Target')('Layer').transform.position",
        ] {
            let before = project(source, 40.0);
            let references = before
                .timeline
                .keyframes("reader")
                .expect("keyframes")
                .expressions[0]
                .references()
                .clone();
            assert!(
                references.dynamic,
                "{source} reads through a dynamic lookup"
            );
            assert_eq!(
                reader_key(&before),
                reader_key(&project(source, 40.0)),
                "{source}"
            );
            assert_ne!(
                reader_key(&before),
                reader_key(&project(source, 140.0)),
                "{source}: moving `logo` in `other` changes the reader's key"
            );
        }
    }

    #[test]
    fn color_config_fingerprint_salts_managed_graph_and_leaves_unmanaged_unchanged() {
        use crate::project::{ColorManagement, SCHEMA_VERSION};
        use serde_json::json;

        let doc = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "p",
            "name": "p",
            "metadata": {"width": 64, "height": 36, "fps": 30, "backgroundColor": "#000000"},
            "timeline": {
                "tracks": [{"id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}],
                "items": [{"id": "s1", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 10, "shapeType": "rectangle", "fillColor": "#ffffff"}],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        });
        let plain = Project::parse(&doc.to_string()).expect("plain");
        let mut managed = plain.clone();
        managed.color_management = Some(ColorManagement {
            config: "/configs/custom.ocio".into(),
            ..ColorManagement::aces()
        });

        let fp_a = HashMap::from([(
            COLOR_CONFIG_FINGERPRINT_KEY.to_owned(),
            MediaFingerprint {
                path: "/configs/custom.ocio#sha256:aaaa".into(),
                byte_len: 100,
                modified_unix_secs: 10,
                modified_nanos: 0,
            },
        )]);
        let fp_b = HashMap::from([(
            COLOR_CONFIG_FINGERPRINT_KEY.to_owned(),
            MediaFingerprint {
                path: "/configs/custom.ocio#sha256:bbbb".into(),
                byte_len: 100,
                modified_unix_secs: 10,
                modified_nanos: 0,
            },
        )]);

        let hashes = |p: &Project, fp: &HashMap<String, MediaFingerprint>| -> Vec<ContentHash> {
            compile_render_graph(p, 0, (64, 36), 1, false, fp)
                .expect("graph")
                .nodes
                .iter()
                .map(|n| n.hash)
                .collect()
        };
        assert_eq!(hashes(&plain, &HashMap::new()), hashes(&plain, &fp_a));
        assert_ne!(hashes(&managed, &fp_a), hashes(&managed, &fp_b));
    }

    #[test]
    fn gpu_10_working_format_changes_render_graph_hashes() {
        use crate::project::SCHEMA_VERSION;
        use editor_types::WorkingFormat;
        use serde_json::json;

        let doc = json!({
            "schemaVersion": SCHEMA_VERSION,
            "id": "wf",
            "name": "wf",
            "metadata": {"width": 64, "height": 36, "fps": 30, "backgroundColor": "#000000"},
            "timeline": {
                "tracks": [{"id": "t1", "name": "V1", "kind": "video", "order": 0, "visible": true, "muted": false, "solo": false, "volume": 0, "items": []}],
                "items": [{"id": "s1", "type": "shape", "trackId": "t1", "from": 0, "durationInFrames": 10, "shapeType": "rectangle", "fillColor": "#ffffff"}],
                "transitions": [],
                "keyframes": [],
                "compositions": []
            }
        });
        let p16 = Project::parse(&doc.to_string()).expect("p16");
        let mut p32 = p16.clone();
        p32.working_format = WorkingFormat::Float32;
        let h16: Vec<ContentHash> =
            compile_render_graph(&p16, 0, (64, 36), 1, false, &HashMap::new())
                .expect("g16")
                .nodes
                .iter()
                .map(|n| n.hash)
                .collect();
        let h32: Vec<ContentHash> =
            compile_render_graph(&p32, 0, (64, 36), 1, false, &HashMap::new())
                .expect("g32")
                .nodes
                .iter()
                .map(|n| n.hash)
                .collect();
        assert_ne!(
            h16, h32,
            "switching working_format must invalidate render-graph hashes"
        );
    }
}
