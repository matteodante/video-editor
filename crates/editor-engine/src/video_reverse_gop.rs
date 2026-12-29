use super::super::{CacheEntry, Held, Stream, VideoFrame, Videos};
use super::DecodeSource;
use crate::source::Frame;
use editor_media::decode::MemoryFrame;
use editor_types::FrameInfo;
use std::collections::VecDeque;

struct CompactGopFrame {
    media_id: String,
    from: f64,
    until: f64,
    info: FrameInfo,
    planes: [Vec<u8>; 2],
    bytes: usize,
    last_used: u64,
}

#[derive(Default)]
pub(in crate::video) struct ReverseGopCache {
    entries: Vec<CompactGopFrame>,
    bytes: usize,
    pub(in crate::video) max_bytes: usize,
    last_held: Option<(String, Held)>,
}

impl ReverseGopCache {
    pub(in crate::video) fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.last_held = None;
    }
}

pub(in crate::video) enum BackwardGopOutcome {
    Frame(VideoFrame),
    Empty,
    Cancelled,
}

impl Videos<'_> {
    pub(in crate::video) fn reverse_gop_budget(&self) -> usize {
        self.reverse_gop
            .borrow()
            .max_bytes
            .max(self.max_cache_bytes)
    }

    pub(in crate::video) fn clear_reverse_gop_held(&self) {
        if let Some((_, old)) = self.reverse_gop.borrow_mut().last_held.take() {
            self.recycle_held(old);
        }
    }

    pub(in crate::video) fn evict_reverse_gop_media(&self, media_id: &str, shadow_prefix: &str) {
        let old_held = {
            let mut rev = self.reverse_gop.borrow_mut();
            let mut i = 0;
            while i < rev.entries.len() {
                if rev.entries[i].media_id == media_id
                    || rev.entries[i].media_id.starts_with(shadow_prefix)
                {
                    let c = rev.entries.swap_remove(i);
                    rev.bytes = rev.bytes.saturating_sub(c.bytes);
                } else {
                    i += 1;
                }
            }
            if rev
                .last_held
                .as_ref()
                .is_some_and(|(m, _)| m == media_id || m.starts_with(shadow_prefix))
            {
                rev.last_held.take().map(|(_, h)| h)
            } else {
                None
            }
        };
        if let Some(old) = old_held {
            self.recycle_held(old);
        }
    }

    pub(in crate::video) fn retire_reverse_gop(&self) {
        if let Some((_, h)) = self.reverse_gop.borrow_mut().last_held.as_mut() {
            h.fresh = false;
        }
    }

    pub(in crate::video) fn abandon_reverse_gop(&self) {
        let old = {
            let mut rev = self.reverse_gop.borrow_mut();
            if rev.last_held.as_ref().is_some_and(|(_, h)| h.fresh) {
                rev.last_held.take().map(|(_, h)| h)
            } else {
                None
            }
        };
        if let Some(h) = old {
            self.recycle_held(h);
        }
    }

    pub(super) fn reverse_gop_has(&self, media_id: &str, seconds: f64) -> bool {
        if self.reverse_gop_budget() == 0 {
            return false;
        }
        let mut rev = self.reverse_gop.borrow_mut();
        if let Some((m, h)) = rev.last_held.as_ref()
            && m == media_id
            && seconds + 1e-4 >= h.from
            && seconds + 1e-4 < h.until
            && h.reduction <= self.effective_reduction(h.source_size, media_id)
        {
            return true;
        }
        if let Some(e) = rev.entries.iter_mut().find(|e| {
            e.media_id == media_id && seconds + 1e-4 >= e.from && seconds + 1e-4 < e.until
        }) {
            e.last_used = self.next_tick();
            true
        } else {
            false
        }
    }

    fn reverse_gop_insert(
        &self,
        media_id: &str,
        from: f64,
        until: f64,
        info: FrameInfo,
        planes: [Vec<u8>; 2],
    ) {
        let budget = self.reverse_gop_budget();
        let bytes = planes[0].len() + planes[1].len();
        if budget == 0 || bytes == 0 || bytes > budget {
            return;
        }
        let tick = self.next_tick();
        let mut rev = self.reverse_gop.borrow_mut();
        let mut until = until.max(from + 2e-4);
        for existing in &mut rev.entries {
            if existing.media_id != media_id || (existing.from - from).abs() < 1e-5 {
                continue;
            }
            if existing.from < from && existing.until > from {
                existing.until = from;
            } else if existing.from > from {
                until = until.min(existing.from);
            }
        }
        if let Some(existing) = rev
            .entries
            .iter_mut()
            .find(|x| x.media_id == media_id && (x.from - from).abs() < 1e-5)
        {
            existing.until = until;
            existing.last_used = tick;
            return;
        }
        while rev.bytes + bytes > budget {
            let Some(idx) = rev
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, x)| x.last_used)
                .map(|(i, _)| i)
            else {
                break;
            };
            let c = rev.entries.swap_remove(idx);
            rev.bytes = rev.bytes.saturating_sub(c.bytes);
        }
        rev.bytes += bytes;
        rev.entries.push(CompactGopFrame {
            media_id: media_id.to_owned(),
            from,
            until,
            info,
            planes,
            bytes,
            last_used: tick,
        });
    }

    pub(in crate::video) fn cache_lookup_or_reverse(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        cache_key: &str,
        stream_key: &str,
        seconds: f64,
    ) -> Result<Option<VideoFrame>, String> {
        if let Some(cached) = self.cache_lookup(cache_key, seconds) {
            return Ok(Some(cached));
        }
        if self.reverse_gop_budget() == 0 {
            return Ok(None);
        }
        let tick = self.next_tick();
        let mut rev = self.reverse_gop.borrow_mut();
        if let Some((m, h)) = rev.last_held.as_ref()
            && m == cache_key
            && seconds + 1e-4 >= h.from
            && seconds + 1e-4 < h.until
            && h.reduction <= self.effective_reduction(h.source_size, cache_key)
        {
            let frame = h.frame.clone();
            drop(rev);
            if let Some(s) = self.decoders.borrow_mut().get_mut(stream_key) {
                s.last_used = tick;
            }
            self.cache_hits.set(self.cache_hits.get() + 1);
            return Ok(Some(frame));
        }
        let Some(idx) = rev.entries.iter().position(|e| {
            e.media_id == cache_key && seconds + 1e-4 >= e.from && seconds + 1e-4 < e.until
        }) else {
            return Ok(None);
        };
        rev.entries[idx].last_used = tick;
        let (from, until, info) = (
            rev.entries[idx].from,
            rev.entries[idx].until,
            rev.entries[idx].info,
        );
        let conv = self.convert_to_texture(
            encoder,
            cache_key,
            DecodeSource::Planes(info, &rev.entries[idx].planes),
        )?;
        let old_held = rev.last_held.replace((
            cache_key.to_owned(),
            Held {
                frame: conv.frame.clone(),
                from,
                until,
                source_size: conv.source_size,
                reduction: conv.reduction,
                fresh: true,
                texture: conv.texture,
            },
        ));
        drop(rev);
        self.pending.borrow_mut().push(conv.lease);
        if let Some((_, old)) = old_held {
            self.recycle_held(old);
        }
        if let Some(s) = self.decoders.borrow_mut().get_mut(stream_key) {
            s.last_used = tick;
        }
        self.cache_hits.set(self.cache_hits.get() + 1);
        Ok(Some(conv.frame))
    }

    /// Decodes the GOP ending at `seconds`, caching preceding frames as compact NV12/P010/P210
    /// planes (capped to the reverse-GOP byte budget) and converting only the target frame onto
    /// `encoder` so reverse playback/export never reseek per frame or bloat VRAM with RGBA textures.
    pub(in crate::video) fn decode_backward_gop_cancelable(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        stream: &mut Stream,
        cache_key: &str,
        seconds: f64,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<BackwardGopOutcome, String> {
        if is_cancelled() {
            return Ok(BackwardGopOutcome::Cancelled);
        }
        let budget = self.reverse_gop_budget();
        let mut decoded_gop: VecDeque<(f64, FrameInfo, [Vec<u8>; 2])> = VecDeque::new();
        let mut cancelled = false;
        let (next_pts, eof) = stream.forward.decode_gop_through(seconds, |event| {
            let Some(frame) = event else {
                decoded_gop.clear();
                return Ok(());
            };
            if cancelled || is_cancelled() {
                cancelled = true;
                return Ok(());
            }
            let info = *frame.info();
            let from = info.pts as f64 * info.time_base.as_f64();
            let planes = frame.planes()?;
            let bytes = planes[0].len() + planes[1].len();
            let max_frames = if budget > 0 && bytes > 0 {
                (budget / bytes).max(1)
            } else {
                1
            };
            while decoded_gop.len() >= max_frames {
                decoded_gop.pop_front();
            }
            decoded_gop.push_back((from, info, planes));
            Ok(())
        })?;
        if cancelled || is_cancelled() {
            stream.forward.forget();
            return Ok(BackwardGopOutcome::Cancelled);
        }
        let Some((last_from, last_info, last_planes)) = decoded_gop.pop_back() else {
            return Ok(BackwardGopOutcome::Empty);
        };
        let frame_dur = stream
            .forward
            .frame_duration()
            .unwrap_or(1.0 / 30.0)
            .max(2e-4);
        let last_until = next_pts.filter(|&p| p > last_from).unwrap_or(if eof {
            last_from + frame_dur
        } else {
            last_from + 2e-4
        });
        while let Some((from, info, planes)) = decoded_gop.pop_front() {
            let until = decoded_gop
                .front()
                .map(|n| n.0)
                .unwrap_or(last_from)
                .max(from + 2e-4);
            self.reverse_gop_insert(cache_key, from, until, info, planes);
        }
        let imported = self.import_and_store_frame(
            encoder,
            stream,
            cache_key,
            Frame::Memory(MemoryFrame {
                info: last_info,
                planes: last_planes,
            }),
        )?;
        if let Some(h) = stream.held.as_mut() {
            h.until = last_until;
        }
        for old in [imported.drop_prev, imported.drop_before]
            .into_iter()
            .flatten()
        {
            self.recycle_held(old);
        }
        self.cache_insert_entry(
            cache_key,
            CacheEntry {
                from: imported.from,
                until: last_until,
                source_size: imported.source_size,
                reduction: imported.reduction,
                fresh: true,
                frame: &imported.frame,
                texture: &imported.texture,
            },
        );
        Ok(BackwardGopOutcome::Frame(imported.frame))
    }
}
