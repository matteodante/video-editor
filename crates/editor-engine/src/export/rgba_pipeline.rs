use super::rgba_ring::{
    ExtractedFrame, InFlightReadback, RING_DEPTH, ReadbackTarget, SeqJob, SequenceWorkerPool,
    sequence_frame_bytes,
};
use super::sequence_io::StreamingWavWriter;
use super::{
    ExportAudioCodec, ExportCodec, ExportHooks, ExportOptions, ExportProgress, ExportSummary,
    PdcAudioCompensator, check_gpu_device_lost, composite_transparent_frame, export_decoder_limits,
    project_has_layer_styles, project_has_retime, project_has_reverse, sequence_audio_sidecar_path,
    sequence_frame_path,
};
use crate::audio_mixer::{AUDIO_MIX_RATE, AudioMixer};
use crate::color_kit::{ColorKit, OutputTarget, Signal};
use crate::lottie::LottieKit;
use crate::ram_cache::MemoryBudget;
use crate::scene::{FrameDrawer, VideoKit, place};
use crate::video::Videos;
use editor_core::lottie::LottieTiming;
use editor_core::project::RenderProject;
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::pool::TexturePool;
use editor_media::encode::{SwVideoFrame, VideoEncoder};
use editor_types::{AlphaMode, ColorInfo, Rational};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

fn pick_earlier_error(
    worker_err: Option<(usize, String)>,
    err_index: Option<usize>,
    err_msg: String,
) -> String {
    match worker_err {
        Some((w_idx, w_err)) if err_index.is_none_or(|idx| w_idx < idx) => w_err,
        _ => err_msg,
    }
}

fn select_canvas_working_and_format(
    device: &wgpu::Device,
    project: &RenderProject,
    options: &ExportOptions,
) -> (editor_gpu::working::WorkingFormat, wgpu::TextureFormat) {
    let needs_f32 = matches!(
        options.codec,
        ExportCodec::OpenExrSequence32f | ExportCodec::PngSequence16
    );
    let requested_working = if options.codec == ExportCodec::OpenExrSequence32f {
        editor_gpu::working::WorkingFormat::Float32
    } else {
        project.working_format
    };
    let working = crate::kits::working_format_for(device, requested_working);
    let canvas_format = if needs_f32
        && editor_gpu::working::supported(device, editor_gpu::working::WorkingFormat::Float32)
    {
        wgpu::TextureFormat::Rgba32Float
    } else {
        editor_gpu::working::texture_format(working)
    };
    (working, canvas_format)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn export_rgba_pipeline(
    gpu: &Gpu,
    importer: &editor_gpu::interop::Importer,
    project: &RenderProject,
    files: HashMap<String, PathBuf>,
    range: std::ops::Range<i64>,
    out: &Path,
    options: &ExportOptions,
    alpha_mode: AlphaMode,
    hooks: &ExportHooks,
    budget: MemoryBudget,
    color: Option<&ColorKit>,
    target: OutputTarget,
    out_color: ColorInfo,
    rate: Rational,
    size: (u32, u32),
    video_encoder: Option<VideoEncoder>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(ExportProgress),
) -> Result<ExportSummary, String> {
    let (working, canvas_format) = select_canvas_working_and_format(&gpu.device, project, options);
    let (export_pool_budget, live_wait_ceiling) = budget.export_pool_budget_for_project(
        project,
        size,
        canvas_format,
        gpu.memory_budget_hint_bytes(),
    );
    let export_pool = TexturePool::with_budget_bytes(export_pool_budget);
    export_pool.set_live_wait_ceiling(Some(live_wait_ceiling));
    let compositor = Compositor::with_pool(&gpu.device, canvas_format, working, export_pool);

    let mut all_media_paths = files.clone();
    crate::color_kit::insert_color_config_path(project, &mut all_media_paths);
    let audio_files = files.clone();
    let mut video_files = HashMap::new();
    let mut pictures = HashMap::new();
    let svg_targets = crate::svg_targets::project_svg_target_sizes(project, Some(size));
    for (id, file) in files {
        if editor_media::picture::is_picture(&file) {
            let (rgba, dim) = crate::svg_targets::read_project_picture(&svg_targets, &id, &file)?;
            pictures.insert(
                id,
                (Picture::upload(&gpu.device, &gpu.queue, &rgba, dim), dim),
            );
        } else {
            video_files.insert(id, file);
        }
    }

    let mut audio_mixer = if options.audio_codec != ExportAudioCodec::None {
        let plan = Arc::new(project.audio().map_err(|e| e.0)?);
        let mut mixer = AudioMixer::new(plan, audio_files);
        mixer.set_start_ramp_enabled(false);
        mixer.set_strict_errors(true);
        if let Some(err) = mixer.take_error() {
            return Err(err);
        }
        Some(mixer)
    } else {
        None
    };

    let picture_of = |id: &str| pictures.get(id).map(|(p, d)| (p, *d));
    let lotties = LottieKit::new(video_files.clone());
    let lottie_frames =
        |id: &str, timing: &LottieTiming, local: i64, fps: f64, size: (u32, u32)| {
            lotties.frame(&gpu.device, &gpu.queue, id, timing, local, fps, size)
        };
    let has_retime = project_has_retime(project);
    let rev_cache_bytes = if project_has_reverse(project) {
        budget.video_frame_cache_bytes.max(128 * 1024 * 1024)
    } else {
        0
    };
    let (export_max_4k, export_decoder_ceiling) = export_decoder_limits(budget);
    let videos = Videos::new(&gpu.device, &gpu.queue, importer, video_files)
        .with_max_decoders(export_max_4k)
        .with_weighted_decoder_ceiling(export_decoder_ceiling)
        .with_frame_cache_bytes(budget.export_frame_cache_bytes)
        .with_reverse_gop_cache_bytes(rev_cache_bytes)
        .with_decoder_surface_cap(budget.decoder_surface_cap)
        .with_retain_previous(has_retime)
        .with_idle_close(budget.export_idle_decoder_frames)
        .with_working_format(working);
    if let Some(kit) = color {
        videos.set_hdr_signals(kit.accepts(Signal::Pq), kit.accepts(Signal::Hlg));
    }
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let frame_from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, t: f64| {
        videos.frame_from_path(e, l, k, p, t)
    };
    let orig_path = |m: &str| videos.original_path(m);
    let retime = crate::retime::RetimePasses::new(working);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&frame_from_path),
        original_path: Some(&orig_path),
        resolved_path: None,
        stages: hooks.stage_provider.as_deref(),
        queue: Some(&gpu.queue),
        retime: Some(&retime),
        require_providers: false,
    };
    let pool = compositor.pool().clone();
    let shared = crate::playback::shared_pipelines(gpu, canvas_format, working).map_err(|e| e.0)?;
    let styler = project_has_layer_styles(project)
        .then(|| editor_gpu::styles::LayerStyler::new(&gpu.device, canvas_format, pool.clone()))
        .transpose()?;
    let effects = crate::playback::SharedEffects::for_export(
        &shared,
        pool.clone(),
        hooks.color_spaces.clone(),
        styler,
    );
    let effect_plan = |fx: &[editor_core::effects::Effect], w: f64, h: f64, t: f64| {
        crate::kits::plan_effects_for_color(color, fx, w, h, t)
    };
    let effect_kit = effects.kit_with_plan(&effect_plan);
    let fonts = hooks
        .font_book
        .clone()
        .unwrap_or_else(|| crate::fonts::BundledFontBook::shared().clone());
    let texts = crate::playback::SharedTexts::from_shared(&shared, fonts);
    let text_kit = texts.kit(&gpu.queue);
    let transitions = shared.transitions_for_export(pool.clone());
    let transition_kit = transitions.kit();
    let scene_passes =
        crate::render_graph::PersistentScenePasses::new(canvas_format, working, pool.clone());
    let pin = editor_gpu::compositing::pin::PinWarper::with_pool(
        &gpu.device,
        canvas_format,
        pool.clone(),
    );
    let svg_cache = crate::svg_targets::SvgRasterCache::new();
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format: canvas_format,
        project,
        pictures: &picture_of,
        place: &place,
        text: Some(&text_kit),
        lottie: Some(&lottie_frames),
        transitions: Some(&transition_kit),
        effects: Some(&effect_kit),
        pin: Some(&pin),
        video: Some(&kit),
        media_paths: Some(&all_media_paths),
        node_cache: None,
        svg_cache: Some(&svg_cache),
        color,
    };

    let canvas_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
        | wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC;
    let canvas_pooled = pool.take(
        &gpu.device,
        "export rgba canvas",
        size,
        canvas_format,
        canvas_usage,
    );
    let canvas = canvas_pooled.texture();

    let sw_input = video_encoder.as_ref().map(VideoEncoder::sw_input_format);
    let ring = ReadbackTarget::new(
        &gpu.device,
        &pool,
        size,
        canvas_format,
        out_color,
        options,
        alpha_mode,
        sw_input,
    )?;

    if options.codec.is_image_sequence() {
        let first_frame = sequence_frame_path(out, 0, options.codec.default_extension());
        if let Some(parent) = first_frame.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| format!("create sequence dir: {e}"))?;
        }
    }

    struct SwVideoPayload {
        frame: Option<SwVideoFrame>,
        audio: Vec<f32>,
        index: i64,
    }
    type SwEncoderChannel = (
        mpsc::SyncSender<Option<SwVideoPayload>>,
        Arc<AtomicBool>,
        std::thread::JoinHandle<Result<editor_media::encode::EncodeSummary, String>>,
    );
    let mut enc_channel: Option<SwEncoderChannel> = if let Some(mut enc) = video_encoder {
        let (tx, rx) = mpsc::sync_channel::<Option<SwVideoPayload>>(RING_DEPTH);
        let enc_cancel = Arc::new(AtomicBool::new(false));
        let enc_cancel_thread = Arc::clone(&enc_cancel);
        let handle = std::thread::Builder::new()
            .name("export-sw-encode".into())
            .spawn(move || {
                loop {
                    if enc_cancel_thread.load(Ordering::Acquire) {
                        enc.cancel();
                        return Err("export cancelled".to_string());
                    }
                    match rx.recv() {
                        Ok(Some(item)) => {
                            if enc_cancel_thread.load(Ordering::Acquire) {
                                enc.cancel();
                                return Err("export cancelled".to_string());
                            }
                            if let Some(ref frame) = item.frame
                                && let Err(e) = enc.send_sw_frame(frame, size.0, size.1, item.index)
                            {
                                enc.cancel();
                                return Err(e.to_string());
                            }
                            if !item.audio.is_empty()
                                && let Err(e) = enc.send_audio(&item.audio)
                            {
                                enc.cancel();
                                return Err(e.to_string());
                            }
                        }
                        Ok(None) => return enc.finish().map_err(|e| e.to_string()),
                        Err(_) => {
                            enc.cancel();
                            return Err("export cancelled".to_string());
                        }
                    }
                }
            })
            .map_err(|e| format!("spawn software encoder thread: {e}"))?;
        Some((tx, enc_cancel, handle))
    } else {
        None
    };

    let mut seq_pool = if enc_channel.is_none() {
        let frame_bytes = sequence_frame_bytes(size, options.codec, canvas_format);
        Some(SequenceWorkerPool::spawn(size, frame_bytes, alpha_mode)?)
    } else {
        None
    };
    let mut wav_writer = if enc_channel.is_none() && options.audio_codec != ExportAudioCodec::None {
        let wav_path = sequence_audio_sidecar_path(out, options.codec.default_extension());
        let bits = match options.audio_codec {
            ExportAudioCodec::PcmS16Le => 16u16,
            _ => 24u16,
        };
        Some(StreamingWavWriter::new(wav_path, AUDIO_MIX_RATE, 2, bits))
    } else {
        None
    };

    let started = Instant::now();
    let total_frames = (range.end - range.start) as usize;
    let mut done_frames = 0usize;
    let mut in_flight: VecDeque<InFlightReadback> = VecDeque::with_capacity(RING_DEPTH);
    let mut free_slots: VecDeque<usize> = (0..RING_DEPTH).collect();
    let mut pdc_audio = audio_mixer
        .as_ref()
        .map(|m| PdcAudioCompensator::new(m.total_pdc_latency_samples() as usize));
    let mut last_sample_end = ((range.start as u128 * AUDIO_MIX_RATE as u128 * rate.den as u128)
        / rate.num as u128) as u64;
    let is_openexr = matches!(
        options.codec,
        ExportCodec::OpenExrSequence16f | ExportCodec::OpenExrSequence32f
    );
    let seq_ext = options.codec.default_extension();

    let abort_all = |videos: Videos<'_>,
                     ring: &ReadbackTarget,
                     in_flight: VecDeque<InFlightReadback>,
                     enc_channel: &mut Option<SwEncoderChannel>,
                     seq_pool: &mut Option<SequenceWorkerPool>,
                     err_index: Option<usize>,
                     err_msg: String|
     -> String {
        videos.abandon();
        ring.abandon_all(&gpu.device, in_flight);
        drop(videos);
        if let Some(pool_w) = seq_pool.take() {
            return pick_earlier_error(pool_w.cancel_and_join(), err_index, err_msg);
        }
        if let Some((tx, enc_cancel, handle)) = enc_channel.take() {
            enc_cancel.store(true, Ordering::Release);
            drop(tx);
            match handle.join() {
                Ok(Err(e)) if err_msg == "export cancelled" || e != "export cancelled" => e,
                _ => err_msg,
            }
        } else {
            err_msg
        }
    };

    let drain_one = |in_flight: &mut VecDeque<InFlightReadback>,
                     free_slots: &mut VecDeque<usize>,
                     enc_channel: &Option<SwEncoderChannel>,
                     seq_pool: &Option<SequenceWorkerPool>,
                     wav_writer: &mut Option<StreamingWavWriter>,
                     done_frames: &mut usize,
                     progress: &mut dyn FnMut(ExportProgress)|
     -> Result<(), (Option<usize>, String)> {
        let Some(front) = in_flight.pop_front() else {
            return Ok(());
        };
        let slot = front.slot;
        let idx = front.index;
        let audio_chunk = front.audio;
        let extracted = ring
            .finish_slot(
                &gpu.device,
                InFlightReadback {
                    slot,
                    sub: front.sub,
                    index: idx,
                    audio: Vec::new(),
                    rx_primary: front.rx_primary,
                    rx_secondary: front.rx_secondary,
                },
                size,
                options.codec,
                alpha_mode,
                sw_input,
            )
            .map_err(|e| (Some(idx), e))?;
        free_slots.push_back(slot);

        if let Some((tx, _, _)) = enc_channel {
            let ExtractedFrame::SwVideo(sw_frame) = extracted else {
                return Err((Some(idx), "expected software video frame".into()));
            };
            tx.send(Some(SwVideoPayload {
                frame: Some(sw_frame),
                audio: audio_chunk,
                index: idx as i64,
            }))
            .map_err(|_| (None, "encoder thread terminated early".to_string()))?;
        } else {
            if let Some(wav) = wav_writer {
                wav.write_chunk(&audio_chunk).map_err(|e| (Some(idx), e))?;
            }
            if let Some(pool_w) = seq_pool {
                pool_w.send(SeqJob {
                    index: idx,
                    path: sequence_frame_path(out, idx, seq_ext),
                    payload: extracted,
                })?;
            }
        }

        *done_frames += 1;
        let elapsed = started.elapsed();
        let elapsed_secs = elapsed.as_secs_f64();
        let fps = if elapsed_secs > 0.0 {
            *done_frames as f64 / elapsed_secs
        } else {
            0.0
        };
        let eta_ms = if *done_frames > 0 && *done_frames < total_frames && fps > 0.0 {
            Some((((total_frames - *done_frames) as f64 / fps) * 1000.0).round() as u64)
        } else {
            None
        };
        progress(ExportProgress {
            done_frames: *done_frames,
            total_frames,
            fps,
            elapsed_ms: elapsed.as_millis() as u64,
            eta_ms,
        });
        Ok(())
    };

    for (index, n) in range.clone().enumerate() {
        if cancel.load(Ordering::Acquire) {
            return Err(abort_all(
                videos,
                &ring,
                in_flight,
                &mut enc_channel,
                &mut seq_pool,
                None,
                "export cancelled".into(),
            ));
        }
        if let Err(e) = check_gpu_device_lost(gpu) {
            return Err(abort_all(
                videos,
                &ring,
                in_flight,
                &mut enc_channel,
                &mut seq_pool,
                Some(index),
                e,
            ));
        }
        while free_slots.is_empty() {
            if let Err((err_idx, e)) = drain_one(
                &mut in_flight,
                &mut free_slots,
                &enc_channel,
                &seq_pool,
                &mut wav_writer,
                &mut done_frames,
                progress,
            ) {
                return Err(abort_all(
                    videos,
                    &ring,
                    in_flight,
                    &mut enc_channel,
                    &mut seq_pool,
                    err_idx,
                    e,
                ));
            }
        }

        compositor.pool().advance_frame();
        let mut commands = gpu.device.create_command_encoder(&Default::default());
        let placed = match drawer.layers_with_passes(
            &mut commands,
            n,
            size,
            true,
            Default::default(),
            Some(&scene_passes),
        ) {
            Ok((p, _)) => p,
            Err(e) => {
                drop(commands);
                return Err(abort_all(
                    videos,
                    &ring,
                    in_flight,
                    &mut enc_channel,
                    &mut seq_pool,
                    Some(index),
                    format!("frame {n}: {e}"),
                ));
            }
        };
        let layers = match drawer.resolve(&placed) {
            Ok(l) => l,
            Err(e) => {
                drop(commands);
                return Err(abort_all(
                    videos,
                    &ring,
                    in_flight,
                    &mut enc_channel,
                    &mut seq_pool,
                    Some(index),
                    e,
                ));
            }
        };
        let comp_res = if is_openexr && color.is_some() {
            if alpha_mode.preserves_alpha() {
                compositor.encode_picture_layers(&gpu.device, &mut commands, canvas, &layers);
                Ok(())
            } else {
                drawer.composite_over_background(&mut commands, canvas, project.background, &layers)
            }
        } else if alpha_mode.preserves_alpha() {
            composite_transparent_frame(
                &gpu.device,
                &gpu.queue,
                &compositor,
                color,
                &mut commands,
                canvas,
                &layers,
                target,
            )
        } else {
            drawer.composite_frame(&mut commands, canvas, &layers, target)
        };
        drop(layers);
        if let Err(e) = comp_res {
            drop(commands);
            return Err(abort_all(
                videos,
                &ring,
                in_flight,
                &mut enc_channel,
                &mut seq_pool,
                Some(index),
                format!("frame {n}: {e}"),
            ));
        }
        compositor.pool().trim_stale(2);

        let Some(slot) = free_slots.pop_front() else {
            return Err(abort_all(
                videos,
                &ring,
                in_flight,
                &mut enc_channel,
                &mut seq_pool,
                Some(index),
                "readback ring slot missing".into(),
            ));
        };
        ring.encode_copy(&gpu.device, &mut commands, canvas, slot, size);
        let sub = gpu.queue.submit([commands.finish()]);
        texts.after_submit();
        videos.retire(&gpu.queue);
        if (index + 1).is_multiple_of(32) {
            importer.flush();
        }
        let (rx_primary, rx_secondary) = ring.start_map(slot);

        let sample_start =
            ((n as u128 * AUDIO_MIX_RATE as u128 * rate.den as u128) / rate.num as u128) as u64;
        let sample_end = (((n + 1) as u128 * AUDIO_MIX_RATE as u128 * rate.den as u128)
            / rate.num as u128) as u64;
        last_sample_end = sample_end;
        let n_samples = sample_end.saturating_sub(sample_start) as usize;
        let audio_chunk = if let (Some(mixer), Some(pdc)) =
            (audio_mixer.as_mut(), pdc_audio.as_mut())
            && n_samples > 0
        {
            match pdc.mix_compensated(mixer, sample_start, n_samples) {
                Ok(buf) => buf,
                Err(e) => {
                    in_flight.push_back(InFlightReadback {
                        slot,
                        sub,
                        index,
                        audio: Vec::new(),
                        rx_primary,
                        rx_secondary,
                    });
                    return Err(abort_all(
                        videos,
                        &ring,
                        in_flight,
                        &mut enc_channel,
                        &mut seq_pool,
                        Some(index),
                        e,
                    ));
                }
            }
        } else {
            Vec::new()
        };

        in_flight.push_back(InFlightReadback {
            slot,
            sub,
            index,
            audio: audio_chunk,
            rx_primary,
            rx_secondary,
        });
        let _ = gpu.device.poll(wgpu::PollType::Poll);
    }

    while !in_flight.is_empty() {
        if cancel.load(Ordering::Acquire) {
            return Err(abort_all(
                videos,
                &ring,
                in_flight,
                &mut enc_channel,
                &mut seq_pool,
                None,
                "export cancelled".into(),
            ));
        }
        if let Err((err_idx, e)) = drain_one(
            &mut in_flight,
            &mut free_slots,
            &enc_channel,
            &seq_pool,
            &mut wav_writer,
            &mut done_frames,
            progress,
        ) {
            return Err(abort_all(
                videos,
                &ring,
                in_flight,
                &mut enc_channel,
                &mut seq_pool,
                err_idx,
                e,
            ));
        }
    }

    drop(videos);
    importer.flush();

    if cancel.load(Ordering::Acquire) {
        if let Some(pool_w) = seq_pool.take() {
            let _ = pool_w.cancel_and_join();
        }
        if let Some((tx, enc_cancel, handle)) = enc_channel.take() {
            enc_cancel.store(true, Ordering::Release);
            drop(tx);
            let _ = handle.join();
        }
        return Err("export cancelled".into());
    }

    let trailing_audio =
        if let (Some(mixer), Some(pdc)) = (audio_mixer.as_mut(), pdc_audio.as_mut()) {
            match pdc.flush_tail(mixer, last_sample_end) {
                Ok(buf) => buf,
                Err(e) => {
                    if let Some(pool_w) = seq_pool.take() {
                        let _ = pool_w.cancel_and_join();
                    }
                    if let Some((tx, enc_cancel, handle)) = enc_channel.take() {
                        enc_cancel.store(true, Ordering::Release);
                        drop(tx);
                        let _ = handle.join();
                    }
                    return Err(e);
                }
            }
        } else {
            Vec::new()
        };

    if let Some((tx, _, handle)) = enc_channel.take() {
        if !trailing_audio.is_empty() {
            let _ = tx.send(Some(SwVideoPayload {
                frame: None,
                audio: trailing_audio,
                index: total_frames as i64,
            }));
        }
        let _ = tx.send(None);
        drop(tx);
        let encode_summary = handle
            .join()
            .map_err(|_| "software encoder thread panicked".to_string())??;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        return Ok(ExportSummary {
            path: encode_summary.path,
            frames: done_frames,
            size,
            bytes: encode_summary.bytes,
            audio_samples: encode_summary.audio_samples,
            elapsed_ms,
            codec: options.codec,
            audio_codec: options.audio_codec,
            loudness: audio_mixer.as_ref().map(AudioMixer::loudness),
            working_format: working,
        });
    }

    let mut seq_bytes = 0u64;
    if let Some(pool_w) = seq_pool.take() {
        let (written_bytes, _) = pool_w.finish()?;
        seq_bytes = seq_bytes.saturating_add(written_bytes);
    }
    let mut audio_samples = 0i64;
    if let Some(mut wav) = wav_writer.take() {
        if !trailing_audio.is_empty() {
            wav.write_chunk(&trailing_audio)?;
        }
        let (wav_bytes, samples) = wav.finish()?;
        seq_bytes = seq_bytes.saturating_add(wav_bytes);
        audio_samples = samples;
    }

    let elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(ExportSummary {
        path: out.to_path_buf(),
        frames: done_frames,
        size,
        bytes: seq_bytes,
        audio_samples,
        elapsed_ms,
        codec: options.codec,
        audio_codec: options.audio_codec,
        loudness: audio_mixer.as_ref().map(AudioMixer::loudness),
        working_format: working,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abort_prefers_lower_index_sequence_worker_error() {
        assert_eq!(
            pick_earlier_error(Some((1, "frame 1".into())), Some(4), "frame 4".into()),
            "frame 1"
        );
        assert_eq!(
            pick_earlier_error(Some((5, "frame 5".into())), Some(4), "frame 4".into()),
            "frame 4"
        );
        assert_eq!(
            pick_earlier_error(Some((2, "frame 2".into())), None, "export cancelled".into()),
            "frame 2"
        );
        assert_eq!(
            pick_earlier_error(None, Some(4), "frame 4".into()),
            "frame 4"
        );
    }
}
