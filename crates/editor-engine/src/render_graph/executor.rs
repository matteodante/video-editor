use crate::disk_cache::format_tag;
use crate::render_graph::cache::RenderGraphDiagnostics;
use crate::scene::{FrameDrawer, PlacedLayer, ResolvedLayer, Source};
use editor_core::compose::{Scene, canvas_placement};
use editor_core::project::{AdjustmentLayer, Content, Draw, Layer, TransitionDraw};
use editor_core::render_plan::{
    ContentHash, MediaFingerprint, RenderGraph, RenderNodeId, RenderNodeKind, compile_render_graph,
};
use editor_gpu::compositing::{LayerPlacement, Picture};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::UNIX_EPOCH;

/// Collects host file metadata fingerprints across media files without leaking `std::fs` into `editor-core`.
pub fn media_fingerprints_from_paths(
    files: &HashMap<String, PathBuf>,
) -> HashMap<String, MediaFingerprint> {
    let mut out = HashMap::with_capacity(files.len());
    for (id, path) in files {
        let Ok(meta) = std::fs::metadata(path) else {
            continue;
        };
        let (modified_unix_secs, modified_nanos) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
        out.insert(
            id.clone(),
            MediaFingerprint {
                path: path.to_string_lossy().into_owned(),
                byte_len: meta.len(),
                modified_unix_secs,
                modified_nanos,
            },
        );
    }
    out
}

/// Evaluates `drawer` at `(frame, size)` through a validated DAG [`RenderGraph`] and optional [`TwoTierNodeCache`].
pub fn execute_scene<'d, 'a, 'k>(
    drawer: &'d FrameDrawer<'a, 'k>,
    encoder: &mut wgpu::CommandEncoder,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    let tag = format_tag(drawer.format).map_or(0, |(t, _)| t);
    let fingerprints = drawer
        .node_cache
        .map(|_| collect_project_media_fingerprints(drawer))
        .unwrap_or_default();
    let graph = compile_render_graph(
        drawer.project,
        frame,
        size,
        tag,
        omit_guide_layers,
        &fingerprints,
    )
    .map_err(|e| format!("render graph error: {e}"))?;

    let mut diag = RenderGraphDiagnostics {
        total_nodes: graph.nodes.len(),
        ..RenderGraphDiagnostics::default()
    };

    if drawer.node_cache.is_none() {
        let scene = Scene::root_at(drawer.project, size);
        let placed = drawer.scene_layers_mode(encoder, &scene, frame, omit_guide_layers)?;
        diag.rendered_nodes = graph.nodes.len();
        return Ok((placed, diag));
    }

    let root_id = graph.root.ok_or("render graph missing root output node")?;
    let mut ctx = ExecContext {
        drawer,
        graph: &graph,
        root_size: size,
        omit_guide_layers,
        diag: &mut diag,
        memo: HashMap::new(),
    };
    let placed = ctx.eval_output(encoder, root_id)?;
    if let Some(cache) = drawer.node_cache {
        let (vram_bytes, ssd_bytes) = cache.snapshot_sizes();
        diag.vram_bytes = vram_bytes;
        diag.ssd_bytes = ssd_bytes;
    }
    Ok((placed, diag))
}

fn collect_project_media_fingerprints(
    drawer: &FrameDrawer<'_, '_>,
) -> HashMap<String, MediaFingerprint> {
    let mut paths: HashMap<String, PathBuf> = HashMap::new();
    let Some(kit) = drawer.video else {
        return HashMap::new();
    };
    let Some(lookup) = kit.original_path else {
        return HashMap::new();
    };
    for id in drawer.project.media.keys() {
        if let Some(p) = lookup(id) {
            paths.insert(id.clone(), p);
        }
    }
    media_fingerprints_from_paths(&paths)
}

struct ExecContext<'d, 'a, 'k, 'g> {
    drawer: &'d FrameDrawer<'a, 'k>,
    graph: &'g RenderGraph,
    root_size: (u32, u32),
    omit_guide_layers: bool,
    diag: &'g mut RenderGraphDiagnostics,
    memo: HashMap<RenderNodeId, Vec<(LayerPlacement, Source)>>,
}

impl<'d, 'a, 'k, 'g> ExecContext<'d, 'a, 'k, 'g> {
    fn queue(&self) -> Option<&'a wgpu::Queue> {
        self.drawer
            .queue
            .or_else(|| self.drawer.video.and_then(|v| v.queue))
            .or_else(|| self.drawer.text.map(|t| t.queue))
    }

    fn scene_for_comp<'s>(
        &self,
        comp_id: Option<&str>,
        canvas: (u32, u32),
    ) -> Result<Scene<'s>, String>
    where
        'a: 's,
    {
        match comp_id {
            None => Ok(Scene::root_at(self.drawer.project, self.root_size)),
            Some(id) => {
                let comp = self
                    .drawer
                    .project
                    .compositions
                    .get(id)
                    .ok_or_else(|| format!("missing composition `{id}` in render graph"))?;
                Ok(Scene {
                    timeline: &comp.timeline,
                    canvas: (f64::from(canvas.0), f64::from(canvas.1)),
                    logical: (comp.width, comp.height),
                    fps: comp.fps,
                })
            }
        }
    }

    fn lookup_cached(&mut self, hash: ContentHash) -> Option<Picture> {
        let cache = self.drawer.node_cache?;
        cache.lookup(
            self.drawer.device,
            self.queue(),
            self.drawer.compositor.pool(),
            hash,
            self.drawer.format,
            self.diag,
        )
    }

    fn store_cached(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        hash: ContentHash,
        picture: &Picture,
        size: (u32, u32),
    ) {
        let Some(cache) = self.drawer.node_cache else {
            return;
        };
        cache.store(
            self.drawer.device,
            encoder,
            self.drawer.compositor,
            hash,
            picture,
            size.0,
            size.1,
            self.drawer.format,
        );
    }

    fn target_usage(&self) -> wgpu::TextureUsages {
        let base = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        if self.drawer.node_cache.is_some() {
            base | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST
        } else {
            base
        }
    }

    fn eval_output(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        node_id: RenderNodeId,
    ) -> Result<Vec<PlacedLayer>, String> {
        let node = self
            .graph
            .node(node_id)
            .ok_or_else(|| format!("invalid output node {}", node_id.0))?
            .clone();
        let RenderNodeKind::Output { inputs, canvas, .. } = &node.kind else {
            return Err("expected Output node".into());
        };
        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
        let mut raw = Vec::new();
        for &inp in inputs {
            raw.extend(self.eval_raw(encoder, inp)?);
        }
        raw.into_iter()
            .map(|(placement, source)| {
                let mask = self.drawer.rasterize_mask(&placement.masks, *canvas)?;
                Ok(PlacedLayer {
                    placement,
                    source,
                    mask,
                })
            })
            .collect()
    }

    fn eval_raw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        node_id: RenderNodeId,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        if let Some(existing) = self.memo.get(&node_id) {
            return Ok(existing.clone());
        }
        let node = self
            .graph
            .node(node_id)
            .ok_or_else(|| format!("invalid render node {}", node_id.0))?
            .clone();

        let result = match &node.kind {
            RenderNodeKind::CompositePrefix {
                comp_id,
                inputs,
                canvas,
                background,
            } => self.eval_composite_prefix(
                encoder,
                node.hash,
                comp_id.as_deref(),
                inputs,
                *canvas,
                *background,
            )?,
            RenderNodeKind::Adjustment {
                comp_id,
                draw_index,
                adjustment_id,
                input,
                frame,
            } => self.eval_adjustment(
                encoder,
                node.hash,
                comp_id.as_deref(),
                *draw_index,
                adjustment_id,
                *input,
                *frame,
            )?,
            RenderNodeKind::Layer {
                comp_id,
                draw_index,
                frame,
                subcomp_root,
                has_effects,
                ..
            } => self.eval_layer(
                encoder,
                node.hash,
                node.cacheable,
                comp_id.as_deref(),
                *draw_index,
                *frame,
                *subcomp_root,
                *has_effects,
            )?,
            RenderNodeKind::Transition {
                comp_id,
                draw_index,
                frame,
                ..
            } => {
                self.eval_transition(encoder, node.hash, comp_id.as_deref(), *draw_index, *frame)?
            }
            RenderNodeKind::Output { .. } => {
                return Err("nested Output must be evaluated through eval_subcomp_picture".into());
            }
        };

        self.memo.insert(node_id, result.clone());
        Ok(result)
    }

    fn eval_composite_prefix(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        hash: ContentHash,
        _comp_id: Option<&str>,
        inputs: &[RenderNodeId],
        canvas: (u32, u32),
        background: Option<[u8; 3]>,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        if let Some(cached) = self.lookup_cached(hash) {
            return Ok(vec![(
                full_canvas_placement(canvas, 0),
                Source::Drawn(Rc::new(cached)),
            )]);
        }

        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
        let mut raw = Vec::new();
        for &inp in inputs {
            raw.extend(self.eval_raw(encoder, inp)?);
        }
        let mut prepared = Vec::with_capacity(raw.len());
        for (placement, source) in raw {
            let mask = self.drawer.rasterize_mask(&placement.masks, canvas)?;
            prepared.push((placement, source, mask));
        }
        let resolved: Vec<ResolvedLayer<'_>> = prepared
            .iter()
            .map(|(p, s, m)| Ok((p.clone(), self.drawer.resolve_source(s)?, m.as_deref())))
            .collect::<Result<_, String>>()?;

        let target = self.drawer.compositor.pool().take(
            self.drawer.device,
            "render-graph prefix",
            canvas,
            self.drawer.format,
            self.target_usage(),
        );
        match background {
            Some(bg) => self.drawer.compositor.encode_layers(
                self.drawer.device,
                encoder,
                target.texture(),
                bg,
                &resolved,
            ),
            None => self.drawer.compositor.encode_picture_layers(
                self.drawer.device,
                encoder,
                target.texture(),
                &resolved,
            ),
        }
        let pic = Picture::from_pooled(target);
        self.store_cached(encoder, hash, &pic, canvas);
        Ok(vec![(
            full_canvas_placement(canvas, 0),
            Source::Drawn(Rc::new(pic)),
        )])
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_adjustment(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        hash: ContentHash,
        comp_id: Option<&str>,
        draw_index: usize,
        adjustment_id: &str,
        input: RenderNodeId,
        frame: i64,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        let scene_canvas = match comp_id {
            None => self.root_size,
            Some(id) => {
                let comp = self
                    .drawer
                    .project
                    .compositions
                    .get(id)
                    .ok_or_else(|| format!("missing comp `{id}`"))?;
                (
                    comp.width.round().max(2.0) as u32,
                    comp.height.round().max(2.0) as u32,
                )
            }
        };
        if let Some(cached) = self.lookup_cached(hash) {
            return Ok(vec![(
                full_canvas_placement(scene_canvas, 0),
                Source::Drawn(Rc::new(cached)),
            )]);
        }

        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
        let below_raw = self.eval_raw(encoder, input)?;
        let scene = self.scene_for_comp(comp_id, scene_canvas)?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        let below_pic = self
            .drawer
            .flush_layers_to_picture(encoder, &below_raw, size)?;
        let draws = if self.omit_guide_layers {
            scene.timeline.draws_for_export(frame)
        } else {
            scene.timeline.draws_at(frame)
        };
        let adj: &AdjustmentLayer = draws
            .get(draw_index)
            .and_then(|d| match d {
                Draw::Adjustment(a) => Some(*a),
                _ => None,
            })
            .ok_or_else(|| format!("missing adjustment `{adjustment_id}` at draw {draw_index}"))?;
        let effects = scene.timeline.adjustment_effects(adj, frame);
        let result = self
            .drawer
            .run_effect_chain(encoder, &scene, &adj.id, &below_pic, &effects, frame)?;
        self.store_cached(encoder, hash, &result, size);
        Ok(vec![(
            full_canvas_placement(size, 0),
            Source::Drawn(Rc::new(result)),
        )])
    }

    #[allow(clippy::too_many_arguments)]
    fn eval_layer(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        hash: ContentHash,
        cacheable: bool,
        comp_id: Option<&str>,
        draw_index: usize,
        frame: i64,
        subcomp_root: Option<RenderNodeId>,
        has_effects: bool,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        let comp_canvas = comp_canvas_for(self.drawer, comp_id, self.root_size)?;
        let scene = self.scene_for_comp(comp_id, comp_canvas)?;
        let draws = if self.omit_guide_layers {
            scene.timeline.draws_for_export(frame)
        } else {
            scene.timeline.draws_at(frame)
        };
        let layer: &Layer = draws
            .get(draw_index)
            .and_then(|d| match d {
                Draw::Layer(l) => Some(*l),
                _ => None,
            })
            .ok_or_else(|| format!("missing layer at draw {draw_index}"))?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);

        if has_effects
            && cacheable
            && let Some(cached) = self.lookup_cached(hash)
        {
            let mut after = canvas_placement(&scene, layer, frame).map_err(|e| e.0)?;
            if self.drawer.effects.is_some_and(|kit| kit.masks_before) {
                after.masks = Default::default();
            }
            after.blend_mode = layer.blend_mode;
            return Ok(vec![(after, Source::Drawn(Rc::new(cached)))]);
        }

        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
        let mut raw = Vec::new();
        if let (Content::Composition { .. }, Some(sub_id)) = (&layer.content, subcomp_root) {
            if let Some((inner, local)) = scene.inside(self.drawer.project, layer, frame) {
                let inner_size = (inner.canvas.0 as u32, inner.canvas.1 as u32);
                let place_ok = layer.pin.is_some()
                    || (self.drawer.place)(&scene, layer, inner_size, frame)
                        .map_err(|e| e.0)?
                        .is_some();
                if place_ok {
                    let sub_hash = self
                        .graph
                        .node(sub_id)
                        .map_or(ContentHash::ZERO, |n| n.hash);
                    let pic = if let Some(cached_sub) = self.lookup_cached(sub_hash) {
                        cached_sub
                    } else {
                        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
                        let sub_node = self
                            .graph
                            .node(sub_id)
                            .ok_or_else(|| format!("missing subcomp root {}", sub_id.0))?
                            .clone();
                        let RenderNodeKind::Output { inputs, canvas, .. } = &sub_node.kind else {
                            return Err("subcomp root must be Output".into());
                        };
                        let mut children_raw = Vec::new();
                        for &inp in inputs {
                            children_raw.extend(self.eval_raw(encoder, inp)?);
                        }
                        let mut prepared = Vec::with_capacity(children_raw.len());
                        for (p, s) in children_raw {
                            let m = self.drawer.rasterize_mask(&p.masks, *canvas)?;
                            prepared.push((p, s, m));
                        }
                        let refs: Vec<ResolvedLayer<'_>> = prepared
                            .iter()
                            .map(|(p, s, m)| {
                                Ok((p.clone(), self.drawer.resolve_source(s)?, m.as_deref()))
                            })
                            .collect::<Result<_, String>>()?;
                        let target = self.drawer.compositor.pool().take(
                            self.drawer.device,
                            "sub-composition",
                            inner_size,
                            self.drawer.format,
                            self.target_usage(),
                        );
                        self.drawer.compositor.encode_picture_layers(
                            self.drawer.device,
                            encoder,
                            target.texture(),
                            &refs,
                        );
                        let sub_pic = Picture::from_pooled(target);
                        self.store_cached(encoder, sub_hash, &sub_pic, inner_size);
                        let _ = local;
                        sub_pic
                    };
                    self.drawer.finish_media_layer(
                        encoder,
                        &scene,
                        layer,
                        inner_size,
                        Source::Drawn(Rc::new(pic)),
                        frame,
                        &mut raw,
                    )?;
                }
            }
        } else {
            self.drawer.draw_layer(
                encoder,
                &scene,
                layer,
                frame,
                self.omit_guide_layers,
                &mut raw,
            )?;
        }

        if !raw.is_empty() && has_effects {
            let effects = match self.drawer.effects {
                Some(kit) => (kit.effects_for)(scene.timeline, layer, frame),
                None => scene.timeline.effects_for(layer, frame),
            };
            if !effects.is_empty()
                && let Some(drawn) = raw.pop()
            {
                let effected = self
                    .drawer
                    .effected(encoder, &scene, layer, drawn, &effects, frame)?;
                if cacheable && let Source::Drawn(pic) = &effected.1 {
                    self.store_cached(encoder, hash, pic, size);
                }
                raw.push(effected);
            }
        }
        Ok(raw)
    }

    fn eval_transition(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        hash: ContentHash,
        comp_id: Option<&str>,
        draw_index: usize,
        frame: i64,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        let comp_canvas = comp_canvas_for(self.drawer, comp_id, self.root_size)?;
        let scene = self.scene_for_comp(comp_id, comp_canvas)?;
        let draws = if self.omit_guide_layers {
            scene.timeline.draws_for_export(frame)
        } else {
            scene.timeline.draws_at(frame)
        };
        let t_draw: &TransitionDraw<'_> = draws
            .get(draw_index)
            .and_then(|d| match d {
                Draw::Transition(t) => Some(t.as_ref()),
                _ => None,
            })
            .ok_or_else(|| format!("missing transition at draw {draw_index}"))?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if let Some(cached) = self.lookup_cached(hash) {
            let placement = editor_core::compose::transition_placement(&scene, t_draw, frame)
                .map_err(|e| e.0)?;
            return Ok(vec![(placement, Source::Drawn(Rc::new(cached)))]);
        }
        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
        let item =
            self.drawer
                .transition(encoder, &scene, t_draw, frame, self.omit_guide_layers)?;
        if let Source::Drawn(pic) = &item.1 {
            self.store_cached(encoder, hash, pic, size);
        }
        Ok(vec![item])
    }
}

fn comp_canvas_for(
    drawer: &FrameDrawer<'_, '_>,
    comp_id: Option<&str>,
    root_size: (u32, u32),
) -> Result<(u32, u32), String> {
    let Some(id) = comp_id else {
        return Ok(root_size);
    };
    let comp = drawer
        .project
        .compositions
        .get(id)
        .ok_or_else(|| format!("missing composition `{id}` in render graph"))?;
    let sx = f64::from(root_size.0) / f64::from(drawer.project.width).max(1.0);
    let sy = f64::from(root_size.1) / f64::from(drawer.project.height).max(1.0);
    Ok(if (sx - 1.0).abs() < 1e-6 && (sy - 1.0).abs() < 1e-6 {
        (
            comp.width.round().max(2.0) as u32,
            comp.height.round().max(2.0) as u32,
        )
    } else {
        (
            (comp.width * sx).round().max(2.0) as u32,
            (comp.height * sy).round().max(2.0) as u32,
        )
    })
}

fn full_canvas_placement(canvas: (u32, u32), blend_mode: u32) -> LayerPlacement {
    let (w, h) = (canvas.0 as f32, canvas.1 as f32);
    LayerPlacement {
        to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        media: [0.0, 0.0, w, h],
        viewport: [0.0, 0.0, w, h],
        opacity: 1.0,
        blend_mode,
        rounded: None,
        mip_level: 0,
        feather: [0.0; 4],
        masks: Default::default(),
    }
}
