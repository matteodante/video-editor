use super::{Delivered, Delivery, RamPreviewTracker, ReadbackJob, ScopeDelivered, Shared};
use crate::ram_cache::{
    EvictPolicy, InsertOutcome, PreviewRamCache, RamPreviewState, encode_bgra_to_ycbcr420,
};
use editor_gpu::viewport::FramePresenter;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

enum RamWorkerMsg {
    Encode {
        job: ReadbackJob,
        is_ram_preview: bool,
    },
    Flush(mpsc::Sender<()>),
}

/// Bounded background CPU encoder for RAM-preview YCbCr420 readbacks so `presenter.deliver()`
/// and live playback never stall behind `encode_bgra_to_ycbcr420`.
pub(super) struct RamReadbackWorker {
    tx: Option<mpsc::SyncSender<RamWorkerMsg>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl RamReadbackWorker {
    pub(super) fn spawn(
        ram_cache: Arc<Mutex<PreviewRamCache>>,
        ram_state: Arc<Mutex<RamPreviewTracker>>,
        readback_pool: Arc<Mutex<Vec<wgpu::Buffer>>>,
        shared: Arc<Shared>,
    ) -> Option<Self> {
        let (tx, rx) = mpsc::sync_channel::<RamWorkerMsg>(2);
        let handle = std::thread::Builder::new()
            .name("engine ram-encode".into())
            .spawn(move || {
                for msg in rx {
                    match msg {
                        RamWorkerMsg::Encode {
                            job,
                            is_ram_preview,
                        } => {
                            encode_mapped_readback(
                                job,
                                &ram_cache,
                                Some(&ram_state),
                                Some(&readback_pool),
                            );
                            if is_ram_preview {
                                shared
                                    .ram_readbacks_in_flight
                                    .fetch_sub(1, Ordering::AcqRel);
                                shared.notify_producer();
                            }
                        }
                        RamWorkerMsg::Flush(ack) => {
                            let _ = ack.send(());
                        }
                    }
                }
            })
            .ok()?;
        Some(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    fn try_enqueue(&self, job: ReadbackJob) -> Result<(), ReadbackJob> {
        let Some(tx) = &self.tx else {
            return Err(job);
        };
        match tx.try_send(RamWorkerMsg::Encode {
            job,
            is_ram_preview: false,
        }) {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(RamWorkerMsg::Encode { job, .. }))
            | Err(mpsc::TrySendError::Disconnected(RamWorkerMsg::Encode { job, .. })) => Err(job),
            Err(_) => unreachable!(),
        }
    }

    fn enqueue_ram_preview(&self, job: ReadbackJob) -> Result<(), ReadbackJob> {
        let Some(tx) = &self.tx else {
            return Err(job);
        };
        match tx.send(RamWorkerMsg::Encode {
            job,
            is_ram_preview: true,
        }) {
            Ok(()) => Ok(()),
            Err(mpsc::SendError(RamWorkerMsg::Encode { job, .. })) => Err(job),
            Err(_) => unreachable!(),
        }
    }

    pub(super) fn flush(&self) {
        if let Some(tx) = &self.tx {
            let (ack_tx, ack_rx) = mpsc::channel();
            if tx.send(RamWorkerMsg::Flush(ack_tx)).is_ok() {
                let _ = ack_rx.recv();
            }
        }
    }
}

impl Drop for RamReadbackWorker {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub(super) struct DeliveryTarget<'a, P, F, S> {
    pub(super) device: &'a wgpu::Device,
    pub(super) presenter: &'a Mutex<P>,
    pub(super) scope_presenter: Option<&'a Mutex<P>>,
    pub(super) shared: &'a Shared,
    pub(super) ram_cache: Option<&'a Arc<Mutex<PreviewRamCache>>>,
    pub(super) ram_state: Option<&'a Arc<Mutex<RamPreviewTracker>>>,
    pub(super) readback_pool: Option<&'a Arc<Mutex<Vec<wgpu::Buffer>>>>,
    pub(super) ram_worker: Option<&'a RamReadbackWorker>,
    pub(super) on_frame: F,
    pub(super) on_scope: S,
}

fn recycle_readback_buf(buf: wgpu::Buffer, pool: Option<&Arc<Mutex<Vec<wgpu::Buffer>>>>) {
    if let Some(pool_arc) = pool
        && let Ok(mut guard) = pool_arc.lock()
        && guard.len() < 4
    {
        guard.push(buf);
    }
}

fn map_readback_for_submission(
    device: &wgpu::Device,
    submission: &wgpu::SubmissionIndex,
    job: &ReadbackJob,
) -> bool {
    let slice = job.buf.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    for attempt in 0..4 {
        let poll_mode = if attempt == 0 {
            // `submission` already finished in `poll_wait`; non-blocking poll avoids stalling
            // behind newer in-flight GPU frames N+1/N+2.
            wgpu::PollType::Poll
        } else {
            wgpu::PollType::Wait {
                submission_index: Some(submission.clone()),
                timeout: None,
            }
        };
        if device.poll(poll_mode).is_err() {
            break;
        }
        match rx.try_recv() {
            Ok(Ok(())) => return true,
            Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => continue,
        }
    }
    eprintln!("[rust-diag] ram_readback_map_failed n={}", job.n);
    false
}

fn encode_mapped_readback(
    job: ReadbackJob,
    cache_arc: &Arc<Mutex<PreviewRamCache>>,
    ram_state: Option<&Arc<Mutex<RamPreviewTracker>>>,
    readback_pool: Option<&Arc<Mutex<Vec<wgpu::Buffer>>>>,
) {
    let slice = job.buf.slice(..);
    let outcome = if let Ok(view) = slice.get_mapped_range() {
        let encoded = encode_bgra_to_ycbcr420(&view, job.width, job.height, job.bytes_per_row);
        drop(view);
        job.buf.unmap();
        recycle_readback_buf(job.buf, readback_pool);
        cache_arc
            .lock()
            .ok()
            .map(|mut cache| cache.insert_encoded(job.n, job.hash, encoded, job.evict))
    } else {
        job.buf.unmap();
        recycle_readback_buf(job.buf, readback_pool);
        None
    };
    if outcome == Some(InsertOutcome::BudgetFull)
        && !matches!(job.evict, EvictPolicy::Lru)
        && let Some(state_arc) = ram_state
    {
        let transitioned = if let Ok(mut st) = state_arc.lock()
            && st.state == RamPreviewState::Caching
        {
            st.state = RamPreviewState::Full;
            true
        } else {
            false
        };
        if transitioned && let Ok(mut cache) = cache_arc.lock() {
            cache.bump_version();
        }
    }
}

fn finish_readback<P, F, S>(
    job: ReadbackJob,
    submission: &wgpu::SubmissionIndex,
    is_ram_preview: bool,
    ctx: &DeliveryTarget<'_, P, F, S>,
) {
    let Some(cache_arc) = ctx.ram_cache else {
        if is_ram_preview {
            ctx.shared
                .ram_readbacks_in_flight
                .fetch_sub(1, Ordering::AcqRel);
            ctx.shared.notify_producer();
        }
        return;
    };
    if !map_readback_for_submission(ctx.device, submission, &job) {
        if is_ram_preview {
            ctx.shared
                .ram_readbacks_in_flight
                .fetch_sub(1, Ordering::AcqRel);
            ctx.shared.notify_producer();
        }
        return;
    }
    if let Some(worker) = ctx.ram_worker {
        let res = if is_ram_preview {
            worker.enqueue_ram_preview(job)
        } else {
            worker.try_enqueue(job)
        };
        match res {
            Ok(()) => return,
            Err(dropped) => {
                if !is_ram_preview {
                    // Worker busy with a previous frame's CPU encode: drop opportunistic cache
                    // write rather than stalling live playback delivery.
                    dropped.buf.unmap();
                    recycle_readback_buf(dropped.buf, ctx.readback_pool);
                    return;
                }
                encode_mapped_readback(dropped, cache_arc, ctx.ram_state, ctx.readback_pool);
            }
        }
    } else {
        encode_mapped_readback(job, cache_arc, ctx.ram_state, ctx.readback_pool);
    }
    if is_ram_preview {
        ctx.shared
            .ram_readbacks_in_flight
            .fetch_sub(1, Ordering::AcqRel);
        ctx.shared.notify_producer();
    }
}

pub(super) fn handle_delivery<P, F, S>(
    job: Delivery,
    ctx: &mut DeliveryTarget<'_, P, F, S>,
    poll_wait: impl Fn(&wgpu::Device, &wgpu::SubmissionIndex) -> Result<(), String>,
) -> bool
where
    P: FramePresenter,
    F: FnMut(Delivered<P::Delivery>),
    S: FnMut(ScopeDelivered<P::Delivery>),
{
    match job {
        Delivery::Video {
            n,
            tick,
            revision,
            request,
            slot,
            submission,
            from_cache,
            readback,
        } => {
            let poll_start = Instant::now();
            let poll_res = poll_wait(ctx.device, &submission);
            let poll_ms = poll_start.elapsed().as_millis();
            if let Err(ref e) = poll_res {
                eprintln!(
                    "[rust-diag] delivery_poll n={n} slot={slot} request={request} ms={poll_ms} err={e:?}"
                );
            } else if poll_ms > 100 {
                eprintln!(
                    "[rust-diag] delivery_poll n={n} slot={slot} request={request} ms={poll_ms} err=None"
                );
            }
            if let Err(e) = poll_res {
                ctx.shared
                    .fail(format!("waiting for frame {n}'s GPU work: {e}"));
                ctx.shared.delivery_dead.store(true, Ordering::Release);
                cancel_slot(ctx.presenter, slot);
                ctx.shared.notify_producer();
                return false;
            }
            if ctx.shared.stopping.load(Ordering::Acquire) {
                cancel_slot(ctx.presenter, slot);
                ctx.shared.notify_producer();
                return false;
            }
            // Present before any RAM-cache readback/YCbCr420 encoding so viewport pacing
            // never stalls behind CPU compression.
            let ready = Instant::now();
            let delivered = ctx
                .presenter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .deliver(ctx.device, slot, submission.clone());
            match delivered {
                Ok(frame) => (ctx.on_frame)(Delivered {
                    n,
                    revision,
                    tick,
                    request,
                    frame,
                    from_cache,
                    ready,
                }),
                Err(e) => {
                    ctx.shared.fail(format!("delivering frame {n}: {e}"));
                    cancel_slot(ctx.presenter, slot);
                    ctx.shared.notify_producer();
                }
            }
            if let Some(rb) = readback {
                finish_readback(rb, &submission, false, ctx);
            }
            true
        }
        Delivery::Scope {
            mode,
            slot,
            submission,
        } => {
            let Some(sp) = ctx.scope_presenter else {
                return true;
            };
            if let Err(e) = poll_wait(ctx.device, &submission) {
                ctx.shared.fail(format!("waiting for scope GPU work: {e}"));
                cancel_slot(sp, slot);
                return true;
            }
            if ctx.shared.stopping.load(Ordering::Acquire) {
                cancel_slot(sp, slot);
                return false;
            }
            match sp
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .deliver(ctx.device, slot, submission)
            {
                Ok(frame) => (ctx.on_scope)(ScopeDelivered { mode, frame }),
                Err(_) => cancel_slot(sp, slot),
            }
            true
        }
        Delivery::RamReadback {
            submission,
            readback,
        } => {
            let n = readback.n;
            let poll_start = Instant::now();
            let poll_res = poll_wait(ctx.device, &submission);
            let poll_ms = poll_start.elapsed().as_millis();
            if let Err(ref e) = poll_res {
                eprintln!(
                    "[rust-diag] delivery_poll kind=ram_readback n={n} ms={poll_ms} err={e:?}"
                );
            } else if poll_ms > 100 {
                eprintln!(
                    "[rust-diag] delivery_poll kind=ram_readback n={n} ms={poll_ms} err=None"
                );
            }
            if let Err(e) = poll_res {
                ctx.shared
                    .fail(format!("waiting for RAM preview frame {n}'s GPU work: {e}"));
                ctx.shared.delivery_dead.store(true, Ordering::Release);
                ctx.shared
                    .ram_readbacks_in_flight
                    .fetch_sub(1, Ordering::AcqRel);
                ctx.shared.notify_producer();
                return false;
            }
            finish_readback(readback, &submission, true, ctx);
            true
        }
        Delivery::RamPreviewComplete { request } => {
            if let Some(worker) = ctx.ram_worker {
                worker.flush();
            }
            if let Some(state_arc) = ctx.ram_state {
                let transitioned = if let Ok(mut st) = state_arc.lock()
                    && st.request == request
                    && st.state == RamPreviewState::Caching
                {
                    st.state = RamPreviewState::Done;
                    true
                } else {
                    false
                };
                if transitioned
                    && let Some(cache_arc) = ctx.ram_cache
                    && let Ok(mut cache) = cache_arc.lock()
                {
                    cache.bump_version();
                }
            }
            true
        }
    }
}

pub(super) fn cancel_slot<P: FramePresenter>(presenter: &Mutex<P>, slot: usize) {
    let _ = presenter
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .cancel(slot);
}

pub(super) fn cancel_delivery_slot<P: FramePresenter>(
    job: Delivery,
    presenter: &Mutex<P>,
    scope_presenter: Option<&Mutex<P>>,
    shared: &Shared,
) {
    match job {
        Delivery::Video { slot, .. } => {
            cancel_slot(presenter, slot);
            shared.notify_producer();
        }
        Delivery::Scope { slot, .. } => {
            if let Some(sp) = scope_presenter {
                cancel_slot(sp, slot);
            }
        }
        Delivery::RamReadback { .. } => {
            shared
                .ram_readbacks_in_flight
                .fetch_sub(1, Ordering::AcqRel);
            shared.notify_producer();
        }
        Delivery::RamPreviewComplete { .. } => {}
    }
}
