use super::kits::{VideoKit, VideoStageRequest};
use super::look::{apply_inline_look, color_kit_hash};
use super::shadow::fetch_video_source_frame;
use super::{FrameDrawer, Source};
use crate::color_kit::{OutputTarget, Signal};
use crate::render_graph::PersistentScenePasses;
use crate::text::{Faces, face_for, paint};
use editor_core::compose::{
    Scene, pin_layer, pre_pin_layer_placement, pre_pin_shape_frame, pre_pin_text_frame,
    shape_frame, shape_frame_with_modifiers,
};
use editor_core::keyframes::interpolate;
use editor_core::project::{Content, Layer, StabilizationSettings};
use editor_core::subtitle::resolve_subtitle_text;
use editor_core::text::{Font, TextStyle};
use editor_core::time::to_rate;
use editor_core::timeline::video::source_seconds;
use editor_gpu::compositing::{LayerPlacement, Picture};
use editor_gpu::input_color::{InputColorSpace, InputTarget};
use editor_types::property::PropertyId;
use std::rc::Rc;

impl<'a, 'k> FrameDrawer<'a, 'k> {
    fn check_providers(
        &self,
        kit: &VideoKit<'_>,
        layer_id: &str,
        stabilization: Option<&StabilizationSettings>,
        input_color: Option<&str>,
    ) -> Result<(), String> {
        if kit.stages.is_none() && stabilization.is_some_and(|s| s.enabled) {
            return Err(format!(
                "clip `{layer_id}` enables stabilization, but no stabilization stage provider is registered"
            ));
        }
        let unregistered = input_color.filter(|id| {
            !id.is_empty()
                && self
                    .effects
                    .and_then(|fx| fx.chain.color_spaces().get(id))
                    .is_none()
        });
        match unregistered {
            Some(color_id) => Err(format!(
                "clip `{layer_id}` uses unregistered inputColor `{color_id}` (no matching InputColorSpace provider is registered)"
            )),
            None => Ok(()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finish_media_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        size: (u32, u32),
        source: Source,
        frame: i64,
        out: &mut Vec<(LayerPlacement, Source)>,
    ) -> Result<(), String> {
        if layer.pin.is_none() {
            if let Some(p) = (self.place)(scene, layer, size, frame).map_err(|e| e.0)? {
                out.push((p, source));
            }
            return Ok(());
        }
        let warper = self
            .pin
            .ok_or("a corner-pinned layer, with no corner pin shader loaded")?;
        let Some(pinned) = pin_layer(scene, layer, Some(size), None, frame).map_err(|e| e.0)?
        else {
            return Ok(());
        };
        let canvas = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        let warped = if pinned.needs_pre_bake {
            let Some(mut pre_p) =
                pre_pin_layer_placement(scene, layer, size, frame).map_err(|e| e.0)?
            else {
                return Ok(());
            };
            let max_dim = self.device.limits().max_texture_dimension_2d.min(8192);
            let pre_size = (
                (pinned.mesh.size[0].ceil().max(1.0) as u32).min(max_dim),
                (pinned.mesh.size[1].ceil().max(1.0) as u32).min(max_dim),
            );
            pre_p.to_layer[2] += pinned.mesh.origin[0];
            pre_p.to_layer[5] += pinned.mesh.origin[1];
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let pre_target = self.compositor.pool().take(
                self.device,
                "pin pre-bake",
                pre_size,
                self.format,
                usage,
            );
            let pic = self.resolve_picture(&source)?;
            self.compositor.encode_picture(
                self.device,
                encoder,
                pre_target.texture(),
                &[(pre_p, pic)],
            );
            let pre_pic = Picture::from_pooled(pre_target);
            warper.warp(self.device, encoder, &pre_pic, &pinned.mesh, canvas)
        } else {
            let pic = self.resolve_picture(&source)?;
            warper.warp(self.device, encoder, pic, &pinned.mesh, canvas)
        };
        out.push((pinned.placement, Source::Drawn(Rc::new(warped))));
        Ok(())
    }

    pub(crate) fn draw_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        frame: i64,
        omit_guide_layers: bool,
        out: &mut Vec<(LayerPlacement, Source)>,
    ) -> Result<(), String> {
        self.draw_layer_with_passes(encoder, scene, layer, frame, omit_guide_layers, out, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_layer_with_passes(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        frame: i64,
        omit_guide_layers: bool,
        out: &mut Vec<(LayerPlacement, Source)>,
        passes: Option<&PersistentScenePasses>,
    ) -> Result<(), String> {
        match &layer.content {
            Content::Null | Content::GltfModel(_) => {}
            Content::Image { media_id, .. } => {
                let (loaded_pic, mut size) = (self.pictures)(media_id)
                    .ok_or_else(|| format!("the media `{media_id}` is not loaded"))?;
                let mut upscaled_svg: Option<Rc<Picture>> = None;
                if layer.pin.is_none()
                    && (size.0 < editor_media::svg::MAX_SVG_DIM
                        && size.1 < editor_media::svg::MAX_SVG_DIM)
                    && let Some(path) = self.media_paths.and_then(|m| m.get(media_id))
                    && editor_media::picture::is_svg(path)
                    && let Some(queue) = self.queue
                    && let Some(p) = (self.place)(scene, layer, size, frame).map_err(|e| e.0)?
                {
                    let sx = f64::from(p.to_layer[0]).hypot(f64::from(p.to_layer[3]));
                    let sy = f64::from(p.to_layer[1]).hypot(f64::from(p.to_layer[4]));
                    let needed_w = if sx > 1e-4 {
                        (f64::from(p.media[2]).abs() / sx).ceil() as u32
                    } else {
                        size.0
                    };
                    let needed_h = if sy > 1e-4 {
                        (f64::from(p.media[3]).abs() / sy).ceil() as u32
                    } else {
                        size.1
                    };
                    if needed_w > size.0 || needed_h > size.1 {
                        // A file moved or rewritten mid-session keeps the raster loaded with the
                        // project instead of failing the whole frame.
                        let sharper = match self.svg_cache {
                            Some(cache) => cache.get_or_rasterize(
                                self.device,
                                queue,
                                media_id,
                                path,
                                needed_w,
                                needed_h,
                            ),
                            None => editor_media::svg::read_svg_for_target(
                                path,
                                crate::svg_targets::quantize_svg_dim(needed_w),
                                crate::svg_targets::quantize_svg_dim(needed_h),
                            )
                            .map(|(rgba, dim)| {
                                (Picture::upload(self.device, queue, &rgba, dim), dim)
                            }),
                        };
                        if let Ok((pic, new_size)) = sharper {
                            size = new_size;
                            upscaled_svg = Some(Rc::new(pic));
                        }
                    }
                }
                let active_pic = upscaled_svg.as_deref().unwrap_or(loaded_pic);
                let source = if let Some(kit) = self.color {
                    let kit_hash = color_kit_hash(kit);
                    let converted = if let Some(cached) = self
                        .compositor
                        .cached_converted_still(media_id, kit_hash, active_pic, size)
                    {
                        cached
                    } else {
                        let queue = self.queue.ok_or(
                            "a colour-managed project, with no GPU queue to bake its transforms",
                        )?;
                        let in_working = kit.to_working(
                            self.device,
                            queue,
                            encoder,
                            self.compositor.pool(),
                            active_pic,
                            size,
                            self.format,
                            Signal::Sdr,
                        )?;
                        let mipped = self.compositor.build_mip_chain(
                            self.device,
                            encoder,
                            &in_working,
                            size,
                        );
                        self.compositor.store_converted_still(
                            media_id,
                            kit_hash,
                            active_pic,
                            size,
                            mipped.clone(),
                        );
                        mipped
                    };
                    Source::Drawn(Rc::new(converted))
                } else if let Some(pic) = upscaled_svg {
                    Source::Drawn(pic)
                } else {
                    Source::Media(media_id.clone())
                };
                self.finish_media_layer(encoder, scene, layer, size, source, frame, out)?;
            }
            Content::Composition { .. } => {
                let Some((inner, local)) = scene.inside(self.project, layer, frame) else {
                    return Ok(());
                };
                let size = (inner.canvas.0 as u32, inner.canvas.1 as u32);
                if layer.pin.is_none()
                    && (self.place)(scene, layer, size, frame)
                        .map_err(|e| e.0)?
                        .is_none()
                {
                    return Ok(());
                }
                let children = if crate::render_graph::scene3d::scene_needs_3d(
                    self.project,
                    &inner,
                    local,
                    omit_guide_layers,
                ) {
                    crate::render_graph::scene3d::execute_nested_scene_3d(
                        self,
                        encoder,
                        &inner,
                        local,
                        size,
                        omit_guide_layers,
                        passes,
                    )?
                } else {
                    self.scene_layers_mode_with_passes(
                        encoder,
                        &inner,
                        local,
                        omit_guide_layers,
                        passes,
                    )?
                };
                let picture = if let Some(direct) = Self::covering_placed(&children, size) {
                    direct
                } else {
                    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING;
                    let target = self.compositor.pool().take(
                        self.device,
                        "sub-composition",
                        size,
                        self.format,
                        usage,
                    );
                    let refs = self.resolve(&children)?;
                    self.compositor.encode_picture_layers(
                        self.device,
                        encoder,
                        target.texture(),
                        &refs,
                    );
                    Picture::from_pooled(target)
                };
                self.finish_media_layer(
                    encoder,
                    scene,
                    layer,
                    size,
                    Source::Drawn(Rc::new(picture)),
                    frame,
                    out,
                )?;
            }
            Content::Video {
                media_id,
                clip,
                input_color,
                look,
                stabilization,
                motion_blur,
                shadow_pieces,
                shadow_ranges,
                ..
            } => {
                let kit = self.video.ok_or("a video layer, with no video decoder")?;
                let seconds = source_seconds(clip, frame, scene.fps);
                let orig_path = kit.original_path.and_then(|f| f(media_id));
                let resolve_framing = |stab: &StabilizationSettings| {
                    let rel_frame = scene.frame_time(frame) - layer.from as f64;
                    scene.timeline.keyframes(&layer.id).map_or_else(
                        || match (stab.framing_x, stab.framing_y) {
                            (None, None) => None,
                            (x, y) => Some((x.unwrap_or(0.0), y.unwrap_or(0.0))),
                        },
                        |kf| {
                            let x_lane = kf.lane(&PropertyId::FramingX);
                            let y_lane = kf.lane(&PropertyId::FramingY);
                            let fx = if x_lane.is_empty() {
                                stab.framing_x.unwrap_or(0.0)
                            } else {
                                interpolate(x_lane, rel_frame, stab.framing_x.unwrap_or(0.0))
                            };
                            let fy = if y_lane.is_empty() {
                                stab.framing_y.unwrap_or(0.0)
                            } else {
                                interpolate(y_lane, rel_frame, stab.framing_y.unwrap_or(0.0))
                            };
                            if fx == 0.0 && fy == 0.0 {
                                None
                            } else {
                                Some((fx, fy))
                            }
                        },
                    )
                };

                if kit.require_providers || omit_guide_layers {
                    self.check_providers(
                        kit,
                        &layer.id,
                        stabilization.as_deref(),
                        input_color.as_deref(),
                    )?;
                }
                let _resolved_path = kit.resolved_path.and_then(|f| f(media_id));
                let framing = stabilization.as_deref().and_then(resolve_framing);

                let mut picture: Rc<Picture>;
                let mut _backing_texture: Option<Rc<wgpu::Texture>> = None;
                let mut working_size: (u32, u32);
                let mut staged_size: Option<(u32, u32)> = None;
                let offline: bool;
                let mut input_color_applied = false;
                let mut signal: Option<Signal>;

                if let (Some(mb), Some(retime)) = (motion_blur, kit.retime) {
                    let Some(retimed) = retime.render_video_layer(
                        self,
                        encoder,
                        kit,
                        layer,
                        media_id,
                        orig_path.as_deref(),
                        clip,
                        stabilization.as_deref().map_or_else(
                            || scene.project.frame_size_of(scene.comp),
                            |stab| scene.project.stabilization_target_size(scene.comp, stab),
                        ),
                        scene.fps,
                        frame,
                        stabilization.as_deref(),
                        framing,
                        input_color.as_deref(),
                        shadow_pieces,
                        shadow_ranges,
                        mb,
                        omit_guide_layers,
                    )?
                    else {
                        return Ok(());
                    };
                    picture = retimed.picture;
                    working_size = retimed.size;
                    offline = retimed.offline;
                    staged_size = retimed.staged.then_some(retimed.size);
                    input_color_applied = retimed.input_color_applied;
                    signal = retimed.signal;
                } else {
                    let source_fps = clip.source_fps.unwrap_or(scene.fps).max(1.0);
                    let Some(video) = fetch_video_source_frame(
                        self,
                        kit,
                        encoder,
                        layer,
                        media_id,
                        orig_path.as_deref(),
                        shadow_pieces,
                        shadow_ranges,
                        source_fps,
                        seconds,
                        omit_guide_layers,
                    )?
                    else {
                        return Ok(());
                    };
                    picture = video.picture;
                    _backing_texture = video.texture;
                    working_size = video.size;
                    offline = video.offline;
                    signal = Some(video.signal);
                    if !offline
                        && let Some(stab) = stabilization.as_deref()
                        && stab.enabled
                    {
                        match (
                            _backing_texture.as_deref(),
                            kit.stages,
                            kit.queue,
                            orig_path.as_deref(),
                        ) {
                            (Some(src_tex), Some(stages), Some(queue), Some(original)) => {
                                let req = VideoStageRequest {
                                    layer_id: &layer.id,
                                    media_id,
                                    original_path: original,
                                    source_frame: seconds * source_fps,
                                    source_rate: clip
                                        .source_fps
                                        .map(to_rate)
                                        .unwrap_or_else(|| to_rate(scene.fps)),
                                    input_size: working_size,
                                    project_size: scene
                                        .project
                                        .stabilization_target_size(scene.comp, stab),
                                    framing,
                                    settings: stab,
                                    is_export: omit_guide_layers,
                                    source_trim: VideoStageRequest::trimmed_source_span(
                                        clip, layer, scene.fps,
                                    ),
                                };
                                if let Some((out_pic, out_dim)) = stages.apply_video_stage(
                                    self.device,
                                    queue,
                                    encoder,
                                    self.compositor.pool(),
                                    self.format,
                                    src_tex,
                                    &req,
                                )? {
                                    picture = Rc::new(out_pic);
                                    _backing_texture = None;
                                    working_size = out_dim;
                                    staged_size = Some(out_dim);
                                }
                            }
                            _ if omit_guide_layers || kit.require_providers => {
                                return Err(format!(
                                    "clip `{}` enables stabilization, but required stabilization inputs are unavailable",
                                    layer.id
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                if !offline
                    && !input_color_applied
                    && let Some(color_id) = input_color.as_deref().filter(|s| !s.is_empty())
                {
                    let resolved_space = self
                        .effects
                        .and_then(|fx_kit| fx_kit.chain.color_spaces().get(color_id));
                    if let (Some(fx_kit), Some(space)) = (self.effects, resolved_space) {
                        if let Some(color_kit) = self.color
                            && let Some(ocio_name) = space.ocio_space()
                            && color_kit.has_space(ocio_name)
                        {
                            let queue = self.queue.or(kit.queue).ok_or(
                                "a colour-managed project, with no GPU queue to bake its transforms",
                            )?;
                            picture = Rc::new(color_kit.to_working_from_space(
                                self.device,
                                queue,
                                encoder,
                                self.compositor.pool(),
                                &picture,
                                working_size,
                                self.format,
                                ocio_name,
                            )?);
                            _backing_texture = None;
                            signal = None;
                        } else {
                            picture = Rc::new(fx_kit.chain.apply_input_color(
                                self.device,
                                encoder,
                                &picture,
                                working_size,
                                space.as_ref(),
                            )?);
                            _backing_texture = None;
                            signal = Self::declared_signal(space.as_ref());
                        }
                    }
                }
                if input_color_applied
                    && signal.is_some()
                    && let (Some(color_id), Some(fx_kit)) = (input_color, self.effects)
                    && let Some(space) = fx_kit.chain.color_spaces().get(color_id)
                {
                    signal = Self::declared_signal(space.as_ref());
                }
                if offline {
                    signal = Some(Signal::Sdr);
                }
                if !offline
                    && let (Some(look), Some(fx_kit)) = (look, self.effects)
                    && let Some(cube_text) = &look.cube
                    && look.intensity > 0.0
                {
                    let (look_input, next_signal) = match (self.color, signal) {
                        (Some(kit), Some(hdr @ (Signal::Pq | Signal::Hlg))) => {
                            // Never apply an SDR .cube look on raw BT.2020 PQ/HLG codes before
                            // the OCIO input transform: enter the working space first, tone-map
                            // to SDR display codes for the look, then re-enter the working space.
                            let queue = self.queue.ok_or(
                                "a colour-managed project, with no GPU queue to bake its transforms",
                            )?;
                            let in_working = kit.to_working(
                                self.device,
                                queue,
                                encoder,
                                self.compositor.pool(),
                                &picture,
                                working_size,
                                self.format,
                                hdr,
                            )?;
                            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::TEXTURE_BINDING;
                            let sdr = self.compositor.pool().take(
                                self.device,
                                "hdr look sdr",
                                working_size,
                                self.format,
                                usage,
                            );
                            kit.to_target(
                                self.device,
                                queue,
                                encoder,
                                in_working.level(0),
                                sdr.texture(),
                                OutputTarget::Sdr,
                            )?;
                            (Rc::new(Picture::from_pooled(sdr)), Some(Signal::Sdr))
                        }
                        (Some(kit), None) => {
                            // Already in scene-linear working space: tone-map to SDR display codes
                            // for the SDR .cube look, then re-enter the working space.
                            let queue = self.queue.ok_or(
                                "a colour-managed project, with no GPU queue to bake its transforms",
                            )?;
                            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
                                | wgpu::TextureUsages::TEXTURE_BINDING;
                            let sdr = self.compositor.pool().take(
                                self.device,
                                "scene-linear look sdr",
                                working_size,
                                self.format,
                                usage,
                            );
                            kit.to_target(
                                self.device,
                                queue,
                                encoder,
                                picture.level(0),
                                sdr.texture(),
                                OutputTarget::Sdr,
                            )?;
                            (Rc::new(Picture::from_pooled(sdr)), Some(Signal::Sdr))
                        }
                        _ => (picture, signal),
                    };
                    picture = Rc::new(apply_inline_look(
                        self.device,
                        encoder,
                        fx_kit.chain,
                        look,
                        cube_text,
                        &look_input,
                        working_size,
                    )?);
                    _backing_texture = None;
                    signal = next_signal;
                }
                picture = self.picture_in_working_space(encoder, picture, working_size, signal)?;
                let placement_size = if offline {
                    working_size
                } else if let Some(out_dim) = staged_size {
                    out_dim
                } else {
                    layer
                        .source_size
                        .map(|(w, h)| (w.round().max(1.0) as u32, h.round().max(1.0) as u32))
                        .unwrap_or(working_size)
                };
                self.finish_media_layer(
                    encoder,
                    scene,
                    layer,
                    placement_size,
                    Source::Drawn(picture),
                    frame,
                    out,
                )?;
            }
            Content::Lottie { media_id, timing } => {
                let frames = self.lottie.ok_or("a Lottie layer, with no Lottie player")?;
                let (w, h) = layer
                    .source_size
                    .ok_or("a Lottie layer without its raster's size")?;
                let size = (w as u32, h as u32);
                if layer.pin.is_none()
                    && (self.place)(scene, layer, size, frame)
                        .map_err(|e| e.0)?
                        .is_none()
                {
                    return Ok(());
                }
                let picture = frames(media_id, timing, frame - layer.from, scene.fps, size)
                    .map_err(|e| format!("the Lottie `{}`: {e}", layer.id))?;
                let picture =
                    self.picture_in_working_space(encoder, picture, size, Some(Signal::Sdr))?;
                self.finish_media_layer(
                    encoder,
                    scene,
                    layer,
                    size,
                    Source::Drawn(picture),
                    frame,
                    out,
                )?;
            }
            Content::Text(style) => {
                self.draw_text_style(encoder, scene, layer, style, frame, true, out)?;
            }
            Content::Subtitle(seg) => {
                if let Some(style) = resolve_subtitle_text(seg, frame, layer.from, scene.fps) {
                    self.draw_text_style(encoder, scene, layer, &style, frame, false, out)?;
                }
            }
            Content::Shape(style) => {
                let kit = self
                    .text
                    .ok_or("a vector shape layer, with no Vello painter loaded")?;
                let is_pinned = layer.pin.is_some();
                let modifiers =
                    editor_core::shape::shape_modifiers_from_metadata(layer.metadata.as_ref());
                let placed = if is_pinned {
                    pre_pin_shape_frame(scene, layer, style, frame)
                } else if !modifiers.is_empty() {
                    shape_frame_with_modifiers(
                        scene,
                        layer,
                        style,
                        &[],
                        &modifiers,
                        layer.auto_orient,
                        frame,
                    )
                } else {
                    shape_frame(scene, layer, style, frame)
                }
                .map_err(|e| e.0)?;
                let Some((placement, draws)) = placed else {
                    return Ok(());
                };
                let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
                if is_pinned {
                    let warper = self
                        .pin
                        .ok_or("a corner-pinned layer, with no corner pin shader loaded")?;
                    let Some(pinned) =
                        pin_layer(scene, layer, None, None, frame).map_err(|e| e.0)?
                    else {
                        return Ok(());
                    };
                    let max_dim = self.device.limits().max_texture_dimension_2d.min(8192);
                    let pre_size = (
                        (pinned.mesh.size[0].ceil().max(1.0) as u32).min(max_dim),
                        (pinned.mesh.size[1].ceil().max(1.0) as u32).min(max_dim),
                    );
                    let picture =
                        kit.painter
                            .borrow_mut()
                            .paint(self.device, kit.queue, &draws, pre_size)?;
                    let picture = self.picture_in_working_space(
                        encoder,
                        Rc::new(picture),
                        pre_size,
                        Some(Signal::Sdr),
                    )?;
                    let cropped = if placement.viewport
                        != [0.0, 0.0, pre_size.0 as f32, pre_size.1 as f32]
                        || placement.feather != [0.0; 4]
                        || placement.masks.count > 0
                    {
                        self.place_on_canvas(
                            encoder,
                            &(placement, Source::Drawn(picture)),
                            pre_size,
                        )?
                    } else {
                        picture
                    };
                    let warped = warper.warp(self.device, encoder, &cropped, &pinned.mesh, size);
                    out.push((pinned.placement, Source::Drawn(Rc::new(warped))));
                } else {
                    let picture =
                        kit.painter
                            .borrow_mut()
                            .paint(self.device, kit.queue, &draws, size)?;
                    let picture = self.picture_in_working_space(
                        encoder,
                        Rc::new(picture),
                        size,
                        Some(Signal::Sdr),
                    )?;
                    out.push((placement, Source::Drawn(picture)));
                }
            }
        }
        Ok(())
    }

    /// What a clip's picture holds after its declared input colour space: display codes, or (for a space that
    /// already gives working-space values) nothing left to transform.
    fn declared_signal(space: &dyn InputColorSpace) -> Option<Signal> {
        match space.target() {
            InputTarget::DisplayReferred => Some(Signal::Sdr),
            InputTarget::SceneLinear => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_style(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: &Layer,
        style: &TextStyle,
        frame: i64,
        animate: bool,
        out: &mut Vec<(LayerPlacement, Source)>,
    ) -> Result<(), String> {
        let kit = self.text.ok_or("a text layer, with no fonts loaded")?;
        let is_pinned = layer.pin.is_some();
        let animated;
        let base_style = if animate {
            animated = (kit.animate)(scene, layer, style, frame)
                .map_err(|e| format!("the text `{}` {e}", layer.id))?;
            &animated
        } else {
            style
        };
        let by_font = |font: &Font| face_for(kit.fonts, font).ok();
        for span in &base_style.spans {
            face_for(kit.fonts, &span.font).map_err(|e| format!("the text `{}`: {e}", layer.id))?;
        }
        let m = Faces { by_font: &by_font };
        let Some(text) = (if is_pinned {
            pre_pin_text_frame(scene, layer, base_style, frame, &m)
        } else {
            (kit.place)(scene, layer, base_style, frame, &m)
        })
        .map_err(|e| e.0)?
        else {
            return Ok(());
        };
        let scaled_style;
        let paint_style = if scene.unscaled() {
            base_style
        } else {
            let (sx, sy, _) = scene.scale();
            scaled_style = base_style.scaled(sx, sy);
            &scaled_style
        };
        let mut draws = paint(&text, paint_style, &by_font)
            .map_err(|e| format!("the text `{}`: {e}", layer.id))?;
        (kit.retouch)(&mut draws);
        let size = (scene.canvas.0 as u32, scene.canvas.1 as u32);
        if is_pinned {
            let warper = self
                .pin
                .ok_or("a corner-pinned layer, with no corner pin shader loaded")?;
            let Some(pinned) =
                pin_layer(scene, layer, None, Some(text.box_size), frame).map_err(|e| e.0)?
            else {
                return Ok(());
            };
            let max_dim = self.device.limits().max_texture_dimension_2d.min(8192);
            let pre_size = (
                (text.box_size.0.ceil().max(1.0) as u32).min(max_dim),
                (text.box_size.1.ceil().max(1.0) as u32).min(max_dim),
            );
            let picture =
                kit.painter
                    .borrow_mut()
                    .paint(self.device, kit.queue, &draws, pre_size)?;
            let picture = self.picture_in_working_space(
                encoder,
                Rc::new(picture),
                pre_size,
                Some(Signal::Sdr),
            )?;
            let cropped = if text.placement.viewport
                != [0.0, 0.0, pre_size.0 as f32, pre_size.1 as f32]
                || text.placement.feather != [0.0; 4]
                || text.placement.masks.count > 0
            {
                self.place_on_canvas(encoder, &(text.placement, Source::Drawn(picture)), pre_size)?
            } else {
                picture
            };
            let warped = warper.warp(self.device, encoder, &cropped, &pinned.mesh, size);
            out.push((pinned.placement, Source::Drawn(Rc::new(warped))));
        } else {
            let picture = kit
                .painter
                .borrow_mut()
                .paint(self.device, kit.queue, &draws, size)?;
            let picture =
                self.picture_in_working_space(encoder, Rc::new(picture), size, Some(Signal::Sdr))?;
            out.push((text.placement, Source::Drawn(picture)));
        }
        Ok(())
    }
}
