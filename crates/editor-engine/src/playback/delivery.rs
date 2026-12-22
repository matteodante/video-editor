use super::{Delivered, Delivery, RamPreviewTracker, ReadbackJob, ScopeDelivered, Shared};
use crate::ram_cache::{
    EvictPolicy, InsertOutcome, PreviewRamCache, RamPreviewState, encode_bgra_to_ycbcr420,
};
use editor_gpu::viewport::FramePresenter;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

pub(super) struct DeliveryTarget<'a, P, F, S> {
    pub(super) device: &'a wgpu::Device,
    pub(super) presenter: &'a Mutex<P>,
    pub(super) scope_presenter: Option<&'a Mutex<P>>,
    pub(super) shared: &'a Shared,
    pub(super) ram_cache: Option<&'a Arc<Mutex<PreviewRamCache>>>,
    pub(super) ram_state: Option<&'a Arc<Mutex<RamPreviewTracker>>>,
    pub(super) readback_pool: Option<&'a Arc<Mutex<Vec<wgpu::Buffer>>>>,
    pub(super) on_frame: F,
    pub(super) on_scope: S,
}

fn finish_readback<P, F, S>(job: ReadbackJob, ctx: &DeliveryTarget<'_, P, F, S>) {
    let Some(cache_arc) = ctx.ram_cache else {
        return;
    };
    let slice = job.buf.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let mut mapped = false;
    for _ in 0..16 {
        if ctx
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .is_err()
        {
            break;
        }
        match rx.try_recv() {
            Ok(Ok(())) => {
                mapped = true;
                break;
            }
            Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => continue,
        }
    }
    if !mapped {
        eprintln!("[rust-diag] ram_readback_map_failed n={}", job.n);
        return;
    }
    let outcome = if let Ok(view) = slice.get_mapped_range() {
        let encoded = encode_bgra_to_ycbcr420(&view, job.width, job.height, job.bytes_per_row);
        drop(view);
        job.buf.unmap();
        if let Some(pool_arc) = ctx.readback_pool
            && let Ok(mut pool) = pool_arc.lock()
            && pool.len() < 4
        {
            pool.push(job.buf);
        }
        cache_arc
            .lock()
            .ok()
            .map(|mut cache| cache.insert_encoded(job.n, job.hash, encoded, job.evict))
    } else {
        job.buf.unmap();
        None
    };
    if outcome == Some(InsertOutcome::BudgetFull)
        && !matches!(job.evict, EvictPolicy::Lru)
        && let Some(state_arc) = ctx.ram_state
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
                return false;
            }
            if ctx.shared.stopping.load(Ordering::Acquire) {
                cancel_slot(ctx.presenter, slot);
                return false;
            }
            if let Some(rb) = readback {
                finish_readback(rb, ctx);
            }
            let ready = Instant::now();
            let delivered = ctx
                .presenter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .deliver(ctx.device, slot, submission);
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
                }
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
                return false;
            }
            finish_readback(readback, ctx);
            ctx.shared
                .ram_readbacks_in_flight
                .fetch_sub(1, Ordering::AcqRel);
            true
        }
        Delivery::RamPreviewComplete { request } => {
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
        Delivery::Video { slot, .. } => cancel_slot(presenter, slot),
        Delivery::Scope { slot, .. } => {
            if let Some(sp) = scope_presenter {
                cancel_slot(sp, slot);
            }
        }
        Delivery::RamReadback { .. } => {
            shared
                .ram_readbacks_in_flight
                .fetch_sub(1, Ordering::AcqRel);
        }
        Delivery::RamPreviewComplete { .. } => {}
    }
}
