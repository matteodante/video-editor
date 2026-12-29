use crate::disk_cache::format_tag;
use crate::render_graph::cache::{
    RenderGraphDiagnostics, TwoTierNodeCache, read_media_fingerprint,
};
use crate::render_graph::precomp::NestedScenes;
use crate::scene::{FrameDrawer, LayerFinishOptions, MatteInput, PlacedLayer, Source};
use editor_core::compose::{Scene, canvas_placement, layer_opacity};
use editor_core::project::{AdjustmentLayer, Content, Draw, Layer, TransitionDraw};
use editor_core::render_plan::{
    ContentHash, MediaFingerprint, RenderGraph, RenderNodeId, RenderNodeKind, compile_render_graph,
    shadow_piece_fingerprint_key,
};
use editor_core::timeline::layer_styles::any_enabled;
use editor_gpu::compositing::{LayerPlacement, Picture};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

/// Collects host file metadata fingerprints across media files without leaking `std::fs` into `editor-core`.
pub fn media_fingerprints_from_paths(
    files: &HashMap<String, PathBuf>,
) -> HashMap<String, MediaFingerprint> {
    let mut out = HashMap::with_capacity(files.len());
    for (id, path) in files {
        if let Some(fp) = read_media_fingerprint(path) {
            out.insert(id.clone(), fp);
        }
    }
    out
}

/// Evaluates `drawer` at `(frame, size)` through a validated DAG [`RenderGraph`] and optional [`TwoTierNodeCache`].
///
/// 2D-only scenes bypass the 3D compositor with zero extra passes; scenes containing active 3D
/// layers dispatch to [`crate::render_graph::scene3d::execute_scene_3d`].
pub fn execute_scene<'d, 'a, 'k>(
    drawer: &'d FrameDrawer<'a, 'k>,
    encoder: &mut wgpu::CommandEncoder,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    execute_scene_with_passes(
        drawer,
        encoder,
        frame,
        size,
        omit_guide_layers,
        crate::render_graph::scene3d::Scene3dViewOptions::default(),
        None,
    )
}

/// Evaluates `drawer` at `(frame, size)` reusing optional persistent 2.1.0 passes (`Scene3dRenderer`,
/// `Scene3dAssetCache`, `ParticlePass`, `WarpPass`, `OfxPluginPool`, `WasmPluginPool`) and optional
/// 3D multi-camera `view_options`.
pub fn execute_scene_with_passes<'d, 'a, 'k>(
    drawer: &'d FrameDrawer<'a, 'k>,
    encoder: &mut wgpu::CommandEncoder,
    frame: i64,
    size: (u32, u32),
    omit_guide_layers: bool,
    view_options: crate::render_graph::scene3d::Scene3dViewOptions,
    passes: Option<&'d crate::render_graph::PersistentScenePasses>,
) -> Result<(Vec<PlacedLayer>, RenderGraphDiagnostics), String> {
    if crate::render_graph::scene3d::has_3d_layers(drawer, frame, size, omit_guide_layers) {
        return crate::render_graph::scene3d::execute_scene_3d_with_passes(
            drawer,
            encoder,
            frame,
            size,
            omit_guide_layers,
            view_options,
            passes,
        );
    }
    // A float32 project's passes draw other pixels than a float16 one's on the same canvas format; float16 keeps
    // the tags (and so the cached nodes) it had before working formats existed.
    let working = match drawer.compositor.working() {
        editor_gpu::working::WorkingFormat::Float16 => 0,
        editor_gpu::working::WorkingFormat::Float32 => 0x100,
    };
    // A strict render never reuses a node the preview drew from the original in place of a missing cleaned piece.
    let strict = omit_guide_layers || drawer.video.is_some_and(|v| v.require_providers);
    let strict_bit = if strict { 0x200 } else { 0 };
    let tag = format_tag(drawer.format).map_or(0, |(t, _)| t) | working | strict_bit;
    let fingerprints = drawer
        .node_cache
        .map(|cache| collect_project_media_fingerprints(drawer, cache, strict))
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

    let root_id = graph.root.ok_or("render graph missing root output node")?;
    let mut ctx = ExecContext {
        drawer,
        passes,
        graph: &graph,
        root_size: size,
        omit_guide_layers,
        diag: &mut diag,
        memo: HashMap::new(),
        draws_cache: HashMap::new(),
        nested: NestedScenes::default(),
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
    cache: &TwoTierNodeCache,
    strict: bool,
) -> HashMap<String, MediaFingerprint> {
    let mut ids: HashSet<String> = drawer.project.media.keys().cloned().collect();
    for id in drawer.project.timeline.referenced_media_ids() {
        ids.insert(id.to_owned());
    }
    for comp in drawer.project.compositions.values() {
        for id in comp.timeline.referenced_media_ids() {
            ids.insert(id.to_owned());
        }
    }
    if let Some(media_paths) = drawer.media_paths {
        for id in media_paths.keys() {
            ids.insert(id.clone());
        }
    }

    let video_lookup = drawer.video.and_then(|v| v.original_path);
    let mut paths: HashMap<String, PathBuf> = HashMap::new();
    for id in ids {
        let path = drawer
            .media_paths
            .and_then(|m| m.get(&id).cloned())
            .or_else(|| video_lookup.and_then(|lookup| lookup(&id)))
            .or_else(|| drawer.project.media.get(&id).map(PathBuf::from));
        if let Some(p) = path {
            paths.insert(id, p);
        }
    }
    // Looking for every cleaned piece on disk is too slow for each frame of a preview, which may show the original.
    if strict {
        let lookup = |key: &str| {
            drawer
                .media_paths
                .and_then(|m| m.get(key).cloned())
                .or_else(|| video_lookup.and_then(|lookup| lookup(key)))
        };
        let project = drawer.project;
        let nested = project.compositions.values().map(|c| &c.timeline);
        for layer in std::iter::once(&project.timeline)
            .chain(nested)
            .flat_map(|t| t.layers())
        {
            let Content::Video {
                media_id,
                shadow_pieces,
                ..
            } = &layer.content
            else {
                continue;
            };
            let original = paths.get(media_id).cloned();
            for piece in shadow_pieces {
                if let Some(path) = crate::scene::resolve_shadow_piece_path(
                    piece,
                    original.as_deref(),
                    Some(&lookup),
                ) {
                    paths.insert(shadow_piece_fingerprint_key(media_id, piece), path);
                }
            }
        }
    }
    if paths.is_empty() {
        return HashMap::new();
    }
    cache.media_fingerprints_for(&paths)
}

pub(super) struct ExecContext<'d, 'a, 'k, 'g> {
    pub(super) drawer: &'d FrameDrawer<'a, 'k>,
    pub(super) passes: Option<&'d crate::render_graph::PersistentScenePasses>,
    pub(super) graph: &'g RenderGraph,
    root_size: (u32, u32),
    pub(super) omit_guide_layers: bool,
    pub(super) diag: &'g mut RenderGraphDiagnostics,
    memo: HashMap<RenderNodeId, Vec<(LayerPlacement, Source)>>,
    draws_cache: HashMap<(Option<String>, i64), Vec<Draw<'a>>>,
    nested: NestedScenes<'a>,
}

fn ensure_draws<'m, 'a>(
    draws_cache: &'m mut HashMap<(Option<String>, i64), Vec<Draw<'a>>>,
    scene: &Scene<'a>,
    comp_id: Option<&str>,
    frame: i64,
    omit_guide_layers: bool,
) -> &'m [Draw<'a>] {
    let key = (comp_id.map(str::to_owned), frame);
    draws_cache.entry(key).or_insert_with(|| {
        if omit_guide_layers {
            scene.timeline.draws_for_export(frame)
        } else {
            scene.timeline.draws_at(frame)
        }
    })
}

fn lookup_cached_node(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    diag: &mut RenderGraphDiagnostics,
    hash: ContentHash,
) -> Option<Picture> {
    drawer.node_cache?.lookup(
        drawer.device,
        encoder,
        drawer.compositor.pool(),
        hash,
        drawer.format,
        diag,
    )
}

fn store_cached_node(
    drawer: &FrameDrawer<'_, '_>,
    encoder: &mut wgpu::CommandEncoder,
    hash: ContentHash,
    picture: &Picture,
    size: (u32, u32),
) {
    if let Some(cache) = drawer.node_cache {
        cache.store(
            drawer.device,
            encoder,
            drawer.compositor,
            hash,
            picture,
            size.0,
            size.1,
            drawer.format,
        );
    }
}

impl<'d, 'a, 'k, 'g> ExecContext<'d, 'a, 'k, 'g> {
    pub(super) fn scene_for_comp(&self, comp_id: Option<&str>) -> Result<Scene<'a>, String> {
        let measurer = self
            .drawer
            .text
            .map(|kit| kit as &dyn editor_core::text::Measurer);
        self.nested
            .scene(self.drawer.project, comp_id, self.root_size)
            .map(|scene| scene.measured(measurer))
    }

    pub(super) fn lookup_cached(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        hash: ContentHash,
    ) -> Option<Picture> {
        lookup_cached_node(self.drawer, encoder, self.diag, hash)
    }

    pub(super) fn store_cached(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        hash: ContentHash,
        picture: &Picture,
        size: (u32, u32),
    ) {
        store_cached_node(self.drawer, encoder, hash, picture, size);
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

    pub(super) fn eval_raw(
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
                self.matte_of(&node.deps),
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
            RenderNodeKind::MatteSource {
                comp_id,
                layer_id,
                frame,
                subcomp_root,
                drawn,
            } => self.eval_matte_source(
                encoder,
                (node.hash, node.cacheable),
                comp_id.as_deref(),
                layer_id,
                *frame,
                *subcomp_root,
                *drawn,
            )?,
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
        if let Some(cached) = self.lookup_cached(encoder, hash) {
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
        if self.drawer.node_cache.is_none() {
            return Ok(raw);
        }
        let mut placed = Vec::with_capacity(raw.len());
        for (placement, source) in raw {
            let mask = self.drawer.rasterize_mask(&placement.masks, canvas)?;
            placed.push(PlacedLayer {
                placement,
                source,
                mask,
            });
        }
        let resolved = self.drawer.resolve(&placed)?;

        let target = self.drawer.compositor.pool().take(
            self.drawer.device,
            "render-graph prefix",
            canvas,
            self.drawer.format,
            self.target_usage(),
        );
        match background {
            Some(bg) => {
                self.drawer
                    .composite_over_background(encoder, target.texture(), bg, &resolved)?;
            }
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
        let scene = self.scene_for_comp(comp_id)?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if let Some(cached) = self.lookup_cached(encoder, hash) {
            return Ok(vec![(
                full_canvas_placement(size, 0),
                Source::Drawn(Rc::new(cached)),
            )]);
        }

        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
        let below_raw = self.eval_raw(encoder, input)?;
        if below_raw.is_empty() {
            return Ok(Vec::new());
        }
        let below_pic = self
            .drawer
            .flush_layers_to_picture(encoder, &below_raw, size)?;
        let draws = ensure_draws(
            &mut self.draws_cache,
            &scene,
            comp_id,
            frame,
            self.omit_guide_layers,
        );
        let adj: &AdjustmentLayer = draws
            .get(draw_index)
            .and_then(|d| match d {
                Draw::Adjustment(a) => Some(*a),
                _ => None,
            })
            .ok_or_else(|| format!("missing adjustment `{adjustment_id}` at draw {draw_index}"))?;
        let effects = scene.timeline.adjustment_effects(adj, frame);
        let result = self.drawer.run_effect_chain_with_passes(
            encoder,
            &scene,
            &adj.id,
            &below_pic,
            &effects,
            (frame, self.omit_guide_layers),
            self.passes,
        )?;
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
        matte: Option<RenderNodeId>,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        let scene = self.scene_for_comp(comp_id)?;
        let layer: &'a Layer = {
            let draws = ensure_draws(
                &mut self.draws_cache,
                &scene,
                comp_id,
                frame,
                self.omit_guide_layers,
            );
            draws
                .get(draw_index)
                .and_then(|d| match d {
                    Draw::Layer(l) => Some(*l),
                    _ => None,
                })
                .ok_or_else(|| format!("missing layer at draw {draw_index}"))?
        };
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);

        if cacheable && let Some(cached) = self.lookup_cached(encoder, hash) {
            if has_effects {
                let mut after = canvas_placement(&scene, layer, frame).map_err(|e| e.0)?;
                if self.drawer.effects.is_some_and(|kit| kit.masks_before) {
                    after.masks = Default::default();
                }
                after.blend_mode = layer.blend_mode;
                let source = if any_enabled(&layer.layer_styles) {
                    let opacity = layer_opacity(&scene, layer, frame);
                    let styled = self
                        .drawer
                        .defer_styles(encoder, &scene, layer, &cached, opacity, frame)?;
                    Source::Styled(Rc::new(styled))
                } else {
                    Source::Drawn(Rc::new(cached))
                };
                return Ok(vec![(after, source)]);
            }
            return Ok(vec![(
                full_canvas_placement(size, layer.blend_mode),
                Source::Drawn(Rc::new(cached)),
            )]);
        }

        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
        let raw = self.draw_raw(encoder, &scene, layer, frame, subcomp_root)?;
        let matte_layers = match (matte, layer.track_matte.as_ref()) {
            (Some(matte_id), Some(_)) if !raw.is_empty() => Some(self.eval_raw(encoder, matte_id)?),
            _ => None,
        };
        let matte_input = match (&matte_layers, layer.track_matte.as_ref().map(|m| m.mode)) {
            (Some(layers), Some(mode)) => {
                let pic = match layers.first() {
                    Some((_, source)) => Some(self.drawer.resolve_picture(source)?),
                    None => None,
                };
                MatteInput::Resolved(pic, mode)
            }
            _ => MatteInput::None,
        };
        let drawer = self.drawer;
        let should_cache = has_effects && cacheable && drawer.node_cache.is_some();
        let mut cache_hook = |enc: &mut wgpu::CommandEncoder, pic: &Picture| {
            store_cached_node(drawer, enc, hash, pic, size);
        };
        let finished = drawer.finish_layer_with_passes(
            encoder,
            &scene,
            layer,
            raw,
            matte_input,
            LayerFinishOptions {
                frame,
                omit_guide_layers: self.omit_guide_layers,
                strip_masks_and_blend: false,
            },
            should_cache
                .then_some(&mut cache_hook as &mut dyn FnMut(&mut wgpu::CommandEncoder, &Picture)),
            self.passes,
        )?;
        if !has_effects && cacheable && drawer.node_cache.is_some() && !finished.is_empty() {
            let mut pre_blend = finished;
            for (placement, _) in &mut pre_blend {
                placement.blend_mode = 0;
            }
            let pic = self.place_cacheable_on_canvas(encoder, &pre_blend, size)?;
            self.store_cached(encoder, hash, &pic, size);
            return Ok(vec![(
                full_canvas_placement(size, layer.blend_mode),
                Source::Drawn(pic),
            )]);
        }
        Ok(finished)
    }

    fn render_placed_to_target(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        label: &str,
        size: (u32, u32),
        placed: &[PlacedLayer],
    ) -> Result<Picture, String> {
        let refs = self.drawer.resolve(placed)?;
        let target = self.drawer.compositor.pool().take(
            self.drawer.device,
            label,
            size,
            self.drawer.format,
            self.target_usage(),
        );
        self.drawer.compositor.encode_picture_layers(
            self.drawer.device,
            encoder,
            target.texture(),
            &refs,
        );
        Ok(Picture::from_pooled(target))
    }

    fn place_cacheable_on_canvas(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        raw: &[(LayerPlacement, Source)],
        size: (u32, u32),
    ) -> Result<Rc<Picture>, String> {
        if let [drawn] = raw
            && let Some(picture) = self.drawer.covering_picture((&drawn.0, &drawn.1), size)
            && picture.texture().is_some_and(|t| {
                t.usage().contains(wgpu::TextureUsages::COPY_SRC)
                    && t.format() == self.drawer.format
            })
        {
            return Ok(Rc::new(picture));
        }
        let mut placed = Vec::with_capacity(raw.len());
        for (placement, source) in raw {
            let mask = self.drawer.rasterize_mask(&placement.masks, size)?;
            placed.push(PlacedLayer {
                placement: placement.clone(),
                source: source.clone(),
                mask,
            });
        }
        let pic = self.render_placed_to_target(encoder, "render-graph layer", size, &placed)?;
        Ok(Rc::new(pic))
    }

    /// What `layer` draws on `scene` at `frame` before its track matte, effects and styles: its nested composition's
    /// node (`subcomp_root`) drawn or read from the cache, or the layer drawn.
    pub(super) fn draw_raw(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene<'a>,
        layer: &'a Layer,
        frame: i64,
        subcomp_root: Option<RenderNodeId>,
    ) -> Result<Vec<(LayerPlacement, Source)>, String> {
        let mut raw = Vec::new();
        if let (Content::Composition { id: sub_comp, .. }, Some(sub_id)) =
            (&layer.content, subcomp_root)
        {
            if let Some((inner, local)) = scene.inside(self.drawer.project, layer, frame) {
                let inner_size = (inner.canvas.0 as u32, inner.canvas.1 as u32);
                let place_ok = layer.pin.is_some()
                    || (self.drawer.place)(scene, layer, inner_size, frame)
                        .map_err(|e| e.0)?
                        .is_some();
                if place_ok {
                    let sub_hash = self
                        .graph
                        .node(sub_id)
                        .map_or(ContentHash::ZERO, |n| n.hash);
                    let pic = if let Some(cached_sub) = self.lookup_cached(encoder, sub_hash) {
                        cached_sub
                    } else if crate::render_graph::scene3d::scene_needs_3d(
                        self.drawer.project,
                        &inner,
                        local,
                        self.omit_guide_layers,
                    ) {
                        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
                        let children = crate::render_graph::scene3d::execute_nested_scene_3d(
                            self.drawer,
                            encoder,
                            &inner,
                            local,
                            inner_size,
                            self.omit_guide_layers,
                            self.passes,
                        )?;
                        if self.drawer.node_cache.is_none()
                            && let Some(direct) =
                                FrameDrawer::covering_placed(&children, inner_size)
                        {
                            direct
                        } else {
                            let sub_pic = self.render_placed_to_target(
                                encoder,
                                "sub-composition-3d",
                                inner_size,
                                &children,
                            )?;
                            self.store_cached(encoder, sub_hash, &sub_pic, inner_size);
                            sub_pic
                        }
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
                        if *canvas != inner_size {
                            return Err(format!(
                                "the composition `{sub_comp}` was compiled at {canvas:?} but is drawn at \
                                 {inner_size:?}"
                            ));
                        }
                        self.nested.enter(sub_comp, inner, *canvas);
                        let mut children_raw = Vec::new();
                        let mut evaluated = Ok(());
                        for &inp in inputs {
                            match self.eval_raw(encoder, inp) {
                                Ok(raw) => children_raw.extend(raw),
                                Err(e) => {
                                    evaluated = Err(e);
                                    break;
                                }
                            }
                        }
                        self.nested.leave();
                        evaluated?;
                        let mut placed = Vec::with_capacity(children_raw.len());
                        for (placement, source) in children_raw {
                            let mask = self.drawer.rasterize_mask(&placement.masks, *canvas)?;
                            placed.push(PlacedLayer {
                                placement,
                                source,
                                mask,
                            });
                        }
                        if self.drawer.node_cache.is_none()
                            && let Some(direct) = FrameDrawer::covering_placed(&placed, inner_size)
                            && direct.format() == self.drawer.format
                        {
                            direct
                        } else {
                            let sub_pic = self.render_placed_to_target(
                                encoder,
                                "sub-composition",
                                inner_size,
                                &placed,
                            )?;
                            self.store_cached(encoder, sub_hash, &sub_pic, inner_size);
                            sub_pic
                        }
                    };
                    self.drawer.finish_media_layer(
                        encoder,
                        scene,
                        layer,
                        inner_size,
                        Source::Drawn(Rc::new(pic)),
                        frame,
                        &mut raw,
                    )?;
                }
            }
        } else {
            self.drawer.draw_layer_with_passes(
                encoder,
                scene,
                layer,
                frame,
                self.omit_guide_layers,
                &mut raw,
                self.passes,
            )?;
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
        let scene = self.scene_for_comp(comp_id)?;
        let omit_guide_layers = self.omit_guide_layers;
        let draws = ensure_draws(
            &mut self.draws_cache,
            &scene,
            comp_id,
            frame,
            omit_guide_layers,
        );
        let t_draw: &TransitionDraw<'_> = draws
            .get(draw_index)
            .and_then(|d| match d {
                Draw::Transition(t) => Some(t.as_ref()),
                _ => None,
            })
            .ok_or_else(|| format!("missing transition at draw {draw_index}"))?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if let Some(cached) = lookup_cached_node(self.drawer, encoder, self.diag, hash) {
            let placement = editor_core::compose::transition_placement(&scene, t_draw, frame)
                .map_err(|e| e.0)?;
            return Ok(vec![(placement, Source::Drawn(Rc::new(cached)))]);
        }
        self.diag.rendered_nodes = self.diag.rendered_nodes.saturating_add(1);
        let item = self
            .drawer
            .transition(encoder, &scene, t_draw, frame, omit_guide_layers)?;
        if let Source::Drawn(pic) = &item.1 {
            store_cached_node(self.drawer, encoder, hash, pic, size);
        }
        Ok(vec![item])
    }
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
