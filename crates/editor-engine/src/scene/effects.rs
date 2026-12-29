use super::kits::EffectKit;
use super::{FrameDrawer, Source};
use crate::render_graph::PersistentScenePasses;
use editor_core::compose::{Scene, canvas_placement};
use editor_core::effects::{DataTextureKind, Effect, Pass, layer_ref};
use editor_core::project::Layer;
use editor_gpu::compositing::{CompositeSource, LayerPlacement, Picture};
use editor_gpu::effect_chain::{ChainDataTexture, ChainPass, DataBinding};
use std::rc::Rc;

impl<'a, 'k> FrameDrawer<'a, 'k> {
    /// A layer's effects at `frame`, keyframed and with their expressions applied.
    pub(crate) fn layer_effects(&self, scene: &Scene, layer: &Layer, frame: i64) -> Vec<Effect> {
        let mut effects = match self.effects {
            Some(kit) => (kit.effects_for)(scene.timeline, layer, frame),
            None => scene.timeline.effects_for(layer, frame),
        };
        editor_core::compose::express_effects(scene, layer, &mut effects, frame);
        effects
    }

    fn plan_effect_passes(
        scene: &Scene,
        kit: &EffectKit<'_>,
        effects: &[Effect],
        frame: i64,
        owner_id: &str,
    ) -> Result<Vec<Pass>, String> {
        let time = scene.frame_time(frame) / scene.fps;
        let missing = || format!("the layer `{owner_id}` has an effect v2 does not draw yet");
        if scene.unscaled() {
            return (kit.plan)(effects, scene.canvas.0, scene.canvas.1, time).ok_or_else(missing);
        }
        let scale = scene.scale().2;
        let mut out = Vec::new();
        let mut i = 0;
        while i < effects.len() {
            if editor_core::effects::uses_canvas_texels(&effects[i].kind) {
                let scaled = editor_core::effects::scale_texel_effect(&effects[i], scale);
                out.extend(
                    (kit.plan)(&[scaled], scene.canvas.0, scene.canvas.1, time)
                        .ok_or_else(missing)?,
                );
                i += 1;
            } else {
                let start = i;
                while i < effects.len()
                    && !editor_core::effects::uses_canvas_texels(&effects[i].kind)
                {
                    i += 1;
                }
                out.extend(
                    (kit.plan)(&effects[start..i], scene.logical.0, scene.logical.1, time)
                        .ok_or_else(missing)?,
                );
            }
        }
        Ok(out)
    }

    /// Runs `effects` (`owner_id`'s, on `scene` at `frame`) over the canvas-size `input`. A cross-layer effect's pass
    /// reads its source layer as [`FrameDrawer::layer_input`] draws it, and is skipped when that reads nothing.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_effect_chain_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        owner_id: &str,
        input: &Picture,
        effects: &[Effect],
        (frame, omit_guide_layers): (i64, bool),
        passes: Option<&PersistentScenePasses>,
    ) -> Result<Picture, String> {
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if size.0 < 2 || size.1 < 2 {
            return Err("effects on a canvas under two pixels, which v2 does not draw yet".into());
        }
        let has_special = effects.iter().any(|e| {
            crate::render_graph::warp::is_warp_effect_kind(&e.kind)
                || crate::render_graph::plugins::is_ofx_effect_kind(&e.kind)
                || crate::render_graph::plugins::is_wasm_effect_kind(&e.kind)
        });
        if !has_special {
            return self.run_builtin_effect_chain(
                encoder,
                scene,
                owner_id,
                input,
                effects,
                size,
                (frame, omit_guide_layers),
            );
        }

        let mut current: Option<Picture> = None;
        let mut idx = 0usize;
        let time_sec = scene.frame_time(frame) / scene.fps.max(1.0);
        while idx < effects.len() {
            let eff = &effects[idx];
            if crate::render_graph::warp::is_warp_effect_kind(&eff.kind) {
                let mut ops = Vec::new();
                while idx < effects.len()
                    && crate::render_graph::warp::is_warp_effect_kind(&effects[idx].kind)
                {
                    if let Some(op) =
                        crate::render_graph::warp::parse_warp_op_from_effect(&effects[idx], size)?
                    {
                        ops.push(op);
                    }
                    idx += 1;
                }
                if !ops.is_empty() {
                    let queue = self
                        .queue
                        .or_else(|| self.video.and_then(|v| v.queue))
                        .or_else(|| self.text.map(|t| t.queue))
                        .ok_or("a warp effect, with no GPU queue available")?;
                    let src = current.as_ref().unwrap_or(input);
                    let warped = if let Some(p) = passes {
                        p.with_warp(self.device, |warp_pass| {
                            warp_pass.execute_stack(self.device, queue, encoder, src, size, &ops)
                        })?
                    } else {
                        let warp_pass = crate::render_graph::WarpPass::new(
                            self.device,
                            self.format,
                            self.compositor.working(),
                            self.compositor.pool().clone(),
                        );
                        warp_pass.execute_stack(self.device, queue, encoder, src, size, &ops)?
                    };
                    if let Some(tex) = warped {
                        current = Some(Picture::from_pooled(tex));
                    }
                }
            } else if crate::render_graph::plugins::is_ofx_effect_kind(&eff.kind) {
                let strict_export = omit_guide_layers;
                let queue = self
                    .queue
                    .or_else(|| self.video.and_then(|v| v.queue))
                    .or_else(|| self.text.map(|t| t.queue))
                    .ok_or("an OpenFX effect, with no GPU queue available")?;
                let spec = crate::render_graph::plugins::build_ofx_spec_from_effect(
                    owner_id, eff, time_sec, size,
                );
                if !spec.bypassed {
                    let src = current.as_ref().unwrap_or(input);
                    let floats_len = (size.0.max(1) as usize)
                        .saturating_mul(size.1.max(1) as usize)
                        .saturating_mul(4);
                    let next_pic = self.compositor.staging_pool().with_cpu_f32_pair(
                        floats_len,
                        |in_rgba, out_rgba| -> Result<Option<Picture>, String> {
                            self.readback_picture_rgba_f32_into(encoder, queue, src, size, in_rgba)?;
                            out_rgba.fill(0.0);
                            let apply_res = if let Some(p) = passes {
                                p.with_ofx(|pool| {
                                    if strict_export {
                                        pool.apply_effect_rgba_f32_strict(&spec, in_rgba, out_rgba)
                                    } else {
                                        pool.apply_effect_rgba_f32(&spec, in_rgba, out_rgba)
                                    }
                                })
                            } else {
                                let shared = crate::render_graph::shared_ofx_plugin_pool();
                                let mut pool = shared.lock().unwrap_or_else(|e| e.into_inner());
                                if strict_export {
                                    pool.apply_effect_rgba_f32_strict(&spec, in_rgba, out_rgba)
                                } else {
                                    pool.apply_effect_rgba_f32(&spec, in_rgba, out_rgba)
                                }
                            };
                            match apply_res {
                                Ok(crate::render_graph::PluginOfxRenderOutcome::Rendered) => Ok(
                                    Some(self.upload_picture_rgba_f32(encoder, queue, out_rgba, size)?),
                                ),
                                Ok(crate::render_graph::PluginOfxRenderOutcome::Bypassed) => {
                                    Ok(None)
                                }
                                Ok(
                                    crate::render_graph::PluginOfxRenderOutcome::CrashedAndBypassed,
                                ) => {
                                    if strict_export {
                                        Err(format!(
                                            "strict export: OFX plugin `{}` (`{}`) crashed on layer `{owner_id}` at frame {frame}",
                                            spec.plugin_name, spec.plugin_id
                                        ))
                                    } else {
                                        Ok(None)
                                    }
                                }
                                Err(e) => Err(format!(
                                    "OFX plugin `{}` (`{}`) on layer `{owner_id}` at frame {frame} failed: {e}",
                                    spec.plugin_name, spec.plugin_id
                                )),
                            }
                        },
                    )?;
                    if let Some(pic) = next_pic {
                        current = Some(pic);
                    }
                }
                idx += 1;
            } else if crate::render_graph::plugins::is_wasm_effect_kind(&eff.kind) {
                let strict_export = omit_guide_layers;
                let queue = self
                    .queue
                    .or_else(|| self.video.and_then(|v| v.queue))
                    .or_else(|| self.text.map(|t| t.queue))
                    .ok_or("a WASM plugin effect, with no GPU queue available")?;
                let spec = crate::render_graph::plugins::build_wasm_spec_from_effect(
                    owner_id, eff, time_sec, size,
                );
                if !spec.bypassed {
                    let src = current.as_ref().unwrap_or(input);
                    let wasm_path = match eff.params.get("wasmPath") {
                        Some(editor_core::effects::Param::Text(p)) if !p.is_empty() => {
                            Some(p.clone())
                        }
                        _ => None,
                    };
                    let floats_len = (size.0.max(1) as usize)
                        .saturating_mul(size.1.max(1) as usize)
                        .saturating_mul(4);
                    let next_pic = self.compositor.staging_pool().with_cpu_f32_pair(
                        floats_len,
                        |in_rgba, out_rgba| -> Result<Option<Picture>, String> {
                            self.readback_picture_rgba_f32_into(encoder, queue, src, size, in_rgba)?;
                            out_rgba.fill(0.0);
                            let mut run_wasm = |pool: &mut crate::render_graph::WasmPluginPool|
                             -> Result<bool, String> {
                                if let Some(path) = wasm_path.as_deref()
                                    && !pool
                                        .list_plugins()
                                        .iter()
                                        .any(|d| d.manifest.id == spec.plugin_id)
                                {
                                    match std::fs::read(path) {
                                        Ok(bytes) => {
                                            if let Err(err) = pool.register_wasm_bytes(&bytes, false)
                                                && strict_export
                                            {
                                                return Err(format!(
                                                    "strict export: failed to load WASM plugin `{}` from `{path}` on layer `{owner_id}` at frame {frame}: {err}",
                                                    spec.plugin_id
                                                ));
                                            }
                                        }
                                        Err(err) if strict_export => {
                                            return Err(format!(
                                                "strict export: failed to read WASM plugin `{}` at `{path}` on layer `{owner_id}` at frame {frame}: {err}",
                                                spec.plugin_id
                                            ));
                                        }
                                        Err(_) => {}
                                    }
                                }
                                let outcome = if strict_export {
                                    pool.apply_rgba_f32_strict(&spec, in_rgba, out_rgba)
                                } else {
                                    pool.apply_rgba_f32(&spec, in_rgba, out_rgba)
                                }
                                .map_err(|e| {
                                    format!(
                                        "WASM plugin `{}` on layer `{owner_id}` at frame {frame} failed: {e}",
                                        spec.plugin_id
                                    )
                                })?;
                                match outcome {
                                    editor_plugins::WasmRenderOutcome::Rendered { .. } => Ok(true),
                                    editor_plugins::WasmRenderOutcome::Bypassed => Ok(false),
                                    editor_plugins::WasmRenderOutcome::TrappedAndBypassed {
                                        reason,
                                    } => {
                                        if strict_export {
                                            Err(format!(
                                                "strict export: WASM plugin `{}` trapped on layer `{owner_id}` at frame {frame}: {reason}",
                                                spec.plugin_id
                                            ))
                                        } else {
                                            Ok(false)
                                        }
                                    }
                                }
                            };
                            let rendered = if let Some(p) = passes {
                                p.with_wasm(run_wasm)?
                            } else {
                                let shared = crate::render_graph::shared_wasm_plugin_pool();
                                let mut guard = shared.lock().unwrap_or_else(|e| e.into_inner());
                                if guard.is_none() {
                                    let pool = crate::render_graph::WasmPluginPool::with_default_limits()
                                        .map_err(|e| format!("WasmPluginPool init failed: {e}"))?;
                                    *guard = Some(pool);
                                }
                                let Some(pool) = guard.as_mut() else {
                                    return Err("WasmPluginPool unavailable".into());
                                };
                                run_wasm(pool)?
                            };
                            if rendered {
                                Ok(Some(
                                    self.upload_picture_rgba_f32(encoder, queue, out_rgba, size)?,
                                ))
                            } else {
                                Ok(None)
                            }
                        },
                    )?;
                    if let Some(pic) = next_pic {
                        current = Some(pic);
                    }
                }
                idx += 1;
            } else {
                let start = idx;
                while idx < effects.len()
                    && !crate::render_graph::warp::is_warp_effect_kind(&effects[idx].kind)
                    && !crate::render_graph::plugins::is_ofx_effect_kind(&effects[idx].kind)
                    && !crate::render_graph::plugins::is_wasm_effect_kind(&effects[idx].kind)
                {
                    idx += 1;
                }
                let src = current.as_ref().unwrap_or(input);
                let out_pic = self.run_builtin_effect_chain(
                    encoder,
                    scene,
                    owner_id,
                    src,
                    &effects[start..idx],
                    size,
                    (frame, omit_guide_layers),
                )?;
                current = Some(out_pic);
            }
        }
        if let Some(pic) = current {
            Ok(pic)
        } else {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            let copy = self.compositor.pool().take(
                self.device,
                "effect bypass copy",
                size,
                self.format,
                usage,
            );
            let placement = LayerPlacement {
                to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                media: [0.0, 0.0, size.0 as f32, size.1 as f32],
                viewport: [0.0, 0.0, size.0 as f32, size.1 as f32],
                opacity: 1.0,
                blend_mode: 0,
                rounded: None,
                mip_level: 0,
                feather: [0.0; 4],
                masks: Default::default(),
            };
            self.compositor.encode_placed(
                self.device,
                encoder,
                copy.texture(),
                (&placement, CompositeSource::Picture(input), None),
            );
            Ok(Picture::from_pooled(copy))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_builtin_effect_chain(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        owner_id: &str,
        input: &Picture,
        effects: &[Effect],
        size: (u32, u32),
        (frame, omit_guide_layers): (i64, bool),
    ) -> Result<Picture, String> {
        let kit = self
            .effects
            .ok_or("a layer with effects, with no effect shaders loaded")?;
        let passes = Self::plan_effect_passes(scene, kit, effects, frame, owner_id)?;
        let sources =
            self.layer_inputs(encoder, scene, owner_id, &passes, frame, omit_guide_layers)?;
        let chain: Vec<ChainPass<'_>> = passes
            .iter()
            .zip(&sources)
            .filter_map(|(p, source)| {
                Some(match p {
                    Pass::Single { kind, uniforms } => ChainPass::Single { kind, uniforms },
                    Pass::Batch { uniforms } => ChainPass::Batch { uniforms },
                    Pass::Data {
                        kind,
                        uniforms,
                        data,
                    } => ChainPass::Data {
                        kind,
                        uniforms,
                        data: ChainDataTexture {
                            dimension: match data.kind {
                                DataTextureKind::Tex2dRgba16F => DataBinding::D2,
                                DataTextureKind::Tex3dRgba16F => DataBinding::D3,
                            },
                            key: &data.key,
                            width: data.width,
                            height: data.height,
                            depth: data.depth,
                            rgba16f: &data.rgba16f,
                        },
                    },
                    Pass::Compute { kind, uniforms } => ChainPass::Compute { kind, uniforms },
                    Pass::Layer { kind, uniforms, .. } => ChainPass::Layer {
                        kind,
                        uniforms,
                        layer: source.as_deref()?,
                    },
                })
            })
            .collect();
        kit.chain.paint(self.device, encoder, input, size, &chain)
    }

    /// `drawn` (what `layer` drew last) baked at full canvas size with its placement, masks included, but no blend
    /// mode; returns the placement that draws the baked picture back where it belongs. `one_pass` bakes it with
    /// [`editor_gpu::compositing::Compositor::encode_placed`]; layers with no layer style and no cross-layer effect
    /// keep the accumulated bake, so they draw exactly as they did before those existed.
    pub(crate) fn on_effect_canvas(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        (placement, source): (LayerPlacement, Source),
        (frame, one_pass): (i64, bool),
    ) -> Result<(LayerPlacement, Picture), String> {
        self.on_effect_canvas_with_usage(
            encoder,
            scene,
            layer,
            (placement, source),
            (frame, one_pass, false),
        )
    }

    fn on_effect_canvas_with_usage(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        (placement, source): (LayerPlacement, Source),
        (frame, one_pass, need_copy_src): (i64, bool, bool),
    ) -> Result<(LayerPlacement, Picture), String> {
        let kit = self
            .effects
            .ok_or("a layer with effects, with no effect shaders loaded")?;
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if size.0 < 2 || size.1 < 2 {
            return Err("effects on a canvas under two pixels, which v2 does not draw yet".into());
        }
        let resolved = self.resolve_source(&source)?;
        let mut before = placement;
        before.blend_mode = 0;
        if !kit.masks_before {
            before.masks = Default::default();
        }
        let after = |scene: &Scene| -> Result<LayerPlacement, String> {
            let mut after = canvas_placement(scene, layer, frame).map_err(|e| e.0)?;
            if kit.masks_before {
                after.masks = Default::default();
            }
            after.blend_mode = layer.blend_mode;
            Ok(after)
        };
        if (one_pass || need_copy_src)
            && let Some(picture) = self.covering_picture((&before, &source), size)
            && (!need_copy_src
                || (picture.format() == self.format
                    && picture
                        .level(0)
                        .texture()
                        .usage()
                        .contains(wgpu::TextureUsages::COPY_SRC)))
        {
            return Ok((after(scene)?, picture));
        }
        let mut usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        if need_copy_src {
            usage |= wgpu::TextureUsages::COPY_SRC;
        }
        let canvas =
            self.compositor
                .pool()
                .take(self.device, "effect canvas", size, self.format, usage);
        let before_mask = self.rasterize_mask(&before.masks, size)?;
        if one_pass {
            self.compositor.encode_placed(
                self.device,
                encoder,
                canvas.texture(),
                (&before, resolved, before_mask.as_deref()),
            );
        } else {
            self.compositor.encode_picture_layers(
                self.device,
                encoder,
                canvas.texture(),
                &[(before, resolved, before_mask.as_deref())],
            );
        }
        Ok((after(scene)?, Picture::from_pooled(canvas)))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn effected_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        drawn: (LayerPlacement, Source),
        effects: &[Effect],
        (frame, omit_guide_layers): (i64, bool),
        passes: Option<&PersistentScenePasses>,
    ) -> Result<(LayerPlacement, Source), String> {
        let one_pass = effects.iter().any(|e| layer_ref(e).is_some());
        let has_cpu_plugin = effects.iter().any(|e| {
            crate::render_graph::plugins::is_ofx_effect_kind(&e.kind)
                || crate::render_graph::plugins::is_wasm_effect_kind(&e.kind)
        });
        let (after, canvas_pic) = self.on_effect_canvas_with_usage(
            encoder,
            scene,
            layer,
            drawn,
            (frame, one_pass, has_cpu_plugin),
        )?;
        let result = self.run_effect_chain_with_passes(
            encoder,
            scene,
            &layer.id,
            &canvas_pic,
            effects,
            (frame, omit_guide_layers),
            passes,
        )?;
        Ok((after, Source::Drawn(Rc::new(result))))
    }

    fn readback_picture_rgba_f32_into(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        picture: &Picture,
        size: (u32, u32),
        out: &mut [f32],
    ) -> Result<(), String> {
        let (w, h) = (size.0.max(1), size.1.max(1));
        let view_tex = picture.level(0).texture();
        let can_copy_directly = view_tex.width() == w
            && view_tex.height() == h
            && view_tex.format() == self.format
            && view_tex.usage().contains(wgpu::TextureUsages::COPY_SRC);
        let blit_guard = (!can_copy_directly).then(|| {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC;
            let blit = self.compositor.pool().take(
                self.device,
                "plugin readback src",
                (w, h),
                self.format,
                usage,
            );
            let placement = LayerPlacement {
                to_layer: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                media: [0.0, 0.0, w as f32, h as f32],
                viewport: [0.0, 0.0, w as f32, h as f32],
                opacity: 1.0,
                blend_mode: 0,
                rounded: None,
                mip_level: 0,
                feather: [0.0; 4],
                masks: Default::default(),
            };
            self.compositor.encode_placed(
                self.device,
                encoder,
                blit.texture(),
                (&placement, CompositeSource::Picture(picture), None),
            );
            blit
        });
        let src_tex = blit_guard.as_ref().map_or(view_tex, |b| b.texture());
        let bpp = plugin_format_bpp(self.format)?;
        let row_bytes = (w * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let total_bytes = u64::from(row_bytes) * u64::from(h);

        let pool = self.compositor.staging_pool();
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row_bytes),
            rows_per_image: Some(h),
        };
        pool.try_with_readback_buffer(self.device, total_bytes, |staging| {
            let info = wgpu::TexelCopyBufferInfo {
                buffer: staging,
                layout,
            };
            encoder.copy_texture_to_buffer(src_tex.as_image_copy(), info, src_tex.size());
            flush_plugin_encoder(self.device, queue, encoder, "post-plugin encoder");

            let slice = staging.slice(..total_bytes);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            let mut unmap_guard = ReadbackUnmapGuard(staging, true);
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            match rx.recv() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    unmap_guard.1 = false;
                    return Err(format!("plugin readback map failed: {e}"));
                }
                Err(_) => return Err("plugin readback map channel closed".to_string()),
            }
            let mapped = slice
                .get_mapped_range()
                .map_err(|e| format!("plugin readback mapped range failed: {e}"))?;
            unpack_rows_to_rgba_f32(
                self.format,
                &mapped,
                out,
                w as usize,
                h as usize,
                row_bytes as usize,
            );
            drop(mapped);
            unmap_guard.1 = false;
            staging.unmap();
            Ok(())
        })
    }

    fn upload_picture_rgba_f32(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        rgba: &[f32],
        size: (u32, u32),
    ) -> Result<Picture, String> {
        let (w, h) = (size.0.max(1), size.1.max(1));
        let bpp = plugin_format_bpp(self.format)?;
        let row_bytes = (w * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let total_bytes = (row_bytes as usize) * (h as usize);
        let usage = wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC;
        let tex = self.compositor.pool().take(
            self.device,
            "plugin output picture",
            (w, h),
            self.format,
            usage,
        );
        let pool = self.compositor.staging_pool();
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row_bytes),
            rows_per_image: Some(h),
        };
        pool.try_with_upload_buffer(self.device, total_bytes as u64, |staging| {
            pool.with_upload_raw(total_bytes, |raw| {
                pack_rgba_f32_to_rows(
                    self.format,
                    rgba,
                    raw,
                    w as usize,
                    h as usize,
                    row_bytes as usize,
                );
                queue.write_buffer(staging, 0, raw);
            });
            let info = wgpu::TexelCopyBufferInfo {
                buffer: staging,
                layout,
            };
            encoder.copy_buffer_to_texture(
                info,
                tex.texture().as_image_copy(),
                tex.texture().size(),
            );
            flush_plugin_encoder(self.device, queue, encoder, "post-plugin upload encoder");
            Ok::<(), String>(())
        })?;
        Ok(Picture::from_pooled(tex))
    }
}

fn flush_plugin_encoder(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
) {
    let next =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
    queue.submit([std::mem::replace(encoder, next).finish()]);
}

struct ReadbackUnmapGuard<'a>(&'a wgpu::Buffer, bool);

impl Drop for ReadbackUnmapGuard<'_> {
    fn drop(&mut self) {
        if self.1 {
            self.0.unmap();
        }
    }
}

fn plugin_format_bpp(format: wgpu::TextureFormat) -> Result<u32, String> {
    match format {
        wgpu::TextureFormat::Rgba32Float => Ok(16),
        wgpu::TextureFormat::Rgba16Float => Ok(8),
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm => Ok(4),
        other => Err(format!("unsupported plugin staging format {other:?}")),
    }
}

fn parallel_row_threads(w: usize, h: usize) -> usize {
    if w.saturating_mul(h) < 262_144 || h < 8 {
        return 1;
    }
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 8)
        .min(h)
}

fn unpack_row_chunk(
    format: wgpu::TextureFormat,
    src_bytes: &[u8],
    dst_floats: &mut [f32],
    w: usize,
    row_bytes: usize,
) {
    let dst_row_len = w * 4;
    let rows = dst_floats.len() / dst_row_len;
    for y in 0..rows {
        let row = &src_bytes[y * row_bytes..];
        let dst_row = &mut dst_floats[y * dst_row_len..(y + 1) * dst_row_len];
        match format {
            wgpu::TextureFormat::Rgba32Float => {
                for (dst, &chunk) in dst_row.iter_mut().zip(row.as_chunks::<4>().0) {
                    *dst = f32::from_le_bytes(chunk);
                }
            }
            wgpu::TextureFormat::Rgba16Float => {
                for (dst, &chunk) in dst_row.iter_mut().zip(row.as_chunks::<2>().0) {
                    *dst = exr::prelude::f16::from_bits(u16::from_le_bytes(chunk)).to_f32();
                }
            }
            wgpu::TextureFormat::Rgba8Unorm => {
                let inv = 1.0_f32 / 255.0;
                for (dst, &byte) in dst_row.iter_mut().zip(row.iter()) {
                    *dst = f32::from(byte) * inv;
                }
            }
            wgpu::TextureFormat::Bgra8Unorm => {
                let inv = 1.0_f32 / 255.0;
                for (dst, &chunk) in dst_row
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(row.as_chunks::<4>().0)
                {
                    dst[0] = f32::from(chunk[2]) * inv;
                    dst[1] = f32::from(chunk[1]) * inv;
                    dst[2] = f32::from(chunk[0]) * inv;
                    dst[3] = f32::from(chunk[3]) * inv;
                }
            }
            _ => {}
        }
    }
}

fn run_parallel_row_chunks<S: Sync, D: Send>(
    src: &[S],
    dst: &mut [D],
    src_row_len: usize,
    dst_row_len: usize,
    w: usize,
    h: usize,
    f: impl Fn(&[S], &mut [D]) + Sync,
) {
    let threads = parallel_row_threads(w, h);
    if threads <= 1 {
        f(src, dst);
        return;
    }
    let rows_per_chunk = h.div_ceil(threads);
    std::thread::scope(|scope| {
        let mut src_rest = src;
        let mut dst_rest = dst;
        let mut rem_rows = h;
        while rem_rows > 0 {
            let take = rem_rows.min(rows_per_chunk);
            let (s_head, s_tail) = src_rest.split_at(take * src_row_len);
            let (d_head, d_tail) = dst_rest.split_at_mut(take * dst_row_len);
            src_rest = s_tail;
            dst_rest = d_tail;
            rem_rows -= take;
            let f_ref = &f;
            scope.spawn(move || f_ref(s_head, d_head));
        }
    });
}

fn unpack_rows_to_rgba_f32(
    format: wgpu::TextureFormat,
    mapped: &[u8],
    out: &mut [f32],
    w: usize,
    h: usize,
    row_bytes: usize,
) {
    run_parallel_row_chunks(mapped, out, row_bytes, w * 4, w, h, |s, d| {
        unpack_row_chunk(format, s, d, w, row_bytes);
    });
}

fn pack_row_chunk(
    format: wgpu::TextureFormat,
    src_floats: &[f32],
    dst_bytes: &mut [u8],
    w: usize,
    row_bytes: usize,
) {
    let src_row_len = w * 4;
    let rows = src_floats.len() / src_row_len;
    for y in 0..rows {
        let src_row = &src_floats[y * src_row_len..(y + 1) * src_row_len];
        let dst_row = &mut dst_bytes[y * row_bytes..];
        match format {
            wgpu::TextureFormat::Rgba32Float => {
                for (chunk, &val) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row) {
                    *chunk = val.to_le_bytes();
                }
            }
            wgpu::TextureFormat::Rgba16Float => {
                for (chunk, &val) in dst_row.as_chunks_mut::<2>().0.iter_mut().zip(src_row) {
                    *chunk = exr::prelude::f16::from_f32(val).to_bits().to_le_bytes();
                }
            }
            wgpu::TextureFormat::Rgba8Unorm => {
                for (dst, &val) in dst_row.iter_mut().zip(src_row) {
                    *dst = (val.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
            wgpu::TextureFormat::Bgra8Unorm => {
                for (dst, src) in dst_row
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src_row.as_chunks::<4>().0)
                {
                    dst[0] = (src[2].clamp(0.0, 1.0) * 255.0).round() as u8;
                    dst[1] = (src[1].clamp(0.0, 1.0) * 255.0).round() as u8;
                    dst[2] = (src[0].clamp(0.0, 1.0) * 255.0).round() as u8;
                    dst[3] = (src[3].clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
            _ => {}
        }
    }
}

fn pack_rgba_f32_to_rows(
    format: wgpu::TextureFormat,
    rgba: &[f32],
    raw: &mut [u8],
    w: usize,
    h: usize,
    row_bytes: usize,
) {
    run_parallel_row_chunks(rgba, raw, w * 4, row_bytes, w, h, |s, d| {
        pack_row_chunk(format, s, d, w, row_bytes);
    });
}
