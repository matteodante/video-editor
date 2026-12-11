use crate::decode::{DecodeError, av_error, checked_build, plain_error};
use editor_ffmpeg_sys as ff;
use std::ffi::{CStr, CString, OsString};
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{SystemTime, UNIX_EPOCH};

const AVERROR_EOF: i32 =
    -(('E' as i32) | (('O' as i32) << 8) | (('F' as i32) << 16) | ((' ' as i32) << 24));
const AV_NOPTS_VALUE: i64 = i64::MIN;

#[derive(Clone, Debug, PartialEq)]
pub struct TrimRemuxResult {
    /// Actual start timestamp in seconds of the first written keyframe (at or before requested start).
    pub actual_start_seconds: f64,
    /// Actual duration in seconds covered by the trimmed output.
    pub duration_seconds: f64,
    /// Number of packets written across all copied streams.
    pub packets_written: u64,
}

struct InFormatGuard(*mut ff::AVFormatContext);
impl Drop for InFormatGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: owned by this guard and opened via avformat_open_input.
            unsafe { ff::avformat_close_input(&mut self.0) };
        }
    }
}

struct OutFormatGuard {
    ctx: *mut ff::AVFormatContext,
    opened_io: bool,
}
impl Drop for OutFormatGuard {
    fn drop(&mut self) {
        if !self.ctx.is_null() {
            // SAFETY: owned by this guard; close AVIO only if opened, then free context.
            unsafe {
                if self.opened_io && !(*self.ctx).pb.is_null() {
                    let _ = ff::avio_closep(&mut (*self.ctx).pb);
                }
                ff::avformat_free_context(self.ctx);
            }
        }
    }
}

struct PacketGuard(*mut ff::AVPacket);
impl Drop for PacketGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: allocated with av_packet_alloc.
            unsafe { ff::av_packet_free(&mut self.0) };
        }
    }
}

fn c_path(op: &'static str, path: &Path) -> Result<CString, DecodeError> {
    let text = path
        .to_str()
        .ok_or_else(|| plain_error(op, "path is not valid UTF-8"))?;
    CString::new(text).map_err(|_| plain_error(op, "path contains NUL byte"))
}

fn is_non_trimmable_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "gif"
            | "bmp"
            | "tif"
            | "tiff"
            | "svg"
            | "avif"
            | "heic"
            | "json"
            | "lottie"
            | "cube"
            | "ocio"
            | "srt"
            | "vtt"
            | "ass"
            | "glb"
            | "gltf"
    )
}

fn canonicalize_best_effort(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    let mut cur = path.to_path_buf();
    let mut tail: Vec<OsString> = Vec::new();
    while !cur.exists() {
        let Some(name) = cur.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        if !cur.pop() {
            break;
        }
    }
    let mut base = std::fs::canonicalize(&cur).unwrap_or(cur);
    for part in tail.into_iter().rev() {
        base.push(part);
    }
    base
}

fn same_canonical_path(a: &Path, b: &Path) -> bool {
    let ca = canonicalize_best_effort(a);
    let cb = canonicalize_best_effort(b);
    #[cfg(windows)]
    {
        ca == cb
            || ca
                .to_str()
                .zip(cb.to_str())
                .is_some_and(|(sa, sb)| sa.eq_ignore_ascii_case(sb))
    }
    #[cfg(not(windows))]
    {
        ca == cb
    }
}

fn make_temp_trim_path(dest: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let stem = dest
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("trim");
    let ext = dest
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty());
    for attempt in 0u32..1024 {
        let suffix = if attempt == 0 {
            format!("{pid}-{nanos}")
        } else {
            format!("{pid}-{nanos}-{attempt}")
        };
        let file_name = match ext {
            Some(e) => format!(".{stem}.trim-tmp-{suffix}.{e}"),
            None => format!(".{stem}.trim-tmp-{suffix}"),
        };
        let candidate = parent.join(file_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    match ext {
        Some(e) => parent.join(format!(".{stem}.trim-tmp-{pid}-{nanos}-final.{e}")),
        None => parent.join(format!(".{stem}.trim-tmp-{pid}-{nanos}-final")),
    }
}

fn ts_to_seconds(ts: i64, tb: ff::AVRational) -> Option<f64> {
    if ts == AV_NOPTS_VALUE || tb.den <= 0 {
        return None;
    }
    Some(ts as f64 * (tb.num as f64 / tb.den as f64))
}

fn seconds_to_ts(seconds: f64, tb: ff::AVRational) -> i64 {
    if !seconds.is_finite() || tb.num <= 0 || tb.den <= 0 {
        return 0;
    }
    (seconds * (tb.den as f64 / tb.num as f64)).round() as i64
}

/// Losslessly trims and remuxes a media container (`source` -> `dest`) covering
/// `[start_seconds, end_seconds]` using FFmpeg packet copy (no re-encoding).
///
/// The actual cut starts at the nearest keyframe at or before `start_seconds`, and
/// `TrimRemuxResult::actual_start_seconds` reports that exact offset so callers can
/// remap clip `sourceStart`/`sourceEnd` accurately.
///
/// Non-trimmable files (still images, Lottie JSON, containers without valid audio/video
/// streams) return `Err`, allowing callers to fall back to a full file copy.
pub fn trim_remux_media(
    source: &Path,
    dest: &Path,
    start_seconds: f64,
    end_seconds: f64,
) -> Result<TrimRemuxResult, DecodeError> {
    checked_build()?;
    if is_non_trimmable_extension(source) {
        return Err(plain_error("trim_remux_media", "non-trimmable asset type"));
    }
    if !start_seconds.is_finite() || !end_seconds.is_finite() || end_seconds <= start_seconds {
        return Err(plain_error(
            "trim_remux_media",
            "invalid trim range (end must exceed start)",
        ));
    }
    let start_sec = start_seconds.max(0.0);
    let end_sec = end_seconds.max(start_sec);

    if same_canonical_path(source, dest) {
        return Err(plain_error(
            "trim_remux_media",
            "refusing to trim media file onto itself",
        ));
    }

    let tmp_dest = make_temp_trim_path(dest);
    let in_cpath = c_path("trim_remux_media", source)?;
    let out_cpath = c_path("trim_remux_media", &tmp_dest)?;

    let result = trim_remux_inner(&in_cpath, &out_cpath, start_sec, end_sec);
    match result {
        Ok(res) => {
            if let Err(first_err) = std::fs::rename(&tmp_dest, dest) {
                // On Windows, `rename` fails if `dest` already exists; safe to replace because
                // we verified `source` and `dest` are distinct canonical paths above.
                let replaced = dest.exists()
                    && !same_canonical_path(source, dest)
                    && std::fs::remove_file(dest).is_ok()
                    && std::fs::rename(&tmp_dest, dest).is_ok();
                if !replaced {
                    let _ = std::fs::remove_file(&tmp_dest);
                    return Err(plain_error(
                        "trim_remux_media",
                        format!(
                            "failed to rename trimmed output `{}` -> `{}`: {first_err}",
                            tmp_dest.display(),
                            dest.display()
                        ),
                    ));
                }
            }
            Ok(res)
        }
        Err(err) => {
            let _ = std::fs::remove_file(&tmp_dest);
            Err(err)
        }
    }
}

fn trim_remux_inner(
    in_cpath: &CString,
    out_cpath: &CString,
    start_sec: f64,
    end_sec: f64,
) -> Result<TrimRemuxResult, DecodeError> {
    // SAFETY: All FFmpeg contexts and packets are managed via RAII Drop guards and checked for null/errors.
    unsafe {
        let mut raw_in: *mut ff::AVFormatContext = ptr::null_mut();
        let rc =
            ff::avformat_open_input(&mut raw_in, in_cpath.as_ptr(), ptr::null(), ptr::null_mut());
        if rc < 0 {
            return Err(av_error("avformat_open_input", rc));
        }
        let in_guard = InFormatGuard(raw_in);
        let in_ctx = in_guard.0;

        let rc = ff::avformat_find_stream_info(in_ctx, ptr::null_mut());
        if rc < 0 {
            return Err(av_error("avformat_find_stream_info", rc));
        }

        if !(*in_ctx).iformat.is_null() && !(*(*in_ctx).iformat).name.is_null() {
            let fmt_name = CStr::from_ptr((*(*in_ctx).iformat).name).to_string_lossy();
            if fmt_name.contains("image2") || fmt_name.contains("_pipe") {
                return Err(plain_error(
                    "trim_remux_media",
                    format!("image sequence format `{fmt_name}` is not trimmable"),
                ));
            }
        }

        let nb_in_streams = (*in_ctx).nb_streams as usize;
        if nb_in_streams == 0 {
            return Err(plain_error("trim_remux_media", "input has no streams"));
        }

        let mut raw_out: *mut ff::AVFormatContext = ptr::null_mut();
        let rc = ff::avformat_alloc_output_context2(
            &mut raw_out,
            ptr::null(),
            ptr::null(),
            out_cpath.as_ptr(),
        );
        if rc < 0 || raw_out.is_null() {
            return Err(av_error("avformat_alloc_output_context2", rc));
        }
        let mut out_guard = OutFormatGuard {
            ctx: raw_out,
            opened_io: false,
        };
        let out_ctx = out_guard.ctx;

        let mut stream_map: Vec<Option<usize>> = vec![None; nb_in_streams];
        let mut primary_video: Option<usize> = None;
        let mut primary_audio: Option<usize> = None;

        for (i, slot) in stream_map.iter_mut().enumerate() {
            let in_stream = *(*in_ctx).streams.add(i);
            if in_stream.is_null() || (*in_stream).codecpar.is_null() {
                continue;
            }
            let codec_type = (*(*in_stream).codecpar).codec_type;
            let attached_pic =
                ((*in_stream).disposition as u32 & ff::AV_DISPOSITION_ATTACHED_PIC) != 0;
            let keep = match codec_type {
                ff::AVMediaType::AVMEDIA_TYPE_VIDEO if !attached_pic => {
                    if primary_video.is_none() {
                        primary_video = Some(i);
                    }
                    true
                }
                ff::AVMediaType::AVMEDIA_TYPE_AUDIO => {
                    if primary_audio.is_none() {
                        primary_audio = Some(i);
                    }
                    true
                }
                ff::AVMediaType::AVMEDIA_TYPE_SUBTITLE => true,
                _ => false,
            };
            if !keep {
                continue;
            }

            let out_stream = ff::avformat_new_stream(out_ctx, ptr::null());
            if out_stream.is_null() {
                return Err(plain_error(
                    "avformat_new_stream",
                    "failed to allocate stream",
                ));
            }
            let copy_rc =
                ff::avcodec_parameters_copy((*out_stream).codecpar, (*in_stream).codecpar);
            if copy_rc < 0 {
                return Err(av_error("avcodec_parameters_copy", copy_rc));
            }
            (*(*out_stream).codecpar).codec_tag = 0;
            (*out_stream).time_base = (*in_stream).time_base;
            let out_idx = ((*out_ctx).nb_streams as usize).saturating_sub(1);
            *slot = Some(out_idx);
        }

        let Some(primary_idx) = primary_video.or(primary_audio) else {
            return Err(plain_error(
                "trim_remux_media",
                "no copyable audio or video stream found",
            ));
        };
        let primary_is_video = primary_video.is_some();

        let needs_file = (*(*out_ctx).oformat).flags & (ff::AVFMT_NOFILE as i32) == 0;
        if needs_file {
            let rc = ff::avio_open(
                &mut (*out_ctx).pb,
                out_cpath.as_ptr(),
                ff::AVIO_FLAG_WRITE as i32,
            );
            if rc < 0 {
                return Err(av_error("avio_open", rc));
            }
            out_guard.opened_io = true;
        }

        let rc = ff::avformat_write_header(out_ctx, ptr::null_mut());
        if rc < 0 {
            return Err(av_error("avformat_write_header", rc));
        }

        if start_sec > 0.0 {
            let seek_ts = (start_sec * ff::AV_TIME_BASE as f64).floor() as i64;
            let _ = ff::av_seek_frame(in_ctx, -1, seek_ts, ff::AVSEEK_FLAG_BACKWARD as i32);
        }

        let raw_pkt = ff::av_packet_alloc();
        if raw_pkt.is_null() {
            return Err(plain_error("av_packet_alloc", "out of memory"));
        }
        let pkt_guard = PacketGuard(raw_pkt);
        let pkt = pkt_guard.0;

        let nb_out_streams = (*out_ctx).nb_streams as usize;
        let mut last_dts: Vec<Option<i64>> = vec![None; nb_out_streams];
        let mut anchor_sec: Option<f64> = None;
        let mut max_end_sec: f64 = 0.0;
        let mut packets_written: u64 = 0;
        let mut primary_done = false;

        loop {
            let rc = ff::av_read_frame(in_ctx, pkt);
            if rc == AVERROR_EOF {
                break;
            }
            if rc < 0 {
                return Err(av_error("av_read_frame", rc));
            }

            let in_idx = (*pkt).stream_index as usize;
            let Some(out_idx) = stream_map.get(in_idx).copied().flatten() else {
                ff::av_packet_unref(pkt);
                continue;
            };

            let in_stream = *(*in_ctx).streams.add(in_idx);
            let out_stream = *(*out_ctx).streams.add(out_idx);
            let in_tb = (*in_stream).time_base;
            let out_tb = (*out_stream).time_base;

            let pkt_ts = if (*pkt).pts != AV_NOPTS_VALUE {
                (*pkt).pts
            } else {
                (*pkt).dts
            };
            let pkt_sec = ts_to_seconds(pkt_ts, in_tb).unwrap_or(0.0);
            let pkt_dur_sec = if (*pkt).duration > 0 && in_tb.den > 0 {
                (*pkt).duration as f64 * (in_tb.num as f64 / in_tb.den as f64)
            } else {
                0.0
            };

            if anchor_sec.is_none() {
                if in_idx != primary_idx {
                    ff::av_packet_unref(pkt);
                    continue;
                }
                let is_key = ((*pkt).flags & (ff::AV_PKT_FLAG_KEY as i32)) != 0;
                if primary_is_video && !is_key {
                    ff::av_packet_unref(pkt);
                    continue;
                }
                anchor_sec = Some(pkt_sec.max(0.0));
            }

            let Some(anchor) = anchor_sec else {
                ff::av_packet_unref(pkt);
                continue;
            };

            let dts_sec = ts_to_seconds((*pkt).dts, in_tb).unwrap_or(pkt_sec);
            if in_idx == primary_idx {
                if dts_sec > end_sec + 0.5 {
                    primary_done = true;
                    ff::av_packet_unref(pkt);
                    break;
                }
                if pkt_sec > end_sec + 1e-3 && dts_sec > end_sec + 1e-3 {
                    ff::av_packet_unref(pkt);
                    continue;
                }
            } else if pkt_sec < anchor - 0.05 || pkt_sec > end_sec + 0.05 {
                ff::av_packet_unref(pkt);
                continue;
            }

            let anchor_in_tb = seconds_to_ts(anchor, in_tb);
            if (*pkt).pts != AV_NOPTS_VALUE {
                (*pkt).pts = (*pkt).pts.saturating_sub(anchor_in_tb);
            }
            if (*pkt).dts != AV_NOPTS_VALUE {
                (*pkt).dts = (*pkt).dts.saturating_sub(anchor_in_tb);
            }

            ff::av_packet_rescale_ts(pkt, in_tb, out_tb);
            (*pkt).stream_index = out_idx as i32;
            (*pkt).pos = -1;

            if let Some(prev) = last_dts[out_idx] {
                if (*pkt).dts != AV_NOPTS_VALUE && (*pkt).dts <= prev {
                    (*pkt).dts = prev + 1;
                }
                if (*pkt).pts != AV_NOPTS_VALUE
                    && (*pkt).dts != AV_NOPTS_VALUE
                    && (*pkt).pts < (*pkt).dts
                {
                    (*pkt).pts = (*pkt).dts;
                }
            }
            if (*pkt).dts != AV_NOPTS_VALUE {
                last_dts[out_idx] = Some((*pkt).dts);
            }

            let rel_end = (pkt_sec + pkt_dur_sec - anchor).max(0.0);
            if rel_end > max_end_sec {
                max_end_sec = rel_end;
            }

            let wrc = ff::av_interleaved_write_frame(out_ctx, pkt);
            ff::av_packet_unref(pkt);
            if wrc < 0 {
                return Err(av_error("av_interleaved_write_frame", wrc));
            }
            packets_written += 1;
        }

        let _ = primary_done;
        let rc = ff::av_write_trailer(out_ctx);
        if rc < 0 {
            return Err(av_error("av_write_trailer", rc));
        }

        let Some(actual_start_seconds) = anchor_sec else {
            return Err(plain_error(
                "trim_remux_media",
                "no keyframe packets found in requested trim range",
            ));
        };
        if packets_written == 0 {
            return Err(plain_error("trim_remux_media", "no packets written"));
        }

        Ok(TrimRemuxResult {
            actual_start_seconds,
            duration_seconds: max_end_sec.max(1e-3),
            packets_written,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "editor-media-trim-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn non_trimmable_extensions_include_gltf_and_glb() {
        assert!(is_non_trimmable_extension(Path::new("model.glb")));
        assert!(is_non_trimmable_extension(Path::new("scene.GLTF")));
        assert!(!is_non_trimmable_extension(Path::new("clip.mp4")));
    }

    #[test]
    fn trim_remux_media_refuses_same_path_without_truncating_or_deleting_source() {
        let work = temp_dir("same-path");
        let src = work.join("clip.mp4");
        let payload = b"non-empty-source-media-payload-must-survive";
        std::fs::write(&src, payload).expect("write source");

        let err = trim_remux_media(&src, &src, 0.0, 1.0).expect_err("same path must be rejected");
        assert!(
            err.to_string().contains("onto itself"),
            "unexpected error: {err}"
        );
        assert!(src.is_file(), "source file must still exist");
        assert_eq!(
            std::fs::read(&src).expect("read source"),
            payload,
            "source bytes must not be truncated"
        );
        let _ = std::fs::remove_dir_all(&work);
    }

    #[test]
    fn trim_remux_failure_cleans_up_temp_file_and_preserves_existing_dest() {
        let work = temp_dir("temp-cleanup");
        let bad_src = work.join("corrupt.mp4");
        let dest = work.join("out.mp4");
        std::fs::write(&bad_src, b"not a valid mp4").expect("write bad src");
        std::fs::write(&dest, b"existing-dest").expect("write existing dest");

        let _ = trim_remux_media(&bad_src, &dest, 0.0, 1.0).expect_err("corrupt input must fail");
        assert_eq!(
            std::fs::read(&dest).expect("existing dest preserved"),
            b"existing-dest"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&work)
            .expect("readdir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".trim-tmp-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp trim files must be cleaned up on error"
        );
        let _ = std::fs::remove_dir_all(&work);
    }
}
