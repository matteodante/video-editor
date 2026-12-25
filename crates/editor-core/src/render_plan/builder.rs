use super::hash::{
    hash_clip_look, hash_crop, hash_effects, hash_embedded_audio, hash_expression_inputs,
    hash_foreign_reads, hash_item_dependencies, hash_item_keyframes, hash_layer_styles,
    hash_mask_layer, hash_metadata_value, hash_motion_blur, hash_motion_layers,
    hash_motion_modifiers, hash_parent_chain, hash_pin, hash_reference, hash_shadow_range,
    hash_shape_style, hash_stabilization, hash_subtitle, hash_text_style, hash_transform_override,
    hash_transform_props, hash_transition_timing,
};
use super::scene3d_hash::{
    auto_orient_tag, hash_gltf_model_ref, hash_layer_material_3d, hash_media_ref,
    hash_non_default_transform_3d, hash_timeline_scene_3d, hash_transform_3d,
};
use super::sha256::Sha256;
use super::{
    COLOR_CONFIG_FINGERPRINT_KEY, ContentHash, MediaFingerprint, RenderGraph, RenderGraphError,
    RenderNode, RenderNodeId, RenderNodeKind,
};
use crate::compose::Scene;
use crate::effects::Effect;
use crate::graph::Binding;
use crate::project::{
    AdjustmentLayer, Content, Draw, Layer, Project, Timeline, TrackMatteMode, TransitionDraw,
};
use crate::timeline::video::source_seconds;
use crate::transitions::Property as TransitionProperty;
use std::collections::{HashMap, HashSet};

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
pub(super) struct DependencyMemo {
    timelines: std::cell::RefCell<HashMap<usize, [u8; 32]>>,
    compositions: std::cell::Cell<Option<[u8; 32]>>,
}

impl DependencyMemo {
    /// Every layer, controller and mask of `timeline` with what an expression reads of it: its
    /// timing, transform, effects, readable content, keyframes (links and expressions included)
    /// and parent. Covering every item makes following dependencies unnecessary.
    pub(super) fn timeline(&self, timeline: &Timeline) -> [u8; 32] {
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
            if !l.enabled {
                h.tag(b"disabled");
            }
            hash_transform_props(&mut h, l.transform.as_ref());
            hash_non_default_transform_3d(&mut h, &l.transform_3d);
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
            if !c.enabled {
                h.tag(b"disabled");
            }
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
            if !m.enabled {
                h.tag(b"disabled");
            }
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
    pub(super) fn compositions(&self, project: &Project) -> [u8; 32] {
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

        let out_hash =
            self.hash_output(comp_id, timeline, frame, &final_inputs, canvas, background);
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
        if let Content::Composition { id, .. } = &layer.content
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
                inner.logical,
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
        if !adj.enabled {
            h.tag(b"disabled");
        }
        h.bytes(&input_hash.0);
        hash_effects(&mut h, effects);
        h.finish()
    }

    fn hash_output(
        &self,
        comp_id: Option<&str>,
        timeline: &Timeline,
        frame: i64,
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
        hash_timeline_scene_3d(
            self.project,
            self.media_fingerprints,
            timeline,
            frame,
            &self.memo,
            &mut h,
        );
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
        if !layer.enabled {
            h.tag(b"disabled");
        }
        h.u8(auto_orient_tag(layer.auto_orient));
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
        hash_layer_material_3d(&mut h, layer.material_3d.as_ref());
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
        hash_parent_chain(
            &mut h,
            timeline,
            layer.parent.as_ref(),
            &mut HashSet::new(),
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
        if let Some(f) = layer.media_fit() {
            h.tag(b"fit");
            h.str(f.as_str());
        }
        match &layer.content {
            Content::Null => h.u8(0),
            Content::Image {
                media_id, speed, ..
            } => {
                h.u8(1);
                self.hash_media_ref(&mut h, media_id);
                h.option_f64(*speed);
            }
            Content::Composition {
                id,
                width,
                height,
                source_start,
                remainder,
                speed,
                source_fps,
            } => {
                let (cw, ch) =
                    crate::compose::composition_dims(self.project, id, (*width, *height));
                h.u8(2);
                h.str(id);
                h.f64_le(cw);
                h.f64_le(ch);
                h.i64_le(*source_start);
                if let Some(r) = remainder {
                    h.i64_le(r.num);
                    h.i64_le(r.den);
                }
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
                ..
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
                    super::hash_shadow_piece_with_fp(&mut h, media_id, sp, self.media_fingerprints);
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
                hash_gltf_model_ref(self.project, self.media_fingerprints, &mut h, model);
            }
        }
        h.finish()
    }

    fn hash_media_ref(&self, h: &mut Sha256, media_id: &str) {
        hash_media_ref(self.project, self.media_fingerprints, h, media_id);
    }
}
