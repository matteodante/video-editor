//! Per-frame scratch target reuse, upfront GPU working-set validation, and batched command-buffer
//! submission for 3D sub-frame motion blur and accumulation Depth of Field.

use crate::render_graph::particles::ParticlePass;
use crate::scene::{FrameDrawer, TextKit};
use editor_core::compose::Scene;
use editor_core::project::{Content, Scene3dCameraState};
use editor_core::scene3d::RenderBin;
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::pool::{PooledTexture, texture_bytes};
use editor_gpu::scene3d::{
    MAX_SHADOW_MAPS, PbrDrawItem, PbrReuseScratch, ResolvedLight3D, Scene3dBinTarget, Scene3dQuad,
    Scene3dRenderer, Scene3dShadingOptions, Scene3dWireVertex, ShadowAtlas, SkyPassInput,
};
use std::rc::Rc;

const HEAVY_SAMPLE_THRESHOLD_BYTES: u64 = 128 * 1024 * 1024;
const HEAVY_BATCH_SAMPLES: u32 = 4;
const LIGHT_BATCH_SAMPLES: u32 = 8;

/// Reusable per-loop GPU attachments held across all sub-frame samples of a 3D motion-blur frame
/// so intermediate targets never bounce through [`editor_gpu::pool::TexturePool`] eviction between
/// samples (keeping peak GPU memory near single-sample levels even when the pool budget is tight).
#[derive(Default)]
pub(super) struct Scene3dSampleScratch {
    bin_target: Option<Scene3dBinTarget>,
    shadow_atlas: Option<ShadowAtlas>,
    pbr_white: Option<PooledTexture>,
    bin_outputs: Vec<Rc<Picture>>,
    bin_output_cursor: usize,
    pub(super) sample_composite: Option<Rc<Picture>>,
    /// Sky panorama converted to the working space, shared by every sample of the frame.
    pub(super) working_sky: Option<Rc<Picture>>,
}

impl Scene3dSampleScratch {
    /// Resets per-sample bin output cursor before evaluating the next sub-frame sample.
    pub(super) fn begin_sample(&mut self) {
        self.bin_output_cursor = 0;
    }

    /// Returns a mutable handle to the persistent `Scene3dBinTarget` for `size` (allocating once).
    pub(super) fn bin_target_mut(
        &mut self,
        renderer: &Scene3dRenderer,
        device: &wgpu::Device,
        size: (u32, u32),
    ) -> &mut Scene3dBinTarget {
        if self.bin_target.as_ref().is_some_and(|t| t.size != size) {
            self.bin_target = None;
        }
        self.bin_target
            .get_or_insert_with(|| renderer.begin_bin(device, size))
    }

    /// Splits borrows on `bin_target`, `shadow_atlas`, and `pbr_white` simultaneously for lit bins.
    pub(super) fn bin_and_pbr_mut(
        &mut self,
        renderer: &Scene3dRenderer,
        device: &wgpu::Device,
        size: (u32, u32),
    ) -> (&mut Scene3dBinTarget, PbrReuseScratch<'_>) {
        if self.bin_target.as_ref().is_some_and(|t| t.size != size) {
            self.bin_target = None;
        }
        let target = self
            .bin_target
            .get_or_insert_with(|| renderer.begin_bin(device, size));
        let pbr = PbrReuseScratch {
            shadow_atlas: &mut self.shadow_atlas,
            white_tex: &mut self.pbr_white,
        };
        (target, pbr)
    }

    /// Returns a reusable full-canvas output [`Picture`] for the current 3D bin ordinal in this
    /// sample, allocating once per distinct bin index across the entire motion-blur loop.
    pub(super) fn next_bin_output(
        &mut self,
        renderer: &Scene3dRenderer,
        device: &wgpu::Device,
        size: (u32, u32),
    ) -> Rc<Picture> {
        let idx = self.bin_output_cursor;
        self.bin_output_cursor += 1;
        let out_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        if let Some(existing) = self.bin_outputs.get(idx)
            && existing.dimensions() == size
            && existing.format() == renderer.format()
        {
            return Rc::clone(existing);
        }
        let tex = renderer.pool().take(
            device,
            "scene3d bin final",
            size,
            renderer.format(),
            out_usage,
        );
        let pic = Rc::new(Picture::from_pooled(tex));
        if idx < self.bin_outputs.len() {
            self.bin_outputs[idx] = Rc::clone(&pic);
        } else {
            self.bin_outputs.push(Rc::clone(&pic));
        }
        pic
    }

    /// Releases all heavy scratch attachments (`bin_target`, `shadow_atlas`, `pbr_white`,
    /// `sample_composite`) before final accumulation resolve, and yields one unshared `bin_output`
    /// picture so `MotionBlurAccumulator::resolve_into` can write into it with zero extra allocation.
    pub(super) fn take_resolve_target(mut self) -> Option<Picture> {
        self.bin_target = None;
        self.shadow_atlas = None;
        self.pbr_white = None;
        self.sample_composite = None;
        self.working_sky = None;
        while let Some(rc) = self.bin_outputs.pop() {
            if let Ok(pic) = Rc::try_unwrap(rc) {
                return Some(pic);
            }
        }
        None
    }
}

/// Validates that one 3D scene pass (canvas targets, shadow maps, and motion-blur accumulator)
/// fits within the GPU texture dimension limit and working-set ceiling BEFORE allocating targets.
/// Never lowers quality silently; returns a clear error naming the request footprint and limit.
///
/// On success, returns the estimated per-sample heavy working set in bytes (`bins + composite + shadows`) used
/// to size command-buffer submission batches.
#[allow(clippy::too_many_arguments)]
pub(super) fn check_scene_3d_memory_budget(
    device: &wgpu::Device,
    renderer: &Scene3dRenderer,
    scene: &Scene<'_>,
    frame: i64,
    size: (u32, u32),
    effective_samples: u32,
    bins: &[RenderBin<'_>],
    has_emitters: bool,
) -> Result<u64, String> {
    let max_dim = device.limits().max_texture_dimension_2d;
    if size.0 > max_dim || size.1 > max_dim {
        return Err(format!(
            "3D scene canvas {}x{} exceeds GPU maximum texture dimension ({max_dim}x{max_dim})",
            size.0, size.1
        ));
    }

    let canvas_color = texture_bytes(size.0, size.1, renderer.format());
    let canvas_depth = texture_bytes(size.0, size.1, wgpu::TextureFormat::Depth32Float);
    // All bins share one color/depth target, but their final pictures coexist. Include
    // the separate particle pass when no ordinary geometry bin can host it.
    let particle_bin =
        has_emitters && super::scene3d_layers::last_non_barrier_3d_bin_index(bins).is_none();
    let outputs = bins
        .iter()
        .filter(|b| matches!(b, RenderBin::Bin3D { .. }))
        .count() as u64
        + u64::from(particle_bin);
    let bin_bytes = canvas_color
        .saturating_mul(1 + outputs)
        .saturating_add(canvas_depth);

    // A single plain full-canvas bin bypasses flush_layers_into_scratch. Otherwise
    // the sample target and both composite accumulators coexist with the bin outputs.
    let direct = matches!(
        bins,
        [RenderBin::Bin3D {
            isolated_barrier: false,
            ..
        }]
    ) && !particle_bin
        || (bins.is_empty() && particle_bin);
    let composite_bytes = if effective_samples >= 2 && !direct {
        canvas_color.saturating_add(Compositor::accumulator_bytes(size))
    } else {
        0
    };

    let shadow_max = max_dim.clamp(256, 4096);
    let mut shadow_res: Vec<u32> = scene
        .timeline
        .lights()
        .iter()
        .filter(|l| {
            l.enabled
                && l.casts_shadows
                && l.kind.supports_shadows()
                && frame + 1 >= l.from
                && frame - 1 < l.from.saturating_add(l.duration_in_frames)
        })
        .map(|l| l.shadow_resolution.unwrap_or(1024).clamp(256, shadow_max))
        .collect();
    shadow_res.sort_unstable_by(|a, b| b.cmp(a));
    shadow_res.truncate(MAX_SHADOW_MAPS);
    let shadow_count = shadow_res.len();
    let shadow_bytes: u64 = shadow_res
        .iter()
        .map(|&r| u64::from(r) * u64::from(r) * 4)
        .sum();

    let accum_bytes = if effective_samples >= 2 {
        let targets = if device
            .features()
            .contains(wgpu::Features::FLOAT32_BLENDABLE)
        {
            1u64
        } else {
            2u64
        };
        texture_bytes(size.0, size.1, wgpu::TextureFormat::Rgba32Float).saturating_mul(targets)
    } else {
        0
    };

    let per_sample_bytes = bin_bytes
        .saturating_add(composite_bytes)
        .saturating_add(shadow_bytes);
    let estimated_bytes = per_sample_bytes.saturating_add(accum_bytes);
    let live_bytes = renderer.pool().live_bytes();
    let limit_bytes = renderer.effective_working_set_limit_bytes(device);

    if live_bytes.saturating_add(estimated_bytes) > limit_bytes {
        let to_mib = |b: u64| b as f64 / (1024.0 * 1024.0);
        return Err(format!(
            "3D scene GPU memory request ({:.1} MiB estimated: {}x{} canvas, {outputs} bin output(s), {:.1} MiB composite scratch, {shadow_count} shadow map(s) {:.1} MiB, {effective_samples} sample(s)) plus {:.1} MiB already live exceeds GPU working-set limit ({:.1} MiB); reduce canvas size, shadowResolution, or disable 3D motion blur",
            to_mib(estimated_bytes),
            size.0,
            size.1,
            to_mib(composite_bytes),
            to_mib(shadow_bytes),
            to_mib(live_bytes),
            to_mib(limit_bytes),
        ));
    }
    Ok(per_sample_bytes)
}

/// Number of sub-frame samples recorded per command-buffer submission batch.
pub(super) fn motion_blur_batch_size(per_sample_bytes: u64, bins: &[RenderBin]) -> u32 {
    // The canvas estimate excludes the intermediate textures drawn inside precomps.
    // Submit each such sample separately so the queue can retire those resources.
    if bins.iter().any(|bin| {
        matches!(bin, RenderBin::Bin3D { items, .. }
        if items.iter().any(|item| matches!(item.layer.content, Content::Composition { .. })))
    }) {
        return 1;
    }
    if per_sample_bytes >= HEAVY_SAMPLE_THRESHOLD_BYTES {
        HEAVY_BATCH_SAMPLES
    } else {
        LIGHT_BATCH_SAMPLES
    }
}

/// Submits the current batch's command encoder, starts a fresh encoder in place, notifies
/// `TextPainter` so retired textures from already-submitted passes can safely be recycled, and
/// waits on the prior batch's submission index so at most two batches stay in flight on the GPU.
pub(super) fn submit_motion_blur_batch(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    text_kit: Option<&TextKit<'_>>,
    prev_submission: &mut Option<wgpu::SubmissionIndex>,
) {
    let finished = std::mem::replace(
        encoder,
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("scene3d motion blur batch"),
        }),
    )
    .finish();
    let sub_idx = queue.submit([finished]);
    if let Some(kit) = text_kit {
        kit.painter.borrow_mut().after_submit();
    }
    if let Some(prev) = prev_submission.replace(sub_idx) {
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: Some(prev),
            timeout: None,
        });
    }
}

fn particle_queue<'a>(drawer: &'a FrameDrawer<'_, '_>) -> Option<&'a wgpu::Queue> {
    drawer
        .queue
        .or_else(|| drawer.video.and_then(|v| v.queue))
        .or_else(|| drawer.text.map(|t| t.queue))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_lit_bin_pass(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    particle_pass: Option<&mut ParticlePass>,
    encoder: &mut wgpu::CommandEncoder,
    canvas_size: (u32, u32),
    camera: &Scene3dCameraState,
    lights: &[ResolvedLight3D],
    unlit_quads: &[Scene3dQuad<'_>],
    pbr_draws: &[PbrDrawItem<'_>],
    wireframe: &[Scene3dWireVertex],
    emitters: &[(String, editor_core::particles::ParticleSystemSpec, f32)],
    frame: i64,
    fps: f32,
    global_ibl: f32,
    shading: Scene3dShadingOptions,
    sky_input: Option<SkyPassInput<'_>>,
    scratch: Option<&mut Scene3dSampleScratch>,
) -> Rc<Picture> {
    if let Some(sc) = scratch {
        let mut cleared = false;
        {
            let (target, pbr_reuse) = sc.bin_and_pbr_mut(renderer, drawer.device, canvas_size);
            if let Some(s) = sky_input {
                renderer.draw_sky_into(drawer.device, encoder, target, camera, s, shading);
                cleared = true;
            }
            if !unlit_quads.is_empty() {
                renderer.draw_quads_into_with_clear(
                    drawer.device,
                    encoder,
                    target,
                    camera,
                    unlit_quads,
                    shading,
                    !cleared,
                );
                cleared = true;
            }
            renderer.pbr().draw_meshes_into_with_reuse(
                drawer.device,
                drawer.queue,
                encoder,
                renderer.pool(),
                target,
                !cleared,
                camera,
                lights,
                pbr_draws,
                global_ibl,
                shading,
                Some(pbr_reuse),
            );
            if let (Some(ppass), Some(queue)) = (particle_pass, particle_queue(drawer)) {
                for (_, spec, opacity) in emitters {
                    ppass.render_into_bin(
                        drawer.device,
                        queue,
                        encoder,
                        target,
                        camera,
                        spec,
                        frame,
                        fps,
                        *opacity,
                        None,
                    );
                }
            }
            if !wireframe.is_empty() {
                renderer.draw_wireframe_into(drawer.device, encoder, target, camera, wireframe);
            }
        }
        let out_pic = sc.next_bin_output(renderer, drawer.device, canvas_size);
        let target = sc.bin_target_mut(renderer, drawer.device, canvas_size);
        renderer.finalize_bin_into(
            drawer.device,
            encoder,
            target,
            out_pic.level(0),
            camera,
            shading,
        );
        return out_pic;
    }

    if emitters.is_empty() {
        return Rc::new(renderer.render_lit_bin_with_sky(
            drawer.device,
            drawer.queue,
            encoder,
            canvas_size,
            camera,
            lights,
            unlit_quads,
            pbr_draws,
            wireframe,
            global_ibl,
            shading,
            sky_input,
        ));
    }
    let mut target = renderer.begin_bin(drawer.device, canvas_size);
    let mut cleared = false;
    if let Some(s) = sky_input {
        renderer.draw_sky_into(drawer.device, encoder, &target, camera, s, shading);
        cleared = true;
    }
    if !unlit_quads.is_empty() {
        renderer.draw_quads_into_with_clear(
            drawer.device,
            encoder,
            &mut target,
            camera,
            unlit_quads,
            shading,
            !cleared,
        );
        cleared = true;
    }
    renderer.pbr().draw_meshes_into_with_options(
        drawer.device,
        drawer.queue,
        encoder,
        renderer.pool(),
        &mut target,
        !cleared,
        camera,
        lights,
        pbr_draws,
        global_ibl,
        shading,
    );
    if let (Some(ppass), Some(queue)) = (particle_pass, particle_queue(drawer)) {
        for (_, spec, opacity) in emitters {
            ppass.render_into_bin(
                drawer.device,
                queue,
                encoder,
                &mut target,
                camera,
                spec,
                frame,
                fps,
                *opacity,
                None,
            );
        }
    }
    if !wireframe.is_empty() {
        renderer.draw_wireframe_into(drawer.device, encoder, &target, camera, wireframe);
    }
    Rc::new(renderer.finalize_bin_with_options(drawer.device, encoder, target, camera, shading))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_unlit_bin_pass(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    particle_pass: Option<&mut ParticlePass>,
    encoder: &mut wgpu::CommandEncoder,
    canvas_size: (u32, u32),
    camera: &Scene3dCameraState,
    quads: &[Scene3dQuad<'_>],
    wireframe: &[Scene3dWireVertex],
    emitters: &[(String, editor_core::particles::ParticleSystemSpec, f32)],
    frame: i64,
    fps: f32,
    shading: Scene3dShadingOptions,
    sky_input: Option<SkyPassInput<'_>>,
    scratch: Option<&mut Scene3dSampleScratch>,
) -> Rc<Picture> {
    if let Some(sc) = scratch {
        {
            let target = sc.bin_target_mut(renderer, drawer.device, canvas_size);
            let clear = if let Some(s) = sky_input {
                renderer.draw_sky_into(drawer.device, encoder, target, camera, s, shading);
                false
            } else {
                true
            };
            renderer.draw_quads_into_with_clear(
                drawer.device,
                encoder,
                target,
                camera,
                quads,
                shading,
                clear,
            );
            if let (Some(ppass), Some(queue)) = (particle_pass, particle_queue(drawer)) {
                for (_, spec, opacity) in emitters {
                    ppass.render_into_bin(
                        drawer.device,
                        queue,
                        encoder,
                        target,
                        camera,
                        spec,
                        frame,
                        fps,
                        *opacity,
                        None,
                    );
                }
            }
            if !wireframe.is_empty() {
                renderer.draw_wireframe_into(drawer.device, encoder, target, camera, wireframe);
            }
        }
        let out_pic = sc.next_bin_output(renderer, drawer.device, canvas_size);
        let target = sc.bin_target_mut(renderer, drawer.device, canvas_size);
        renderer.finalize_bin_into(
            drawer.device,
            encoder,
            target,
            out_pic.level(0),
            camera,
            shading,
        );
        return out_pic;
    }

    if emitters.is_empty() {
        return Rc::new(renderer.render_bin_with_sky(
            drawer.device,
            encoder,
            canvas_size,
            camera,
            quads,
            wireframe,
            shading,
            sky_input,
        ));
    }
    let mut target = renderer.begin_bin(drawer.device, canvas_size);
    let clear = if let Some(s) = sky_input {
        renderer.draw_sky_into(drawer.device, encoder, &target, camera, s, shading);
        false
    } else {
        true
    };
    renderer.draw_quads_into_with_clear(
        drawer.device,
        encoder,
        &mut target,
        camera,
        quads,
        shading,
        clear,
    );
    if let (Some(ppass), Some(queue)) = (particle_pass, particle_queue(drawer)) {
        for (_, spec, opacity) in emitters {
            ppass.render_into_bin(
                drawer.device,
                queue,
                encoder,
                &mut target,
                camera,
                spec,
                frame,
                fps,
                *opacity,
                None,
            );
        }
    }
    if !wireframe.is_empty() {
        renderer.draw_wireframe_into(drawer.device, encoder, &target, camera, wireframe);
    }
    Rc::new(renderer.finalize_bin_with_options(drawer.device, encoder, target, camera, shading))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_particle_only_bin(
    drawer: &FrameDrawer<'_, '_>,
    renderer: &Scene3dRenderer,
    ppass: &mut ParticlePass,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    size: (u32, u32),
    camera: &Scene3dCameraState,
    emitters: &[(String, editor_core::particles::ParticleSystemSpec, f32)],
    frame: i64,
    fps: f32,
    scratch: Option<&mut Scene3dSampleScratch>,
) -> Rc<Picture> {
    if let Some(sc) = scratch {
        {
            let target = sc.bin_target_mut(renderer, drawer.device, size);
            renderer.draw_quads_into(drawer.device, encoder, target, camera, &[]);
            for (_, spec, opacity) in emitters {
                ppass.render_into_bin(
                    drawer.device,
                    queue,
                    encoder,
                    target,
                    camera,
                    spec,
                    frame,
                    fps,
                    *opacity,
                    None,
                );
            }
        }
        let out_pic = sc.next_bin_output(renderer, drawer.device, size);
        let target = sc.bin_target_mut(renderer, drawer.device, size);
        renderer.finalize_bin_into(
            drawer.device,
            encoder,
            target,
            out_pic.level(0),
            camera,
            Scene3dShadingOptions::legacy(),
        );
        return out_pic;
    }

    let mut target = renderer.begin_bin(drawer.device, size);
    renderer.draw_quads_into(drawer.device, encoder, &mut target, camera, &[]);
    for (_, spec, opacity) in emitters {
        ppass.render_into_bin(
            drawer.device,
            queue,
            encoder,
            &mut target,
            camera,
            spec,
            frame,
            fps,
            *opacity,
            None,
        );
    }
    Rc::new(renderer.finalize_bin(drawer.device, encoder, target, camera))
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::project::{Project, SCHEMA_VERSION};

    #[test]
    fn nested_3d_content_bounds_batches_even_when_the_canvas_is_small() -> Result<(), String> {
        let project = Project::parse(&serde_json::json!({
            "schemaVersion": SCHEMA_VERSION,
            "metadata": {"width": 640, "height": 360, "fps": 30},
            "timeline": {
                "tracks": [{"id":"t","name":"Video","kind":"video","order":0}],
                "items": [
                    {"id":"pre","type":"composition","trackId":"t","compositionId":"sub",
                     "from":0,"durationInFrames":30,"compositionWidth":640,"compositionHeight":360,
                     "transform3d":{"is3d":true}},
                    {"id":"shape","type":"shape","shapeType":"rectangle","trackId":"t",
                     "from":30,"durationInFrames":30,"transform3d":{"is3d":true}}
                ],
                "compositions": [{"id":"sub","name":"Sub","width":640,"height":360,
                    "fps":30,"durationInFrames":30,"tracks":[],"items":[]}]
            }
        }).to_string()).map_err(|e| e.to_string())?;
        let scene = Scene::root(&project);
        let bins = |frame| editor_core::scene3d::split_render_bins(&project, &scene, frame, true);
        assert_eq!(motion_blur_batch_size(0, &bins(0)), 1);
        assert_eq!(motion_blur_batch_size(0, &bins(30)), LIGHT_BATCH_SAMPLES);
        assert_eq!(
            motion_blur_batch_size(HEAVY_SAMPLE_THRESHOLD_BYTES, &bins(30)),
            HEAVY_BATCH_SAMPLES
        );
        Ok(())
    }
}
