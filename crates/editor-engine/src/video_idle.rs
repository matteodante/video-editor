use super::Videos;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoIdleSweepStats {
    pub decoders_closed: usize,
    pub pooled_textures_dropped: usize,
    pub cached_frames_dropped: usize,
}

impl Videos<'_> {
    pub(super) fn evict_decoders_idle_since(&self, since: u64) {
        let mut streams = self.decoders.borrow_mut();
        let idle: Vec<String> = streams
            .iter()
            .filter(|(_, s)| s.last_used <= since)
            .map(|(k, _)| k.clone())
            .collect();
        for key in idle {
            if let Some(stream) = streams.remove(&key) {
                self.close_stream(stream);
            }
        }
    }

    pub(super) fn close_idle_decoders_on_hit(&self) {
        let Some(frames) = self.idle_close else {
            return;
        };
        let marks = self.retire_marks.borrow();
        let since = if marks.len() >= frames {
            marks.front().copied()
        } else if marks.is_empty() {
            Some(self.clock.get().saturating_sub(frames as u64))
        } else {
            None
        };
        drop(marks);
        if let Some(since) = since {
            self.evict_decoders_idle_since(since);
        }
        self.evict_excess_idle_decoders(false);
    }

    /// Advances the idle decoder window by one frame and closes decoders that
    /// have not been used within `idle_close` frames.
    pub fn close_idle_decoders(&self) {
        if let Some(frames) = self.idle_close {
            let mut marks = self.retire_marks.borrow_mut();
            marks.push_back(self.clock.get());
            if marks.len() > frames
                && let Some(since) = marks.pop_front()
            {
                drop(marks);
                self.evict_decoders_idle_since(since);
            } else {
                drop(marks);
            }
            self.evict_excess_idle_decoders(true);
        }
    }

    /// Number of decoded GPU textures currently sitting idle in `Videos::pool`.
    pub fn pooled_texture_count(&self) -> usize {
        self.pool.borrow().len()
    }

    /// Paused idle sweep: stops lookahead workers, closes all open HW/SW decoders,
    /// clears decoded frame caches, and releases pooled GPU textures back to the driver.
    pub fn idle_sweep(&self) -> VideoIdleSweepStats {
        drop(self.lookahead.borrow_mut().take());
        let mut decoders_closed = 0usize;
        {
            let mut streams = self.decoders.borrow_mut();
            let drained: Vec<_> = streams.drain().collect();
            drop(streams);
            for (_, stream) in drained {
                self.retire_stream(stream);
                decoders_closed += 1;
            }
        }
        let cached_frames_dropped = {
            let mut cache = self.frame_cache.borrow_mut();
            let count = cache.len();
            for entry in cache.drain(..) {
                drop(entry.frame);
                drop(entry.texture);
            }
            self.cache_bytes.set(0);
            count
        };
        self.reverse_gop.borrow_mut().clear();
        self.retire_marks.borrow_mut().clear();
        let pooled_textures_dropped = {
            let mut pool = self.pool.borrow_mut();
            let count = pool.len();
            pool.clear();
            count
        };
        self.returning.borrow_mut().clear();
        self.importer.flush();
        self.importer.trim_decoder_memory();
        VideoIdleSweepStats {
            decoders_closed,
            pooled_textures_dropped,
            cached_frames_dropped,
        }
    }
}
