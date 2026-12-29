use super::{
    DecodeError, DecodedFrame, Found, MemoryFrame, PTS_MATCH_TOLERANCE_SECONDS, SoftwareDecoder,
    Taken, VideoDecoder,
};
use editor_ffmpeg_sys as ff;

/// Result of a cooperatively cancelable seek (`sample_and_ahead_cancelable`).
pub enum SeekOutcome<T> {
    Found { shown: Option<T>, ahead: Option<T> },
    Cancelled,
}

/// Result of a cooperatively cancelable forward advance (`advance_forward_cancelable`).
pub enum ForwardStep<T> {
    Reached { newest: Option<T>, ahead: Option<T> },
    Cancelled,
}

enum FoundCancel<T> {
    Found(Found<T>),
    Cancelled,
}

impl SoftwareDecoder {
    /// Returns the container index's keyframe timestamp (in seconds) at or before `seconds`,
    /// using only the already-loaded demuxer index without reading packets or altering decoder state.
    pub fn keyframe_seconds_at_or_before(&self, seconds: f64) -> Option<f64> {
        self.0.keyframe_seconds_at_or_before(seconds)
    }

    /// Returns the median keyframe-to-keyframe GOP interval (seconds) from the already-loaded
    /// container index without reading packets or altering decoder state.
    pub fn gop_interval_seconds(&self) -> Option<f64> {
        self.0.gop_interval_seconds()
    }

    pub fn sample_and_ahead_cancelable(
        &mut self,
        seconds: f64,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<SeekOutcome<MemoryFrame>, DecodeError> {
        self.0.sample_and_ahead_cancelable_of(seconds, is_cancelled)
    }

    pub fn advance_forward_cancelable(
        &mut self,
        target_seconds: f64,
        skip_unreferenced: bool,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<ForwardStep<MemoryFrame>, DecodeError> {
        self.0
            .advance_forward_cancelable_of(target_seconds, skip_unreferenced, is_cancelled)
    }
}

impl VideoDecoder {
    /// Returns the container index's keyframe timestamp (in seconds) at or before `seconds`,
    /// using only the already-loaded demuxer index (`av_index_search_timestamp` +
    /// `avformat_index_get_entry`) without reading packets or mutating decoder state.
    pub fn keyframe_seconds_at_or_before(&self, seconds: f64) -> Option<f64> {
        let tb = self.info.time_base;
        if tb.num <= 0 || tb.den <= 0 || self.format.is_null() || self.stream_index < 0 {
            return None;
        }
        let ts = (seconds * tb.den as f64 / tb.num as f64).round() as i64;
        // SAFETY: `self.format` and `self.stream_index` are valid for the lifetime of `self`.
        unsafe {
            let stream = *(*self.format).streams.add(self.stream_index as usize);
            if stream.is_null() {
                return None;
            }
            let idx = ff::av_index_search_timestamp(stream, ts, ff::AVSEEK_FLAG_BACKWARD as i32);
            if idx < 0 {
                return None;
            }
            let entry = ff::avformat_index_get_entry(stream, idx);
            if entry.is_null() || (*entry).timestamp == ff::AV_NOPTS_VALUE {
                return None;
            }
            Some((*entry).timestamp as f64 * tb.as_f64())
        }
    }

    /// Returns the median keyframe-to-keyframe GOP interval (seconds) from the already-loaded
    /// container index without reading packets or mutating decoder state.
    pub fn gop_interval_seconds(&self) -> Option<f64> {
        if self.format.is_null() || self.stream_index < 0 {
            return None;
        }
        // SAFETY: `self.format` and `self.stream_index` are valid for the lifetime of `self`.
        unsafe {
            let stream = *(*self.format).streams.add(self.stream_index as usize);
            crate::index::VideoIndex::gop_interval_from_stream_index(stream)
        }
    }

    pub fn sample_and_ahead_cancelable(
        &mut self,
        seconds: f64,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<SeekOutcome<DecodedFrame>, DecodeError> {
        self.sample_and_ahead_cancelable_of(seconds, is_cancelled)
    }

    pub fn advance_forward_cancelable(
        &mut self,
        target_seconds: f64,
        skip_unreferenced: bool,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<ForwardStep<DecodedFrame>, DecodeError> {
        self.advance_forward_cancelable_of(target_seconds, skip_unreferenced, is_cancelled)
    }

    pub(super) fn last_and_ahead<T: Taken>(
        &mut self,
        seconds: f64,
        target: f64,
    ) -> Result<Found<T>, DecodeError> {
        match self.last_and_ahead_cancelable(seconds, target, &|| false)? {
            FoundCancel::Found(found) => Ok(found),
            FoundCancel::Cancelled => Ok((None, None, None)),
        }
    }

    fn sample_and_ahead_cancelable_of<T: Taken>(
        &mut self,
        seconds: f64,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<SeekOutcome<T>, DecodeError> {
        match self.last_and_ahead_cancelable(
            seconds,
            seconds + PTS_MATCH_TOLERANCE_SECONDS,
            is_cancelled,
        )? {
            FoundCancel::Found((last, first, ahead)) => Ok(SeekOutcome::Found {
                shown: last.or(first),
                ahead,
            }),
            FoundCancel::Cancelled => Ok(SeekOutcome::Cancelled),
        }
    }

    fn last_and_ahead_cancelable<T: Taken>(
        &mut self,
        seconds: f64,
        target: f64,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<FoundCancel<T>, DecodeError> {
        self.skip_before = Some(target);
        let found = self.find_last_and_ahead_cancelable(seconds, target, is_cancelled);
        self.skip_before = None;
        found
    }

    fn find_last_and_ahead_cancelable<T: Taken>(
        &mut self,
        seconds: f64,
        target: f64,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<FoundCancel<T>, DecodeError> {
        let tb = self.info.time_base.as_f64();
        let mut back = 0.0;
        loop {
            if is_cancelled() {
                return Ok(FoundCancel::Cancelled);
            }
            let from = seconds - back;
            self.seek(from)?;
            let Some(first) = self.next_of::<T>()? else {
                return Ok(FoundCancel::Found((None, None, None)));
            };
            if is_cancelled() {
                return Ok(FoundCancel::Cancelled);
            }
            if first.pts() as f64 * tb > target && from > self.start_seconds() {
                back = if back == 0.0 { 1.0 } else { back * 2.0 };
                continue;
            }
            if first.pts() as f64 * tb > target {
                return Ok(FoundCancel::Found((None, Some(first), None)));
            }
            let mut last = first;
            loop {
                if is_cancelled() {
                    return Ok(FoundCancel::Cancelled);
                }
                let Some(frame) = self.next_of::<T>()? else {
                    return Ok(FoundCancel::Found((Some(last), None, None)));
                };
                if frame.pts() as f64 * tb <= target {
                    last = frame;
                } else {
                    return Ok(FoundCancel::Found((Some(last), None, Some(frame))));
                }
            }
        }
    }

    fn advance_forward_cancelable_of<T: Taken>(
        &mut self,
        target_seconds: f64,
        skip_unreferenced: bool,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<ForwardStep<T>, DecodeError> {
        let tb = self.info.time_base.as_f64();
        if skip_unreferenced {
            self.skip_before = Some(target_seconds);
        }
        let res = (|| {
            let mut newest: Option<T> = None;
            loop {
                if is_cancelled() {
                    return Ok(ForwardStep::Cancelled);
                }
                let Some(frame) = self.next_of::<T>()? else {
                    return Ok(ForwardStep::Reached {
                        newest,
                        ahead: None,
                    });
                };
                if frame.pts() as f64 * tb <= target_seconds {
                    newest = Some(frame);
                } else {
                    return Ok(ForwardStep::Reached {
                        newest,
                        ahead: Some(frame),
                    });
                }
            }
        })();
        self.skip_before = None;
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn keyframe_seconds_and_cancelable_seek_work_on_fixture() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4");
        let mut dec = SoftwareDecoder::open(&fixture).expect("open software decoder");
        let kf0 = dec.keyframe_seconds_at_or_before(0.0);
        assert!(
            kf0.is_some_and(|t| t.abs() < 0.05),
            "expected keyframe near 0.0s, got {kf0:?}"
        );

        let cancelled = AtomicBool::new(true);
        let outcome = dec
            .sample_and_ahead_cancelable(1.0, &|| cancelled.load(Ordering::Acquire))
            .expect("cancelable seek");
        assert!(matches!(outcome, SeekOutcome::Cancelled));

        let checks = AtomicUsize::new(0);
        let outcome = dec
            .sample_and_ahead_cancelable(1.5, &|| checks.fetch_add(1, Ordering::Relaxed) >= 2)
            .expect("mid-seek cancel");
        assert!(matches!(outcome, SeekOutcome::Cancelled));

        let full = dec
            .sample_and_ahead_cancelable(1.5, &|| false)
            .expect("uncancelled seek after cancel");
        match full {
            SeekOutcome::Found { shown, .. } => {
                let f = shown.expect("frame at 1.5s");
                let pts = f.info.pts as f64 * f.info.time_base.as_f64();
                assert!(
                    (pts - 1.5).abs() < 0.05,
                    "expected exact frame near 1.5s after cancel, got {pts}"
                );
            }
            SeekOutcome::Cancelled => panic!("uncancelled seek should complete"),
        }
    }
}
