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
    pub(crate) fn run_effect_chain(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        owner_id: &str,
        input: &Picture,
        effects: &[Effect],
        (frame, omit_guide_layers): (i64, bool),
    ) -> Result<Picture, String> {
        self.run_effect_chain_with_passes(
            encoder,
            scene,
            owner_id,
            input,
            effects,
            (frame, omit_guide_layers),
            None,
        )
    }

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
                    let in_rgba = self.readback_picture_rgba_f32(encoder, queue, src, size)?;
                    let mut out_rgba = vec![0.0_f32; in_rgba.len()];
                    let apply_res = if let Some(p) = passes {
                        p.with_ofx(|pool| {
                            if strict_export {
                                pool.apply_effect_rgba_f32_strict(&spec, &in_rgba, &mut out_rgba)
                            } else {
                                pool.apply_effect_rgba_f32(&spec, &in_rgba, &mut out_rgba)
                            }
                        })
                    } else {
                        let shared = crate::render_graph::shared_ofx_plugin_pool();
                        let mut pool = shared.lock().unwrap_or_else(|e| e.into_inner());
                        if strict_export {
                            pool.apply_effect_rgba_f32_strict(&spec, &in_rgba, &mut out_rgba)
                        } else {
                            pool.apply_effect_rgba_f32(&spec, &in_rgba, &mut out_rgba)
                        }
                    };
                    match apply_res {
                        Ok(crate::render_graph::PluginOfxRenderOutcome::Rendered) => {
                            current = Some(self.upload_picture_rgba_f32(encoder, &out_rgba, size)?);
                        }
                        Ok(crate::render_graph::PluginOfxRenderOutcome::Bypassed) => {}
                        Ok(crate::render_graph::PluginOfxRenderOutcome::CrashedAndBypassed) => {
                            if strict_export {
                                return Err(format!(
                                    "strict export: OFX plugin `{}` (`{}`) crashed on layer `{owner_id}` at frame {frame}",
                                    spec.plugin_name, spec.plugin_id
                                ));
                            }
                        }
                        Err(e) => {
                            return Err(format!(
                                "OFX plugin `{}` (`{}`) on layer `{owner_id}` at frame {frame} failed: {e}",
                                spec.plugin_name, spec.plugin_id
                            ));
                        }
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
                    let in_rgba = self.readback_picture_rgba_f32(encoder, queue, src, size)?;
                    let mut out_rgba = vec![0.0_f32; in_rgba.len()];
                    let wasm_path = match eff.params.get("wasmPath") {
                        Some(editor_core::effects::Param::Text(p)) if !p.is_empty() => {
                            Some(p.clone())
                        }
                        _ => None,
                    };
                    let mut run_wasm =
                        |pool: &mut crate::render_graph::WasmPluginPool| -> Result<bool, String> {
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
                                pool.apply_rgba_f32_strict(&spec, &in_rgba, &mut out_rgba)
                            } else {
                                pool.apply_rgba_f32(&spec, &in_rgba, &mut out_rgba)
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
                        current = Some(self.upload_picture_rgba_f32(encoder, &out_rgba, size)?);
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
        if one_pass && let Some(picture) = self.covering_picture((&before, &source), size) {
            return Ok((after(scene)?, picture));
        }
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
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
        let (after, canvas_pic) =
            self.on_effect_canvas(encoder, scene, layer, drawn, (frame, one_pass))?;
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

    fn readback_picture_rgba_f32(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        picture: &Picture,
        size: (u32, u32),
    ) -> Result<Vec<f32>, String> {
        let (w, h) = (size.0.max(1), size.1.max(1));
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
        let bpp: u32 = match self.format {
            wgpu::TextureFormat::Rgba32Float => 16,
            wgpu::TextureFormat::Rgba16Float => 8,
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm => 4,
            other => return Err(format!("unsupported plugin readback format {other:?}")),
        };
        let row_bytes = (w * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("plugin readback staging"),
            size: u64::from(row_bytes) * u64::from(h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            blit.texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(h),
                },
            },
            blit.texture().size(),
        );
        let prev = std::mem::replace(
            encoder,
            self.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("post-plugin encoder"),
                }),
        );
        queue.submit([prev.finish()]);

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv()
            .map_err(|_| "plugin readback map channel closed".to_string())?
            .map_err(|e| format!("plugin readback map failed: {e}"))?;
        let mapped = slice
            .get_mapped_range()
            .map_err(|e| format!("plugin readback mapped range failed: {e}"))?;
        let mut out = vec![0.0_f32; (w as usize) * (h as usize) * 4];
        for y in 0..(h as usize) {
            let row = &mapped[y * (row_bytes as usize)..];
            let dst_row = &mut out[y * (w as usize) * 4..(y + 1) * (w as usize) * 4];
            match self.format {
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
                    for (dst, &byte) in dst_row.iter_mut().zip(row.iter()) {
                        *dst = f32::from(byte) / 255.0;
                    }
                }
                wgpu::TextureFormat::Bgra8Unorm => {
                    for (dst, &chunk) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(row.as_chunks::<4>().0)
                    {
                        dst[0] = f32::from(chunk[2]) / 255.0;
                        dst[1] = f32::from(chunk[1]) / 255.0;
                        dst[2] = f32::from(chunk[0]) / 255.0;
                        dst[3] = f32::from(chunk[3]) / 255.0;
                    }
                }
                _ => {}
            }
        }
        drop(mapped);
        staging.unmap();
        Ok(out)
    }

    fn upload_picture_rgba_f32(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        rgba: &[f32],
        size: (u32, u32),
    ) -> Result<Picture, String> {
        use wgpu::util::DeviceExt;
        let (w, h) = (size.0.max(1), size.1.max(1));
        let bpp: u32 = match self.format {
            wgpu::TextureFormat::Rgba32Float => 16,
            wgpu::TextureFormat::Rgba16Float => 8,
            wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm => 4,
            other => return Err(format!("unsupported plugin upload format {other:?}")),
        };
        let row_bytes = (w * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let mut raw = vec![0u8; (row_bytes as usize) * (h as usize)];
        for y in 0..(h as usize) {
            let src_row = &rgba[y * (w as usize) * 4..(y + 1) * (w as usize) * 4];
            let dst_row = &mut raw[y * (row_bytes as usize)..];
            match self.format {
                wgpu::TextureFormat::Rgba32Float => {
                    for (chunk, &val) in dst_row
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(src_row.iter())
                    {
                        *chunk = val.to_le_bytes();
                    }
                }
                wgpu::TextureFormat::Rgba16Float => {
                    for (chunk, &val) in dst_row
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(src_row.iter())
                    {
                        *chunk = exr::prelude::f16::from_f32(val).to_bits().to_le_bytes();
                    }
                }
                wgpu::TextureFormat::Rgba8Unorm => {
                    for (dst, &val) in dst_row.iter_mut().zip(src_row.iter()) {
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
        let staging = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("plugin upload staging"),
                contents: &raw,
                usage: wgpu::BufferUsages::COPY_SRC,
            });
        let tex = self.compositor.pool().take(
            self.device,
            "plugin output picture",
            (w, h),
            self.format,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
        );
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(h),
                },
            },
            tex.texture().as_image_copy(),
            tex.texture().size(),
        );
        Ok(Picture::from_pooled(tex))
    }
}
