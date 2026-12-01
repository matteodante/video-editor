//! Demux-only packet PTS & keyframe index for O(log N) VFR seeking and GOP/VFR metrics (M8b).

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
    /// Scans container packet headers (demux only, zero frame decoding) to build a presentation-time index.
    pub fn build(path: &Path) -> Result<Self, DecodeError> {
        checked_build()?;
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| plain_error("index", "path has a NUL"))?;
        // SAFETY: one format context and packet allocated and freed cleanly on every path.
        unsafe {
            let mut format: *mut ff::AVFormatContext = ff::avformat_alloc_context();
            if format.is_null() {
                return Err(plain_error("avformat_alloc_context", "out of memory"));
            }
            (*format).flags |= ff::AVFMT_FLAG_NOPARSE as i32;
            let r =
                ff::avformat_open_input(&mut format, c_path.as_ptr(), ptr::null(), ptr::null_mut());
            if r < 0 {
                return Err(av_error("avformat_open_input", r));
            }
            let result = (|| {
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
                let stream = *(*format).streams.add(index as usize);
                let tb_raw = (*stream).time_base;
                let time_base = Rational::new(tb_raw.num as i64, tb_raw.den as i64)
                    .ok_or_else(|| plain_error("index", "zero stream time base"))?;
                let tb_f = time_base.as_f64();
                let r = ff::av_seek_frame(format, index, 0, ff::AVSEEK_FLAG_BACKWARD as i32);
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
                    if (*packet).stream_index == index {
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
            })();
            ff::avformat_close_input(&mut format);
            result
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
            // Tolerate small integer timebase rounding jitter (~1.5% / 0.5 fps); larger delta spread is real VFR.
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

    /// O(log N) lookup of the entry index shown at `seconds`.
    pub fn frame_for_time(&self, seconds: f64) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let target = seconds + 1e-4;
        let pos = self.entries.partition_point(|e| e.pts_seconds <= target);
        Some(pos.saturating_sub(1))
    }

    /// O(log K) lookup of the keyframe PTS at or before `seconds`.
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
        // Alternating ~30 fps (33ms) and ~60 fps (16ms) with keyframes at 0ms and 166ms.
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
        assert!(!index.entries.is_empty());
        assert!(!index.keyframes.is_empty());
        assert!(index.metrics.frame_rate_is_constant);
        assert!((index.metrics.nominal_fps - 30.0).abs() < 1.0);
        assert!(index.keyframe_pts_at_or_before(0.0).is_some());
    }
}
