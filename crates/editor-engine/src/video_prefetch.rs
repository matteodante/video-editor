use super::{Held, PrewarmedStream, Stream, VideoFrame, Videos, preview_reduction_factor};
use crate::color_kit::Signal;
use crate::source::{
    Advance, Forward, Frame, Policy, backend_for, import, open_at_with_surface_cap_cancelable,
};
use editor_gpu::color::Conversion;
use editor_gpu::compositing::Picture;
use editor_media::decode::Backend;
use std::cell::RefCell;
use std::collections::HashSet;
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
    forward: Option<Forward>,
    held: Option<Held>,
    before: Option<Held>,
    result: DecodeResult,
    opened_or_prewarmed: bool,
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
            let res = match forward.advance_cancelable(seconds, is_cancelled) {
                Ok(Advance::New(frame)) => DecodeResult::Decoded(frame),
                Ok(Advance::Same) => {
                    if has_held {
                        DecodeResult::Same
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
            };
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
            let res = match forward.advance_cancelable(seconds, is_cancelled) {
                Ok(Advance::New(frame)) => DecodeResult::Decoded(frame),
                Ok(Advance::Same) => match fallback {
                    Some(frame) => DecodeResult::Decoded(frame),
                    None => {
                        forward.forget();
                        match forward.advance_cancelable(seconds, is_cancelled) {
                            Ok(Advance::New(frame)) => DecodeResult::Decoded(frame),
                            Ok(Advance::Nothing) => DecodeResult::Nothing,
                            Ok(Advance::Cancelled) => DecodeResult::Cancelled,
                            Ok(Advance::Same) | Err(_) => DecodeResult::Failed,
                        }
                    }
                },
                Ok(Advance::Nothing) => DecodeResult::Nothing,
                Ok(Advance::Cancelled) => DecodeResult::Cancelled,
                Err(_) => DecodeResult::Failed,
            };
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
    pub texture: Rc<wgpu::Texture>,
}

impl Videos<'_> {
    pub fn is_offline(&self, media_id: &str) -> bool {
        self.offline.borrow().contains(media_id)
    }

    pub fn has_cached(&self, media_id: &str, seconds: f64) -> bool {
        if self.max_cache_bytes == 0 {
            return false;
        }
        let mut cache = self.frame_cache.borrow_mut();
        if let Some(entry) = cache.iter_mut().find(|e| {
            e.media_id == media_id && seconds + 1e-4 >= e.from && seconds + 1e-4 < e.until
        }) {
            entry.last_used = self.next_tick();
            true
        } else {
            false
        }
    }

    pub(super) fn import_and_store_frame(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        stream: &mut Stream,
        cache_key: &str,
        decoded: Frame,
    ) -> Result<ImportedFrame, String> {
        let next_pts = stream.forward.ahead_pts_seconds();
        let info = *decoded.info();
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
        let lease = import(self.importer, self.device, self.queue, decoded)
            .map_err(|e| format!("the media `{cache_key}`: {e}"))?;
        // The two halves of a stacked patch must stay aligned to native pixels.
        let factor = self
            .preview_size
            .filter(|_| !conversion.stacked_alpha)
            .map_or(1, |p| {
                preview_reduction_factor((info.width, info.height), p)
            });
        let (mut out_w, mut out_h) = (info.width / factor, info.height / factor);
        let reused_for = |pool: &RefCell<Vec<wgpu::Texture>>, w: u32, h: u32| {
            let mut pool = pool.borrow_mut();
            pool.iter()
                .position(|t| t.width() == w && t.height() == h)
                .map(|i| pool.swap_remove(i))
        };
        let candidate = Rc::new(
            reused_for(&self.pool, out_w, out_h)
                .unwrap_or_else(|| self.make_linear_texture(&info, out_w, out_h)),
        );
        let texture = if factor > 1 {
            if self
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
                self.recycle_texture(candidate);
                out_w = info.width;
                out_h = info.height;
                let full = Rc::new(
                    reused_for(&self.pool, out_w, out_h)
                        .unwrap_or_else(|| self.make_linear_texture(&info, out_w, out_h)),
                );
                self.to_code.borrow().encode(
                    self.device,
                    encoder,
                    &lease.planes,
                    &conversion,
                    &full,
                );
                full
            }
        } else {
            self.to_code.borrow().encode(
                self.device,
                encoder,
                &lease.planes,
                &conversion,
                &candidate,
            );
            candidate
        };
        self.pending.borrow_mut().push(lease);

        let picture = Picture::from_view(texture.create_view(&Default::default()))
            .with_stream_transfer(info.color.transfer);
        let frame = VideoFrame {
            picture: Rc::new(picture),
            size: (out_w, out_h),
            texture: Some(texture.clone()),
            offline: false,
            signal,
        };
        let until = match next_pts {
            Some(pts) if pts > from => pts,
            _ => from + 2e-4,
        };
        let replaced = stream.held.replace(Held {
            frame: frame.clone(),
            from,
            fresh: true,
            texture: texture.clone(),
        });
        let (keep, drop_prev, drop_before) = if self.retain_previous {
            match replaced {
                Some(old) if old.from < from => (Some(old), stream.before.take(), None),
                other => (stream.before.take(), other, None),
            }
        } else {
            (None, replaced, stream.before.take())
        };
        stream.before = keep;
        Ok(ImportedFrame {
            frame,
            drop_prev,
            drop_before,
            from,
            until,
            texture,
        })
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
            if self.is_offline(&layer.cache_key) || self.has_cached(&layer.cache_key, layer.seconds)
            {
                continue;
            }
            let sample_key = (&layer.cache_key, layer.seconds.to_bits());
            if !seen_samples.insert(sample_key) {
                continue;
            }
            let stream_key = format!("{}\u{0}{}", layer.cache_key, layer.layer_id);
            if !seen_streams.insert(stream_key) {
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
                    if let Some(stream) = streams.remove(&stream_key) {
                        let has_held = stream.held.is_some();
                        prepared.push(PreparedJob {
                            stream_key,
                            cache_key: layer.cache_key.clone(),
                            path: layer.path.clone(),
                            seconds: layer.seconds,
                            work: DecodeWork::Existing {
                                forward: stream.forward,
                                has_held,
                            },
                            held: stream.held,
                            before: stream.before,
                        });
                    } else if let Some(prewarmed) =
                        self.take_prewarmed_now(&stream_key, Some(&layer.path))
                    {
                        self.prewarm_hits.set(self.prewarm_hits.get() + 1);
                        prepared.push(PreparedJob {
                            stream_key,
                            cache_key: layer.cache_key.clone(),
                            path: layer.path.clone(),
                            seconds: layer.seconds,
                            work: DecodeWork::Prewarmed(prewarmed),
                            held: None,
                            before: None,
                        });
                    } else {
                        prepared.push(PreparedJob {
                            stream_key,
                            cache_key: layer.cache_key.clone(),
                            path: layer.path.clone(),
                            seconds: layer.seconds,
                            work: DecodeWork::Open,
                            held: None,
                            before: None,
                        });
                    }
                }
                while streams.len() + prepared.len() > self.max_decoders {
                    let Some(lru_key) = streams
                        .iter()
                        .min_by_key(|(_, s)| s.last_used)
                        .map(|(k, _)| k.clone())
                    else {
                        break;
                    };
                    if let Some(evicted) = streams.remove(&lru_key) {
                        self.close_stream(evicted);
                    }
                }
            }

            let policy = self.policy;
            let surface_cap = self.decoder_surface_cap;
            let finished: Vec<FinishedJob> = if prepared.len() == 1 {
                let Some(job) = prepared.into_iter().next() else {
                    continue;
                };
                let (forward, result, opened_or_prewarmed) = run_decode_job(
                    job.work,
                    &job.path,
                    job.seconds,
                    backend.clone(),
                    policy,
                    surface_cap,
                    is_cancelled,
                );
                vec![FinishedJob {
                    stream_key: job.stream_key,
                    cache_key: job.cache_key,
                    forward,
                    held: job.held,
                    before: job.before,
                    result,
                    opened_or_prewarmed,
                }]
            } else {
                // Split into Send-only worker inputs while keeping `!Send` held GPU textures on this thread.
                let mut local_meta = Vec::with_capacity(prepared.len());
                let mut worker_inputs = Vec::with_capacity(prepared.len());
                for job in prepared {
                    local_meta.push((job.stream_key, job.cache_key, job.held, job.before));
                    worker_inputs.push((job.work, job.path, job.seconds));
                }
                let raw_results: Vec<(Option<Forward>, DecodeResult, bool)> =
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
                            match handle.join() {
                                Ok(res) => out.push(res),
                                Err(_) => out.push((None, DecodeResult::Failed, false)),
                            }
                        }
                        out
                    });
                local_meta
                    .into_iter()
                    .zip(raw_results)
                    .map(
                        |(
                            (stream_key, cache_key, held, before),
                            (forward, result, opened_or_prewarmed),
                        )| {
                            FinishedJob {
                                stream_key,
                                cache_key,
                                forward,
                                held,
                                before,
                                result,
                                opened_or_prewarmed,
                            }
                        },
                    )
                    .collect()
            };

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
                        streams.insert(
                            job.stream_key,
                            Stream {
                                forward,
                                held: job.held,
                                before: job.before,
                                last_used: tick,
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

            let mut to_cache: Vec<(String, f64, f64, VideoFrame, Rc<wgpu::Texture>)> = Vec::new();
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
                    let mut stream = Stream {
                        forward,
                        held: job.held,
                        before: job.before,
                        last_used: tick,
                    };
                    if let DecodeResult::Decoded(decoded) = job.result {
                        match self.import_and_store_frame(
                            encoder,
                            &mut stream,
                            &job.cache_key,
                            decoded,
                        ) {
                            Ok(imported) => {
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
                                    imported.frame,
                                    imported.texture,
                                ));
                            }
                            Err(_) => {
                                stream.forward.forget();
                            }
                        }
                    }
                    streams.insert(job.stream_key, stream);
                }
            }
            for old in to_recycle {
                self.recycle_held(old);
            }
            for (cache_key, from, until, frame, texture) in to_cache {
                self.cache_insert(&cache_key, from, until, &frame, &texture);
            }
        }
        PrefetchOutcome::Done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_gpu::device::Gpu;
    use editor_gpu::interop::Importer;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn parallel_multitrack_prefetch_handles_cancel_respects_max_decoders_and_touches_lru() {
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let gpu = Gpu::new(false).expect("gpu");
        let importer = Importer::new(&gpu).expect("importer");
        let files = HashMap::from([
            ("m1".into(), clip.clone()),
            ("m2".into(), clip.clone()),
            ("m3".into(), clip.clone()),
        ]);
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, files)
            .with_max_decoders(3)
            .with_frame_cache_bytes(8 * 1024 * 1024);

        let batch = vec![
            PrefetchLayer {
                layer_id: "bg1".into(),
                cache_key: "m1".into(),
                path: clip.clone(),
                seconds: 0.4,
            },
            PrefetchLayer {
                layer_id: "mid".into(),
                cache_key: "m2".into(),
                path: clip.clone(),
                seconds: 1.1,
            },
            PrefetchLayer {
                layer_id: "top".into(),
                cache_key: "m3".into(),
                path: clip.clone(),
                seconds: 1.8,
            },
        ];

        // Cancelled prefetch must abort cleanly without marking any media offline.
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert_eq!(
            videos.prefetch_layers(&mut enc, &batch, &|| true),
            PrefetchOutcome::Cancelled
        );
        drop(enc);
        videos.abandon();
        assert!(!videos.is_offline("m1"));
        assert!(!videos.is_offline("m2"));
        assert!(!videos.is_offline("m3"));

        // Uncancelled parallel prefetch populates cache and stays within max_decoders.
        let cancel = AtomicBool::new(false);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        assert_eq!(
            videos.prefetch_layers(&mut enc, &batch, &|| cancel.load(Ordering::Acquire)),
            PrefetchOutcome::Done
        );
        assert!(videos.open_decoder_count() <= 3);
        let hits_before = videos.cache_hits();
        for layer in &batch {
            let f = videos
                .frame(&mut enc, &layer.layer_id, &layer.cache_key, layer.seconds)
                .expect("cached frame")
                .expect("some frame");
            assert!(!f.offline);
        }
        assert_eq!(
            videos.cache_hits(),
            hits_before + 3,
            "all 3 prefetched layers must hit frame_cache without re-decoding"
        );
        gpu.queue.submit([enc.finish()]);
        videos.retire(&gpu.queue);

        // Touching a cached layer via `has_cached` updates its LRU recency so sibling prefetch does not evict it.
        assert!(videos.has_cached("m1", 0.4));
    }
}
