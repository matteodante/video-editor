#[path = "video_reverse_gop.rs"]
mod reverse_gop;

pub(super) use reverse_gop::{BackwardGopOutcome, ReverseGopCache};

use super::{
    CacheEntry, Held, PrewarmedStream, Stream, VideoFrame, Videos, preview_reduction_factor,
};
use crate::color_kit::Signal;
use crate::source::{
    Advance, Forward, Frame, Policy, backend_for, import, open_at_with_surface_cap_cancelable,
};
use editor_gpu::color::Conversion;
use editor_gpu::compositing::Picture;
use editor_gpu::interop::FrameLease;
use editor_media::decode::Backend;
use editor_types::FrameInfo;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

const MAX_PARALLEL_DECODE_BATCH: usize = 4;

#[derive(Clone, Debug)]
pub struct PrefetchLayer {
    pub layer_id: String,
    pub cache_key: String,
    pub path: PathBuf,
    pub seconds: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefetchOutcome {
    Done,
    Cancelled,
}

enum DecodeWork {
    Existing { forward: Forward, has_held: bool },
    Prewarmed(PrewarmedStream),
    Open,
}

enum DecodeResult {
    Decoded(Frame),
    Same,
    Nothing,
    Cancelled,
    Failed,
}

struct PreparedJob {
    stream_key: String,
    cache_key: String,
    path: PathBuf,
    seconds: f64,
    work: DecodeWork,
    held: Option<Held>,
    before: Option<Held>,
}

struct FinishedJob {
    stream_key: String,
    cache_key: String,
    path: PathBuf,
    seconds: f64,
    forward: Option<Forward>,
    held: Option<Held>,
    before: Option<Held>,
    result: DecodeResult,
    opened_or_prewarmed: bool,
}

fn advance_or_retry(
    forward: &mut Forward,
    seconds: f64,
    fallback: Option<Frame>,
    allow_same: bool,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> DecodeResult {
    match forward.advance_cancelable(seconds, is_cancelled) {
        Ok(Advance::New(frame)) => DecodeResult::Decoded(frame),
        Ok(Advance::Same) => {
            if allow_same {
                DecodeResult::Same
            } else if let Some(frame) = fallback {
                DecodeResult::Decoded(frame)
            } else {
                forward.forget();
                match forward.advance_cancelable(seconds, is_cancelled) {
                    Ok(Advance::New(frame)) => DecodeResult::Decoded(frame),
                    Ok(Advance::Nothing) => DecodeResult::Nothing,
                    Ok(Advance::Cancelled) => DecodeResult::Cancelled,
                    Ok(Advance::Same) | Err(_) => DecodeResult::Failed,
                }
            }
        }
        Ok(Advance::Nothing) => DecodeResult::Nothing,
        Ok(Advance::Cancelled) => DecodeResult::Cancelled,
        Err(_) => DecodeResult::Failed,
    }
}

fn run_decode_job(
    work: DecodeWork,
    path: &std::path::Path,
    seconds: f64,
    backend: Backend,
    policy: Policy,
    surface_cap: usize,
    is_cancelled: &(dyn Fn() -> bool + Sync),
) -> (Option<Forward>, DecodeResult, bool) {
    if is_cancelled() {
        return match work {
            DecodeWork::Existing { forward, .. } => (Some(forward), DecodeResult::Cancelled, false),
            DecodeWork::Prewarmed(mut pre) => {
                pre.forward.forget();
                (Some(pre.forward), DecodeResult::Cancelled, true)
            }
            DecodeWork::Open => (None, DecodeResult::Cancelled, true),
        };
    }
    match work {
        DecodeWork::Existing {
            mut forward,
            has_held,
        } => {
            let res = advance_or_retry(&mut forward, seconds, None, has_held, is_cancelled);
            (Some(forward), res, false)
        }
        DecodeWork::Prewarmed(prewarmed) => {
            let ahead_pts = prewarmed.forward.ahead_pts_seconds();
            let mut forward = prewarmed.forward;
            let mut fallback: Option<Frame> = None;
            if let Some(frame) = prewarmed.first_frame {
                let from = frame.info().pts as f64 * frame.info().time_base.as_f64();
                let matches_start = (prewarmed.start_seconds - seconds).abs() <= 1e-4
                    || (from <= seconds + 1e-4
                        && ahead_pts.is_some_and(|next_pts| seconds + 1e-4 < next_pts));
                if matches_start {
                    return (Some(forward), DecodeResult::Decoded(frame), true);
                }
                if seconds + 1e-4 < from {
                    forward.forget();
                } else {
                    fallback = Some(frame);
                }
            }
            let res = advance_or_retry(&mut forward, seconds, fallback, false, is_cancelled);
            (Some(forward), res, true)
        }
        DecodeWork::Open => {
            match open_at_with_surface_cap_cancelable(
                backend,
                path,
                policy,
                seconds,
                surface_cap,
                is_cancelled,
            ) {
                Ok(Some((forward, Some(frame)))) => {
                    (Some(forward), DecodeResult::Decoded(frame), true)
                }
                Ok(Some((forward, None))) => (Some(forward), DecodeResult::Nothing, true),
                Ok(None) => (None, DecodeResult::Cancelled, true),
                Err(_) => (None, DecodeResult::Failed, true),
            }
        }
    }
}

pub(super) struct ImportedFrame {
    pub frame: VideoFrame,
    pub drop_prev: Option<Held>,
    pub drop_before: Option<Held>,
    pub from: f64,
    pub until: f64,
    pub source_size: (u32, u32),
    pub reduction: u32,
    pub texture: Rc<wgpu::Texture>,
}

pub(super) struct ConvertedFrame {
    pub(super) frame: VideoFrame,
    pub(super) texture: Rc<wgpu::Texture>,
    pub(super) lease: FrameLease,
    pub(super) from: f64,
    pub(super) source_size: (u32, u32),
    pub(super) reduction: u32,
}

pub(super) enum DecodeSource<'b> {
    Frame(Frame),
    Planes(FrameInfo, &'b [Vec<u8>; 2]),
}

impl Videos<'_> {
    pub(super) fn effective_reduction(&self, source: (u32, u32), cache_key: &str) -> u32 {
        if cache_key.starts_with("shadow:") && cache_key.ends_with(":stacked-alpha") {
            return 1;
        }
        let Some((pw, ph)) = self.preview_size else {
            return 1;
        };
        let target = self
            .play_target_sizes
            .borrow()
            .get(cache_key)
            .copied()
            .map(|(lw, lh)| (lw.clamp(1, pw), lh.clamp(1, ph)))
            .unwrap_or((pw, ph));
        preview_reduction_factor(source, target)
    }

    pub(super) fn record_requested_seconds(&self, cache_key: &str, seconds: f64) -> Option<f64> {
        self.last_requested_seconds
            .borrow_mut()
            .insert(cache_key.to_owned(), seconds)
    }

    pub(super) fn try_reuse_held_or_adopt(
        &self,
        streams: &mut HashMap<String, Stream>,
        cache_key: &str,
        key: &str,
        seconds: f64,
        tick: u64,
    ) -> Option<VideoFrame> {
        let prefix = format!("{cache_key}\u{0}");
        for (k, s) in streams.iter_mut() {
            if !k.starts_with(&prefix) {
                continue;
            }
            if let Some(h) = s.held.as_ref()
                && seconds + 1e-4 >= h.from
                && seconds + 1e-4 < h.until
                && h.reduction <= self.effective_reduction(h.source_size, cache_key)
            {
                s.last_used = tick;
                self.cache_hits.set(self.cache_hits.get() + 1);
                return Some(h.frame.clone());
            }
        }
        if !streams.contains_key(key)
            && let Some(adopted) = self.take_adoptable_stream(streams, &prefix, seconds)
        {
            streams.insert(key.to_owned(), adopted);
        }
        None
    }

    fn take_adoptable_stream(
        &self,
        streams: &mut HashMap<String, Stream>,
        prefix: &str,
        seconds: f64,
    ) -> Option<Stream> {
        let ceiling = self.decoder_hard_ceiling();
        let budget_units = self.decoder_budget_units();
        let used_units: usize = streams.values().map(|s| s.slot_weight).sum();
        let prev_mark = self.retire_marks.borrow().back().copied().unwrap_or(0);
        let best_key = streams
            .iter()
            .filter(|(k, s)| {
                let at_cap = streams.len() >= ceiling || used_units + s.slot_weight > budget_units;
                k.starts_with(prefix)
                    && !s.held.as_ref().is_some_and(|h| h.fresh)
                    && (at_cap || s.last_used < prev_mark)
                    && s.forward.is_forward_reachable(seconds)
            })
            .max_by(|(_, a), (_, b)| {
                a.forward
                    .asked()
                    .unwrap_or(f64::NEG_INFINITY)
                    .total_cmp(&b.forward.asked().unwrap_or(f64::NEG_INFINITY))
            })
            .map(|(k, _)| k.clone())?;
        streams.remove(&best_key)
    }

    pub fn has_cached(&self, media_id: &str, seconds: f64) -> bool {
        if self.max_cache_bytes > 0 {
            let mut cache = self.frame_cache.borrow_mut();
            if let Some(entry) = cache.iter_mut().find(|e| {
                e.media_id == media_id
                    && seconds + 1e-4 >= e.from
                    && seconds + 1e-4 < e.until
                    && e.reduction <= self.effective_reduction(e.source_size, media_id)
            }) {
                entry.last_used = self.next_tick();
                return true;
            }
        }
        self.reverse_gop_has(media_id, seconds)
    }

    pub(super) fn convert_to_texture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        cache_key: &str,
        source: DecodeSource<'_>,
    ) -> Result<ConvertedFrame, String> {
        let info = match &source {
            DecodeSource::Frame(f) => *f.info(),
            DecodeSource::Planes(info, _) => *info,
        };
        let from = info.pts as f64 * info.time_base.as_f64();
        let signal = self.signal_of(info.color.transfer);
        let mut conversion = match signal {
            Signal::Sdr => (self.convert)(info.format, info.color),
            Signal::Pq | Signal::Hlg => {
                Conversion::source_codes(info.format, info.color).map_err(|e| e.to_string())
            }
        }
        .map_err(|e| format!("the media `{cache_key}`: {e}"))?;
        conversion.stacked_alpha =
            cache_key.starts_with("shadow:") && cache_key.ends_with(":stacked-alpha");
        let lease = match source {
            DecodeSource::Frame(decoded) => import(self.importer, self.device, self.queue, decoded),
            DecodeSource::Planes(info, planes) => self
                .importer
                .upload(self.device, self.queue, planes, info)
                .map_err(|e| e.to_string()),
        }
        .map_err(|e| format!("the media `{cache_key}`: {e}"))?;
        let source_size = (info.width, info.height);
        let factor = if conversion.stacked_alpha {
            1
        } else {
            self.effective_reduction(source_size, cache_key)
        };
        let take_tex = |w: u32, h: u32| {
            let mut pool = self.pool.borrow_mut();
            let reused = pool
                .iter()
                .position(|t| t.width() == w && t.height() == h)
                .map(|i| pool.swap_remove(i));
            Rc::new(reused.unwrap_or_else(|| self.make_linear_texture(&info, w, h)))
        };
        let (mut out_w, mut out_h, mut actual_factor) =
            (info.width / factor, info.height / factor, factor);
        let candidate = take_tex(out_w, out_h);
        let texture = if factor > 1
            && self
                .to_code
                .borrow()
                .encode_reduced(
                    self.device,
                    encoder,
                    &lease.planes,
                    &conversion,
                    &candidate,
                    factor,
                )
                .is_ok()
        {
            candidate
        } else {
            let target = if factor > 1 {
                self.recycle_texture(candidate);
                out_w = info.width;
                out_h = info.height;
                actual_factor = 1;
                take_tex(out_w, out_h)
            } else {
                candidate
            };
            self.to_code
                .borrow()
                .encode(self.device, encoder, &lease.planes, &conversion, &target);
            target
        };
        let picture = Picture::from_view(texture.create_view(&Default::default()))
            .with_stream_transfer(info.color.transfer);
        let frame = VideoFrame {
            picture: Rc::new(picture),
            size: (out_w, out_h),
            texture: Some(texture.clone()),
            offline: false,
            signal,
        };
        Ok(ConvertedFrame {
            frame,
            texture,
            lease,
            from,
            source_size,
            reduction: actual_factor,
        })
    }

    pub(super) fn import_and_store_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        stream: &mut Stream,
        cache_key: &str,
        decoded: Frame,
    ) -> Result<ImportedFrame, String> {
        let next_pts = stream.forward.ahead_pts_seconds();
        let conv = self.convert_to_texture(encoder, cache_key, DecodeSource::Frame(decoded))?;
        self.pending.borrow_mut().push(conv.lease);
        let until = match next_pts {
            Some(pts) if pts > conv.from => pts,
            _ => conv.from + 2e-4,
        };
        let replaced = stream.held.replace(Held {
            frame: conv.frame.clone(),
            from: conv.from,
            until,
            source_size: conv.source_size,
            reduction: conv.reduction,
            fresh: true,
            texture: conv.texture.clone(),
        });
        let (keep, drop_prev, drop_before) = if self.retain_previous {
            match replaced {
                Some(old) if old.from < conv.from => (Some(old), stream.before.take(), None),
                other => (stream.before.take(), other, None),
            }
        } else {
            (None, replaced, stream.before.take())
        };
        stream.before = keep;
        Ok(ImportedFrame {
            frame: conv.frame,
            drop_prev,
            drop_before,
            from: conv.from,
            until,
            source_size: conv.source_size,
            reduction: conv.reduction,
            texture: conv.texture,
        })
    }

    fn is_backward_prefetch_layer(&self, stream_key: &str, seconds: f64) -> bool {
        if self.reverse_gop_budget() == 0 {
            return false;
        }
        let prev_req = self
            .last_requested_seconds
            .borrow()
            .get(stream_key)
            .copied();
        let stream_back = self
            .decoders
            .borrow()
            .get(stream_key)
            .is_some_and(|s| s.forward.is_backward_step(seconds));
        stream_back || prev_req.is_some_and(|p| seconds + 1e-4 < p && p - seconds <= 5.0)
    }

    /// Decodes active uncached video layers for one frame (in parallel when 2+ layers need decoding)
    /// and imports their pictures onto `encoder` before scene evaluation. Checks `is_cancelled`
    /// cooperatively across all worker threads and leaves decoder/cache state consistent on cancel.
    pub fn prefetch_layers(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        layers: &[PrefetchLayer],
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> PrefetchOutcome {
        if is_cancelled() {
            return PrefetchOutcome::Cancelled;
        }
        let Ok(backend) = backend_for(self.importer) else {
            return PrefetchOutcome::Done;
        };
        let max_batch = self.max_decoders.clamp(1, MAX_PARALLEL_DECODE_BATCH);
        let mut seen_streams = HashSet::new();
        let mut seen_samples = HashSet::new();
        let mut filtered: Vec<&PrefetchLayer> = Vec::new();
        for layer in layers {
            if self.is_offline(&layer.cache_key) {
                continue;
            }
            let stream_key = format!("{}\u{0}{}", layer.cache_key, layer.layer_id);
            if self.has_cached(&layer.cache_key, layer.seconds) {
                self.record_requested_seconds(&stream_key, layer.seconds);
                continue;
            }
            let sample_key = (&layer.cache_key, layer.seconds.to_bits());
            if !seen_samples.insert(sample_key) || !seen_streams.insert(stream_key.clone()) {
                continue;
            }
            if self.is_backward_prefetch_layer(&stream_key, layer.seconds)
                && self.decoders.borrow().contains_key(&stream_key)
            {
                let tick = self.next_tick();
                self.record_requested_seconds(&stream_key, layer.seconds);
                let mut streams = self.decoders.borrow_mut();
                if let Some(stream) = streams.get_mut(&stream_key) {
                    stream.last_used = tick;
                    match self.decode_backward_gop_cancelable(
                        encoder,
                        stream,
                        &layer.cache_key,
                        layer.seconds,
                        is_cancelled,
                    ) {
                        Ok(BackwardGopOutcome::Cancelled) => return PrefetchOutcome::Cancelled,
                        Ok(_) => continue,
                        Err(_) => stream.forward.forget(),
                    }
                }
                continue;
            }
            filtered.push(layer);
        }
        if filtered.is_empty() {
            return PrefetchOutcome::Done;
        }

        for chunk in filtered.chunks(max_batch) {
            if is_cancelled() {
                return PrefetchOutcome::Cancelled;
            }
            let tick = self.next_tick();
            let mut prepared: Vec<PreparedJob> = Vec::with_capacity(chunk.len());
            {
                let mut streams = self.decoders.borrow_mut();
                for layer in chunk {
                    let stream_key = format!("{}\u{0}{}", layer.cache_key, layer.layer_id);
                    let prefix = format!("{}\u{0}", layer.cache_key);
                    let (work, held, before) = if let Some(stream) =
                        streams.remove(&stream_key).or_else(|| {
                            self.take_adoptable_stream(&mut streams, &prefix, layer.seconds)
                        }) {
                        let has_held = stream.held.is_some();
                        (
                            DecodeWork::Existing {
                                forward: stream.forward,
                                has_held,
                            },
                            stream.held,
                            stream.before,
                        )
                    } else if let Some(prewarmed) =
                        self.take_prewarmed_now(&stream_key, Some(&layer.path))
                    {
                        self.prewarm_hits.set(self.prewarm_hits.get() + 1);
                        (DecodeWork::Prewarmed(prewarmed), None, None)
                    } else {
                        (DecodeWork::Open, None, None)
                    };
                    prepared.push(PreparedJob {
                        stream_key,
                        cache_key: layer.cache_key.clone(),
                        path: layer.path.clone(),
                        seconds: layer.seconds,
                        work,
                        held,
                        before,
                    });
                }
                let incoming_units: usize = prepared
                    .iter()
                    .map(|job| match &job.work {
                        DecodeWork::Existing { forward, .. } => {
                            self.stream_slot_weight(forward.decoder().dimensions())
                        }
                        DecodeWork::Prewarmed(pre) => {
                            self.stream_slot_weight(pre.forward.decoder().dimensions())
                        }
                        DecodeWork::Open => {
                            self.expected_slot_weight(Some(&job.path), &job.cache_key, &streams)
                        }
                    })
                    .sum();
                self.evict_decoders_to_budget(&mut streams, prepared.len(), incoming_units);
            }

            let policy = self.policy;
            let surface_cap = self.decoder_surface_cap;
            let mut local_meta = Vec::with_capacity(prepared.len());
            let mut worker_inputs = Vec::with_capacity(prepared.len());
            for job in prepared {
                local_meta.push((
                    job.stream_key,
                    job.cache_key,
                    job.path.clone(),
                    job.seconds,
                    job.held,
                    job.before,
                ));
                worker_inputs.push((job.work, job.path, job.seconds));
            }
            let raw_results: Vec<(Option<Forward>, DecodeResult, bool)> =
                if worker_inputs.len() <= 1 {
                    worker_inputs
                        .into_iter()
                        .map(|(work, path, seconds)| {
                            run_decode_job(
                                work,
                                &path,
                                seconds,
                                backend.clone(),
                                policy,
                                surface_cap,
                                is_cancelled,
                            )
                        })
                        .collect()
                } else {
                    std::thread::scope(|scope| {
                        let mut iter = worker_inputs.into_iter();
                        let Some((first_work, first_path, first_sec)) = iter.next() else {
                            return Vec::new();
                        };
                        let handles: Vec<_> = iter
                            .map(|(work, path, seconds)| {
                                let b = backend.clone();
                                scope.spawn(move || {
                                    run_decode_job(
                                        work,
                                        &path,
                                        seconds,
                                        b,
                                        policy,
                                        surface_cap,
                                        is_cancelled,
                                    )
                                })
                            })
                            .collect();
                        let first_res = run_decode_job(
                            first_work,
                            &first_path,
                            first_sec,
                            backend.clone(),
                            policy,
                            surface_cap,
                            is_cancelled,
                        );
                        let mut out = Vec::with_capacity(handles.len() + 1);
                        out.push(first_res);
                        for handle in handles {
                            out.push(handle.join().unwrap_or((None, DecodeResult::Failed, false)));
                        }
                        out
                    })
                };
            let finished: Vec<FinishedJob> = local_meta
                .into_iter()
                .zip(raw_results)
                .map(
                    |(
                        (stream_key, cache_key, path, seconds, held, before),
                        (forward, result, opened_or_prewarmed),
                    )| FinishedJob {
                        stream_key,
                        cache_key,
                        path,
                        seconds,
                        forward,
                        held,
                        before,
                        result,
                        opened_or_prewarmed,
                    },
                )
                .collect();

            let any_cancelled = is_cancelled()
                || finished
                    .iter()
                    .any(|f| matches!(f.result, DecodeResult::Cancelled));

            if any_cancelled {
                let mut streams = self.decoders.borrow_mut();
                for mut job in finished {
                    let keep_cursor =
                        !job.opened_or_prewarmed && matches!(job.result, DecodeResult::Same);
                    drop(job.result);
                    if let Some(mut forward) = job.forward {
                        if !keep_cursor {
                            forward.forget();
                        }
                        let slot_weight = self.record_stream_weight(&forward, Some(&job.path));
                        self.evict_decoders_to_budget(&mut streams, 1, slot_weight);
                        streams.insert(
                            job.stream_key,
                            Stream {
                                forward,
                                held: job.held,
                                before: job.before,
                                last_used: tick,
                                slot_weight,
                            },
                        );
                    } else {
                        for h in [job.held.take(), job.before.take()].into_iter().flatten() {
                            self.recycle_held(h);
                        }
                    }
                }
                return PrefetchOutcome::Cancelled;
            }

            let mut to_cache = Vec::new();
            let mut to_recycle: Vec<Held> = Vec::new();
            {
                let mut streams = self.decoders.borrow_mut();
                for mut job in finished {
                    let Some(forward) = job.forward else {
                        for h in [job.held.take(), job.before.take()].into_iter().flatten() {
                            to_recycle.push(h);
                        }
                        continue;
                    };
                    let slot_weight = self.record_stream_weight(&forward, Some(&job.path));
                    self.evict_decoders_to_budget(&mut streams, 1, slot_weight);
                    let mut stream = Stream {
                        forward,
                        held: job.held,
                        before: job.before,
                        last_used: tick,
                        slot_weight,
                    };
                    match job.result {
                        DecodeResult::Decoded(decoded) => {
                            match self.import_and_store_frame(
                                encoder,
                                &mut stream,
                                &job.cache_key,
                                decoded,
                            ) {
                                Ok(imported) => {
                                    self.record_requested_seconds(&job.stream_key, job.seconds);
                                    if let Some(h) = imported.drop_prev {
                                        to_recycle.push(h);
                                    }
                                    if let Some(h) = imported.drop_before {
                                        to_recycle.push(h);
                                    }
                                    to_cache.push((
                                        job.cache_key,
                                        imported.from,
                                        imported.until,
                                        imported.source_size,
                                        imported.reduction,
                                        imported.frame,
                                        imported.texture,
                                    ));
                                }
                                Err(_) => stream.forward.forget(),
                            }
                        }
                        DecodeResult::Same => {
                            self.record_requested_seconds(&job.stream_key, job.seconds);
                        }
                        _ => {}
                    }
                    streams.insert(job.stream_key, stream);
                }
            }
            for old in to_recycle {
                self.recycle_held(old);
            }
            for (cache_key, from, until, source_size, reduction, frame, texture) in to_cache {
                self.cache_insert_entry(
                    &cache_key,
                    CacheEntry {
                        from,
                        until,
                        source_size,
                        reduction,
                        fresh: true,
                        frame: &frame,
                        texture: &texture,
                    },
                );
            }
        }
        PrefetchOutcome::Done
    }
}
