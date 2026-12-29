use crate::decode::{DecodeError, av_error, checked_build, plain_error};
use editor_ffmpeg_sys as ff;
use editor_types::Rational;
use std::ffi::CString;
use std::path::Path;
use std::ptr;

#[derive(Clone, Debug, PartialEq)]
pub struct PacketEntry {
    pub pts: i64,
    pub pts_seconds: f64,
    pub is_keyframe: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VfrMetrics {
    pub is_vfr: bool,
    pub frame_rate_is_constant: bool,
    pub nominal_fps: f64,
    pub min_fps: f64,
    pub max_fps: f64,
    pub frame_count: usize,
    pub gop_interval_seconds: f64,
    pub keyframe_timestamps: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct VideoIndex {
    pub entries: Vec<PacketEntry>,
    pub keyframes: Vec<usize>,
    pub time_base: Rational,
    pub metrics: VfrMetrics,
}

impl VideoIndex {
    /// Builds a `VideoIndex` from the container's already-loaded `AVStream` sample index when
    /// complete (zero `mdat` disk reads), falling back to a full packet scan only on indexless or
    /// cue-only containers (such as MPEG-TS or Matroska/WebM).
    pub fn build(path: &Path) -> Result<Self, DecodeError> {
        Self::build_inner(path, true)
    }

    /// Forces a full packet scan across the file (used as an oracle in parity tests).
    pub fn build_packet_scan(path: &Path) -> Result<Self, DecodeError> {
        Self::build_inner(path, false)
    }

    fn build_inner(path: &Path, allow_stream_index: bool) -> Result<Self, DecodeError> {
        checked_build()?;
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| plain_error("index", "path has a NUL"))?;
        // SAFETY: one format context allocated, read, and freed cleanly on every path.
        unsafe {
            let mut format: *mut ff::AVFormatContext = ptr::null_mut();
            let r =
                ff::avformat_open_input(&mut format, c_path.as_ptr(), ptr::null(), ptr::null_mut());
            if r < 0 {
                return Err(av_error("avformat_open_input", r));
            }
            let result = (|| {
                if allow_stream_index {
                    Self::maybe_enable_noparse(format);
                }
                let r = ff::avformat_find_stream_info(format, ptr::null_mut());
                if r < 0 {
                    return Err(av_error("avformat_find_stream_info", r));
                }
                let index = ff::av_find_best_stream(
                    format,
                    ff::AVMediaType::AVMEDIA_TYPE_VIDEO,
                    -1,
                    -1,
                    ptr::null_mut(),
                    0,
                );
                if index < 0 {
                    return Err(av_error("av_find_best_stream", index));
                }
                if allow_stream_index {
                    Self::from_open_format(format, index)
                } else {
                    Self::from_packets_in_format(format, index)
                }
            })();
            ff::avformat_close_input(&mut format);
            result
        }
    }

    /// Enables `AVFMT_FLAG_NOPARSE` only on MP4/MOV containers whose demuxer frames every packet
    /// and sets keyframe flags natively, keeping parsers enabled on MPEG-TS and other streams
    /// where `AV_PKT_FLAG_KEY` and packet framing depend on `AVCodecParserContext`.
    ///
    /// # Safety
    /// `format` must be an open `AVFormatContext`.
    pub(crate) unsafe fn maybe_enable_noparse(format: *mut ff::AVFormatContext) {
        unsafe {
            if !format.is_null()
                && !(*format).iformat.is_null()
                && !(*(*format).iformat).name.is_null()
            {
                let name = std::ffi::CStr::from_ptr((*(*format).iformat).name).to_string_lossy();
                if name.split(',').any(|n| matches!(n, "mov" | "mp4")) {
                    (*format).flags |= ff::AVFMT_FLAG_NOPARSE as i32;
                }
            }
        }
    }

    /// Builds a `VideoIndex` from an already-open `AVFormatContext` and video stream index,
    /// using `AVStream` index entries when complete and falling back to packet scan otherwise.
    ///
    /// # Safety
    /// `format` must be an open `AVFormatContext` and `stream_index` a valid stream index in it.
    pub(crate) unsafe fn from_open_format(
        format: *mut ff::AVFormatContext,
        stream_index: i32,
    ) -> Result<Self, DecodeError> {
        // SAFETY: caller guarantees `format` and `stream_index` are valid.
        unsafe {
            (*format).flags &= !(ff::AVFMT_FLAG_NOPARSE as i32);
            let stream = *(*format).streams.add(stream_index as usize);
            if let Some(index) = Self::from_stream_index(stream) {
                let has_b_frames =
                    !(*stream).codecpar.is_null() && (*(*stream).codecpar).video_delay > 0;
                // MP4 `AVIndexEntry.timestamp` holds DTS; on VFR streams with B-frame reordering,
                // variable frame deltas can sit in `ctts` (PTS - DTS), so fall back to packet scan
                // to preserve exact PTS-derived VFR metrics and keyframe timestamps.
                if !(index.metrics.is_vfr && has_b_frames) {
                    return Ok(index);
                }
            }
            Self::from_packets_in_format(format, stream_index)
        }
    }

    /// Attempts to build a complete `VideoIndex` purely from `AVStream`'s demuxer index table
    /// (`avformat_index_get_entries_count` / `avformat_index_get_entry`) without reading media
    /// packets from disk. Returns `None` for indexless containers or keyframe-only cue tables.
    ///
    /// # Safety
    /// `stream` must be a valid non-null `AVStream` pointer.
    pub(crate) unsafe fn from_stream_index(stream: *mut ff::AVStream) -> Option<Self> {
        // SAFETY: caller guarantees `stream` is valid.
        unsafe {
            if stream.is_null() {
                return None;
            }
            let count = ff::avformat_index_get_entries_count(stream);
            if count <= 0 {
                return None;
            }
            let tb_raw = (*stream).time_base;
            let time_base = Rational::new(tb_raw.num as i64, tb_raw.den as i64)?;
            let tb_f = time_base.as_f64();
            let nb_frames = (*stream).nb_frames;

            let mut entries = Vec::with_capacity(count as usize);
            let mut has_non_keyframe = false;
            for i in 0..count {
                let entry = ff::avformat_index_get_entry(stream, i);
                if entry.is_null() {
                    continue;
                }
                if ((*entry).flags() & ff::AVINDEX_DISCARD_FRAME as i32) != 0 {
                    return None;
                }
                let ts = (*entry).timestamp;
                if ts == ff::AV_NOPTS_VALUE {
                    continue;
                }
                let is_keyframe = ((*entry).flags() & ff::AVINDEX_KEYFRAME as i32) != 0;
                if !is_keyframe {
                    has_non_keyframe = true;
                }
                entries.push(PacketEntry {
                    pts: ts,
                    pts_seconds: ts as f64 * tb_f,
                    is_keyframe,
                });
            }
            if entries.is_empty() {
                return None;
            }

            let complete = if nb_frames > 0 {
                // Containers with full sample tables (MP4/MOV/AVI) expose `nb_frames` matching
                // the per-sample index entry count.
                (entries.len() as i64) >= nb_frames
            } else {
                // Without `nb_frames` (e.g. MKV/WebM Cues), reject keyframe-only cue tables and
                // partial indexes so the caller falls back to packet scan.
                if !has_non_keyframe {
                    false
                } else {
                    let avg = (*stream).avg_frame_rate;
                    let expected = if (*stream).duration > 0 && avg.num > 0 && avg.den > 0 {
                        ((*stream).duration as f64 * tb_f)
                            * (f64::from(avg.num) / f64::from(avg.den))
                    } else {
                        0.0
                    };
                    expected < 4.0 || (entries.len() as f64) >= expected * 0.5
                }
            };
            if !complete {
                return None;
            }

            // Normalize negative leading DTS (B-frame reorder pre-roll in MP4 `stts` without edit
            // list adjustment) to start at `stream.start_time` (or 0) so keyframe timestamps stay
            // aligned with presentation time.
            let min_ts = entries.iter().map(|e| e.pts).min().unwrap_or(0);
            let start_anchor = if (*stream).start_time != ff::AV_NOPTS_VALUE {
                (*stream).start_time
            } else {
                0
            };
            if min_ts < start_anchor {
                let shift = start_anchor.saturating_sub(min_ts);
                for e in &mut entries {
                    e.pts = e.pts.saturating_add(shift);
                    e.pts_seconds = e.pts as f64 * tb_f;
                }
            }

            Some(Self::from_packets(entries, time_base))
        }
    }

    /// Reads median keyframe-to-keyframe GOP interval (seconds) directly from an open `AVStream`'s
    /// index table without reading media packets. Returns `None` if fewer than 2 keyframes are
    /// present in the demuxer index.
    ///
    /// # Safety
    /// `stream` must be a valid non-null `AVStream` pointer.
    pub(crate) unsafe fn gop_interval_from_stream_index(stream: *mut ff::AVStream) -> Option<f64> {
        // SAFETY: caller guarantees `stream` is valid.
        unsafe {
            if stream.is_null() {
                return None;
            }
            let count = ff::avformat_index_get_entries_count(stream);
            if count < 2 {
                return None;
            }
            let tb_raw = (*stream).time_base;
            let time_base = Rational::new(tb_raw.num as i64, tb_raw.den as i64)?;
            let tb_f = time_base.as_f64();
            let mut key_ts = Vec::new();
            for i in 0..count {
                let entry = ff::avformat_index_get_entry(stream, i);
                if entry.is_null()
                    || (*entry).timestamp == ff::AV_NOPTS_VALUE
                    || ((*entry).flags() & ff::AVINDEX_DISCARD_FRAME as i32) != 0
                {
                    continue;
                }
                if ((*entry).flags() & ff::AVINDEX_KEYFRAME as i32) != 0 {
                    key_ts.push((*entry).timestamp as f64 * tb_f);
                }
            }
            if key_ts.len() < 2 {
                return None;
            }
            key_ts.sort_by(f64::total_cmp);
            let mut gops: Vec<f64> = key_ts
                .windows(2)
                .map(|w| (w[1] - w[0]).max(0.0))
                .filter(|&d| d > 0.0)
                .collect();
            if gops.is_empty() {
                return None;
            }
            gops.sort_by(f64::total_cmp);
            Some(gops[gops.len() / 2])
        }
    }

    /// Scans every video packet from an already-open `AVFormatContext` (fallback for indexless
    /// containers).
    ///
    /// # Safety
    /// `format` must be an open `AVFormatContext` and `stream_index` a valid video stream index.
    unsafe fn from_packets_in_format(
        format: *mut ff::AVFormatContext,
        stream_index: i32,
    ) -> Result<Self, DecodeError> {
        // SAFETY: caller guarantees `format` and `stream_index` are valid.
        unsafe {
            (*format).flags &= !(ff::AVFMT_FLAG_NOPARSE as i32);
            let stream = *(*format).streams.add(stream_index as usize);
            let tb_raw = (*stream).time_base;
            let time_base = Rational::new(tb_raw.num as i64, tb_raw.den as i64)
                .ok_or_else(|| plain_error("index", "zero stream time base"))?;
            let tb_f = time_base.as_f64();
            let r = ff::av_seek_frame(format, stream_index, 0, ff::AVSEEK_FLAG_BACKWARD as i32);
            if r < 0 {
                return Err(av_error("av_seek_frame", r));
            }
            let mut packet = ff::av_packet_alloc();
            if packet.is_null() {
                return Err(plain_error("av_packet_alloc", "out of memory"));
            }
            let mut entries = Vec::new();
            loop {
                let r = ff::av_read_frame(format, packet);
                if r == ff::AVERROR_EOF {
                    break;
                }
                if r < 0 {
                    ff::av_packet_free(&mut packet);
                    return Err(av_error("av_read_frame", r));
                }
                if (*packet).stream_index == stream_index {
                    let pts = if (*packet).pts != ff::AV_NOPTS_VALUE {
                        (*packet).pts
                    } else {
                        (*packet).dts
                    };
                    if pts != ff::AV_NOPTS_VALUE {
                        let is_keyframe = ((*packet).flags & ff::AV_PKT_FLAG_KEY as i32) != 0;
                        entries.push(PacketEntry {
                            pts,
                            pts_seconds: pts as f64 * tb_f,
                            is_keyframe,
                        });
                    }
                }
                ff::av_packet_unref(packet);
            }
            ff::av_packet_free(&mut packet);
            Ok(Self::from_packets(entries, time_base))
        }
    }

    pub fn from_packets(mut entries: Vec<PacketEntry>, time_base: Rational) -> Self {
        entries.sort_by_key(|a| a.pts);
        entries.dedup_by(|a, b| {
            if a.pts == b.pts {
                b.is_keyframe = b.is_keyframe || a.is_keyframe;
                true
            } else {
                false
            }
        });
        let keyframes: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.is_keyframe.then_some(i))
            .collect();

        let keyframe_timestamps: Vec<f64> =
            keyframes.iter().map(|&i| entries[i].pts_seconds).collect();
        let gop_interval_seconds = if keyframe_timestamps.len() >= 2 {
            let mut gops: Vec<f64> = keyframe_timestamps
                .windows(2)
                .map(|w| (w[1] - w[0]).max(0.0))
                .filter(|&d| d > 0.0)
                .collect();
            if gops.is_empty() {
                0.0
            } else {
                gops.sort_by(f64::total_cmp);
                gops[gops.len() / 2]
            }
        } else {
            0.0
        };

        let mut deltas: Vec<f64> = entries
            .windows(2)
            .map(|w| w[1].pts_seconds - w[0].pts_seconds)
            .filter(|&d| d > 1e-6)
            .collect();
        let (nominal_fps, min_fps, max_fps, is_vfr) = if deltas.is_empty() {
            (30.0, 30.0, 30.0, false)
        } else {
            deltas.sort_by(f64::total_cmp);
            let median_dt = deltas[deltas.len() / 2];
            let min_dt = deltas[0];
            let max_dt = *deltas.last().unwrap_or(&median_dt);
            let nom = 1.0 / median_dt;
            let min_f = 1.0 / max_dt;
            let max_f = 1.0 / min_dt;
            let spread_ratio = (max_dt - min_dt) / median_dt;
            let is_vfr = deltas.len() >= 3 && spread_ratio > 0.08 && (max_f - min_f) > 1.5;
            (nom, min_f, max_f, is_vfr)
        };

        let metrics = VfrMetrics {
            is_vfr,
            frame_rate_is_constant: !is_vfr,
            nominal_fps,
            min_fps,
            max_fps,
            frame_count: entries.len(),
            gop_interval_seconds,
            keyframe_timestamps,
        };
        Self {
            entries,
            keyframes,
            time_base,
            metrics,
        }
    }

    pub fn frame_for_time(&self, seconds: f64) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let target = seconds + 1e-4;
        let pos = self.entries.partition_point(|e| e.pts_seconds <= target);
        Some(pos.saturating_sub(1))
    }

    pub fn keyframe_pts_at_or_before(&self, seconds: f64) -> Option<i64> {
        if self.keyframes.is_empty() {
            return None;
        }
        let target = seconds + 1e-4;
        let pos = self
            .keyframes
            .partition_point(|&idx| self.entries[idx].pts_seconds <= target);
        let kf_entry = self.keyframes[pos.saturating_sub(1)];
        Some(self.entries[kf_entry].pts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn vfr_index_detects_variable_rate_and_seeks_accurately() {
        let tb = Rational { num: 1, den: 1000 };
        let pts_ms = [0, 33, 66, 82, 98, 131, 166, 182, 198, 231];
        let entries: Vec<PacketEntry> = pts_ms
            .iter()
            .enumerate()
            .map(|(i, &pts)| PacketEntry {
                pts,
                pts_seconds: pts as f64 / 1000.0,
                is_keyframe: i == 0 || i == 6,
            })
            .collect();
        let index = VideoIndex::from_packets(entries, tb);
        assert!(index.metrics.is_vfr);
        assert!(!index.metrics.frame_rate_is_constant);
        assert_eq!(index.keyframes, vec![0, 6]);
        assert_eq!(index.frame_for_time(0.0), Some(0));
        assert_eq!(index.frame_for_time(0.085), Some(3));
        assert_eq!(index.frame_for_time(0.170), Some(6));
        assert_eq!(index.keyframe_pts_at_or_before(0.100), Some(0));
        assert_eq!(index.keyframe_pts_at_or_before(0.200), Some(166));
    }

    #[test]
    fn demuxes_fixture_video_index() {
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4");
        let index = VideoIndex::build(&fixture).expect("index fixture");
        let scanned = VideoIndex::build_packet_scan(&fixture).expect("packet scan fixture");
        assert_eq!(index.entries.len(), scanned.entries.len());
        assert_eq!(index.keyframes, scanned.keyframes);
        assert_eq!(index.metrics.is_vfr, scanned.metrics.is_vfr);
        assert!((index.metrics.nominal_fps - scanned.metrics.nominal_fps).abs() < 0.01);
        assert!(
            (index.metrics.gop_interval_seconds - scanned.metrics.gop_interval_seconds).abs()
                < 1e-4
        );
        assert!(index.keyframe_pts_at_or_before(0.0).is_some());
    }
}
