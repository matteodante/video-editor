use crate::decode::DecodeError as Error;
use crate::encode::{AudioEncodeCodec, EncodeCodec, EncodeSettings};
use editor_ffmpeg_sys as ff;
use editor_types::Rational;
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn plain(op: &'static str, message: impl Into<String>) -> Error {
    Error {
        op,
        code: 0,
        message: message.into(),
    }
}

pub(super) fn format_name_for(codec: EncodeCodec, path: &Path) -> Option<&'static CStr> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match codec {
        EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq | EncodeCodec::ProRes4444 => Some(c"mov"),
        EncodeCodec::WebmVp9Alpha => Some(c"webm"),
        EncodeCodec::DnxHrHq | EncodeCodec::DnxHrHqx | EncodeCodec::DnxHr444 => {
            if ext.as_deref() == Some("mxf") {
                Some(c"mxf")
            } else {
                Some(c"mov")
            }
        }
        EncodeCodec::Av1 => {
            if ext.as_deref() == Some("webm") {
                Some(c"webm")
            } else {
                None
            }
        }
        EncodeCodec::HevcMain10 | EncodeCodec::H264Nv12 => None,
    }
}

pub(super) fn uses_faststart(codec: EncodeCodec, path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match codec {
        EncodeCodec::HevcMain10 | EncodeCodec::H264Nv12 => {
            !matches!(ext.as_deref(), Some("mkv" | "webm"))
        }
        EncodeCodec::Av1 => !matches!(ext.as_deref(), Some("mkv" | "webm")),
        _ => false,
    }
}

/// Shared gate for edit-list-free MP4/MOV muxing and AAC priming compensation.
/// Returns true only when `no_edit_list` is requested on an MP4/MOV-compatible faststart container
/// (never on `.mkv` or `.webm`), so priming trim and `use_editlist=0` always stay in lockstep.
pub(super) fn applies_no_edit_list(codec: EncodeCodec, path: &Path, no_edit_list: bool) -> bool {
    no_edit_list && uses_faststart(codec, path)
}

/// Computes the lowest ITU-T H.264 Annex A level (in FFmpeg `level_idc` units, e.g. `42` = 4.2)
/// that accommodates `width x height` (including Annex A.3.2 per-dimension limits), `frame_rate`,
/// and `bit_rate` (High Profile MaxBR).
pub fn h264_level(width: u32, height: u32, frame_rate: Rational, bit_rate: i64) -> i32 {
    let mb_w = u64::from(width.max(16).div_ceil(16));
    let mb_h = u64::from(height.max(16).div_ceil(16));
    let frame_mbs = mb_w.saturating_mul(mb_h);
    let max_dim = mb_w.max(mb_h);
    let max_dim_sq = max_dim.saturating_mul(max_dim);
    let fps = if frame_rate.den > 0 && frame_rate.num > 0 {
        frame_rate.num as f64 / frame_rate.den as f64
    } else {
        30.0
    };
    let mb_per_sec = (frame_mbs as f64 * fps).ceil() as u64;
    let br = bit_rate.max(0) as u64;
    // (level_idc, max_frame_mbs, max_mb_per_sec, high_profile_max_bitrate_bps)
    const TABLE: &[(i32, u64, u64, u64)] = &[
        (30, 1_620, 40_500, 12_500_000),
        (31, 3_600, 108_000, 17_500_000),
        (32, 5_120, 216_000, 25_000_000),
        (40, 8_192, 245_760, 25_000_000),
        (41, 8_192, 245_760, 62_500_000),
        (42, 8_704, 522_240, 62_500_000),
        (50, 22_080, 589_824, 168_750_000),
        (51, 36_864, 983_040, 300_000_000),
        (52, 36_864, 2_073_600, 300_000_000),
        (60, 139_264, 4_177_920, 300_000_000),
        (61, 139_264, 8_355_840, 600_000_000),
        (62, 139_264, 16_711_680, 1_000_000_000),
    ];
    for &(lvl, max_fs, max_mbps, max_br) in TABLE {
        if frame_mbs <= max_fs
            && max_dim_sq <= max_fs.saturating_mul(8)
            && mb_per_sec <= max_mbps
            && br <= max_br
        {
            return lvl;
        }
    }
    62
}

/// FFmpeg option string for an H.264 `level_idc` value (e.g. `42` -> `"4.2"`).
pub fn h264_level_cstr(level: i32) -> &'static CStr {
    match level {
        30 => c"3.0",
        31 => c"3.1",
        32 => c"3.2",
        40 => c"4.0",
        41 => c"4.1",
        42 => c"4.2",
        50 => c"5.0",
        51 => c"5.1",
        52 => c"5.2",
        60 => c"6.0",
        61 => c"6.1",
        _ => c"6.2",
    }
}

/// Compensates for AAC encoder MDCT priming when muxing MP4 without an `elst` edit list.
///
/// Trimming `initial_padding` samples from the leading PCM input cancels the encoder's priming
/// delay so decoded audio stays aligned with video frame 0 even in players that ignore edit lists.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct AudioPrimingState {
    trim_remaining: usize,
    trimmed_frames: usize,
    pts_shift: i64,
}

impl AudioPrimingState {
    pub(super) fn new(no_edit_list: bool, codec: AudioEncodeCodec, initial_padding: i32) -> Self {
        if !no_edit_list || codec != AudioEncodeCodec::Aac || initial_padding <= 0 {
            return Self::default();
        }
        Self {
            trim_remaining: initial_padding as usize,
            trimmed_frames: 0,
            pts_shift: i64::from(initial_padding),
        }
    }

    pub(super) fn trim_input<'a>(&mut self, interleaved: &'a [f32], channels: usize) -> &'a [f32] {
        if self.trim_remaining == 0 || channels == 0 {
            return interleaved;
        }
        let frames = interleaved.len() / channels;
        let drop = self.trim_remaining.min(frames);
        self.trim_remaining -= drop;
        self.trimmed_frames += drop;
        &interleaved[drop * channels..]
    }

    pub(super) fn append_trailing_pad(&mut self, pending: &mut Vec<f32>, channels: usize) {
        if self.trimmed_frames > 0 && channels > 0 {
            pending.resize(pending.len() + self.trimmed_frames * channels, 0.0);
            self.trimmed_frames = 0;
        }
    }

    pub(super) fn pts_shift(&self) -> i64 {
        self.pts_shift
    }
}

pub(super) unsafe fn set_priv_opt(c: *mut ff::AVCodecContext, key: &CStr, val: &CStr) -> bool {
    // SAFETY: caller ensures `c` is a valid allocated codec context.
    unsafe {
        !(*c).priv_data.is_null()
            && ff::av_opt_set((*c).priv_data, key.as_ptr(), val.as_ptr(), 0) >= 0
    }
}

/// Applies explicit codec-timebase PTS and DTS shifts to an encoded packet before rescaling.
pub(super) fn shift_packet_timestamps(
    pts: &mut i64,
    dts: &mut i64,
    pts_shift: i64,
    dts_shift: i64,
) {
    if pts_shift != 0 && *pts != ff::AV_NOPTS_VALUE {
        *pts += pts_shift;
    }
    if dts_shift != 0 && *dts != ff::AV_NOPTS_VALUE {
        *dts += dts_shift;
    }
}

/// Computes the post-open `(has_b_frames, video_dts_shift)` compensation for macOS
/// `h264_videotoolbox`. Apple Silicon H.264 hardware encoders emit depth-2 B-pyramid reordering
/// (`pts = 0, 4, 2, 1, 3`) when `AllowFrameReordering` is enabled, while FFmpeg's
/// `videotoolboxenc.c` hardcodes `has_b_frames = 1` (so `dts_delta = 1` instead of `2`) unless
/// the `reorder_delay` private option is accepted. Without a `-1` DTS shift, frame `pts = 1`
/// arrives with `dts = 2` (`pts < dts` -> `-EINVAL` in `av_interleaved_write_frame`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn h264_vt_reorder_compensation(
    max_b_frames: Option<i32>,
    reported_has_b_frames: i32,
    reorder_delay_applied: bool,
) -> Option<(i32, i64)> {
    if !reorder_delay_applied && max_b_frames.unwrap_or(0) > 0 && reported_has_b_frames == 1 {
        Some((2, -1))
    } else {
        None
    }
}

/// Receives encoded packets from `codec`, optionally shifts PTS/DTS before rescaling, and writes
/// them into `output`.
///
/// # Safety
/// All FFmpeg pointers must be live and owned by the active encoder.
pub(super) unsafe fn drain_stream(
    output: *mut ff::AVFormatContext,
    codec: *mut ff::AVCodecContext,
    stream: *mut ff::AVStream,
    packet: *mut ff::AVPacket,
    packets: &mut i64,
    pts_shift: i64,
    dts_shift: i64,
) -> Result<(), Error> {
    // SAFETY: caller guarantees live FFmpeg encoder/muxer contexts and packet.
    unsafe {
        loop {
            let r = ff::avcodec_receive_packet(codec, packet);
            if r == ff::AVERROR_EAGAIN || r == ff::AVERROR_EOF {
                return Ok(());
            }
            if r < 0 {
                return Err(crate::encode::err("avcodec_receive_packet", r));
            }
            shift_packet_timestamps(&mut (*packet).pts, &mut (*packet).dts, pts_shift, dts_shift);
            ff::av_packet_rescale_ts(packet, (*codec).time_base, (*stream).time_base);
            (*packet).stream_index = (*stream).index;
            let r = ff::av_interleaved_write_frame(output, packet);
            if r < 0 {
                return Err(crate::encode::err("av_interleaved_write_frame", r));
            }
            *packets += 1;
        }
    }
}

/// Applies MP4 muxer options (`+faststart`, and `use_editlist=0` + `+negative_cts_offsets` when
/// edit-list-free output is requested).
///
/// # Safety
/// `mux_opts` must be a valid pointer to a nullable `AVDictionary` pointer.
pub(super) unsafe fn apply_mux_options(
    settings: &EncodeSettings,
    path: &Path,
    mux_opts: *mut *mut ff::AVDictionary,
) {
    if !uses_faststart(settings.codec, path) {
        return;
    }
    // SAFETY: `mux_opts` is owned by the caller and freed after `avformat_write_header`.
    unsafe {
        if applies_no_edit_list(settings.codec, path, settings.no_edit_list) {
            ff::av_dict_set(
                mux_opts,
                c"movflags".as_ptr(),
                c"+faststart+negative_cts_offsets".as_ptr(),
                0,
            );
            ff::av_dict_set(mux_opts, c"use_editlist".as_ptr(), c"0".as_ptr(), 0);
        } else {
            ff::av_dict_set(mux_opts, c"movflags".as_ptr(), c"+faststart".as_ptr(), 0);
        }
    }
}

pub fn temp_export_path(final_path: &Path) -> Result<PathBuf, Error> {
    let stem = final_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("export");
    let ext = final_path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty());
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for attempt in 0u32..1024 {
        let name = match ext {
            Some(ext) => format!(".{stem}.export-tmp-{pid}-{nanos}-{attempt}.{ext}"),
            None => format!(".{stem}.export-tmp-{pid}-{nanos}-{attempt}"),
        };
        let candidate = final_path.with_file_name(name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(plain(
        "temp_export_path",
        format!(
            "failed to allocate unique temp export file beside {}",
            final_path.display()
        ),
    ))
}

pub(super) fn prepare_transactional_temp_path(
    final_path: &Path,
    overwrite: bool,
) -> Result<PathBuf, Error> {
    if !overwrite && final_path.exists() {
        return Err(plain(
            "create",
            format!(
                "a file already exists at {}: the encoder does not overwrite",
                final_path.display()
            ),
        ));
    }
    if let Some(parent) = final_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| plain("create", format!("create dir {}: {e}", parent.display())))?;
    }
    temp_export_path(final_path)
}

pub fn replace_file_atomically(tmp_path: &Path, final_path: &Path) -> Result<(), Error> {
    let max_attempts: usize = if cfg!(windows) { 6 } else { 1 };
    for attempt in 0..max_attempts {
        match std::fs::rename(tmp_path, final_path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let transient = cfg!(windows)
                    && (err.kind() == std::io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32 | 33)));
                if transient && attempt + 1 < max_attempts {
                    std::thread::sleep(Duration::from_millis(15 * (attempt as u64 + 1)));
                    continue;
                }
                return Err(plain(
                    "replace_file_atomically",
                    format!(
                        "rename {} -> {} failed ({err}); completed export preserved at {}",
                        tmp_path.display(),
                        final_path.display(),
                        tmp_path.display(),
                    ),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_export_path_keeps_directory_and_extension() {
        let dir = std::env::temp_dir().join(format!("editor-media-io-{}", std::process::id()));
        let final_path = dir.join("master.mp4");
        let tmp = temp_export_path(&final_path).unwrap();
        assert_eq!(tmp.parent(), final_path.parent());
        assert_eq!(tmp.extension().and_then(|e| e.to_str()), Some("mp4"));
        assert_ne!(tmp, final_path);
        assert!(
            tmp.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(".master.export-tmp-"))
        );
    }

    #[test]
    fn replace_file_atomically_swaps_existing_master_without_pre_delete() {
        let dir = std::env::temp_dir().join(format!("editor-media-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let master = dir.join("deliverable.mp4");
        std::fs::write(&master, b"old-master").unwrap();

        let tmp = temp_export_path(&master).unwrap();
        std::fs::write(&tmp, b"new-master").unwrap();
        assert_eq!(std::fs::read(&master).unwrap(), b"old-master");

        replace_file_atomically(&tmp, &master).unwrap();
        assert!(!tmp.exists());
        assert_eq!(std::fs::read(&master).unwrap(), b"new-master");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn create_transactional_preserves_existing_master_on_cancel_and_swaps_on_finish() {
        use crate::encode::{EncodeBackend, EncodeSettings, VideoEncoder};
        use editor_types::{AlphaMode, ColorInfo, Matrix, Primaries, Range, Rational, Transfer};

        let dir =
            std::env::temp_dir().join(format!("editor-media-transactional-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let master = dir.join("master.mp4");
        std::fs::write(&master, b"keep-previous-master").unwrap();

        let settings = EncodeSettings {
            backend: EncodeBackend::Software,
            codec: EncodeCodec::Av1,
            width: 64,
            height: 64,
            frame_rate: Rational::new(30, 1).unwrap(),
            bit_rate: 500_000,
            color: ColorInfo {
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt709,
                matrix: Matrix::Bt709,
                range: Range::Limited,
            },
            gop_size: None,
            max_b_frames: None,
            no_edit_list: false,
            audio: None,
        };

        assert!(
            VideoEncoder::create_transactional(&master, &settings, None, AlphaMode::None, false)
                .is_err()
        );
        assert_eq!(std::fs::read(&master).unwrap(), b"keep-previous-master");

        let enc =
            VideoEncoder::create_transactional(&master, &settings, None, AlphaMode::None, true)
                .unwrap();
        assert_eq!(std::fs::read(&master).unwrap(), b"keep-previous-master");
        enc.cancel();
        assert_eq!(std::fs::read(&master).unwrap(), b"keep-previous-master");
        let left_tmps: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".export-tmp-"))
            .collect();
        assert!(left_tmps.is_empty(), "temp file must be deleted on cancel");

        let mut enc2 =
            VideoEncoder::create_transactional(&master, &settings, None, AlphaMode::None, true)
                .unwrap();
        let rgba = vec![0.25_f32; 64 * 64 * 4];
        enc2.send_rgba_f32(&rgba, 64, 64, 0, AlphaMode::None)
            .unwrap();
        let summary = enc2.finish().unwrap();
        assert_eq!(summary.path, master);
        assert!(summary.bytes > 0);
        assert_ne!(std::fs::read(&master).unwrap(), b"keep-previous-master");
        let left_tmps: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".export-tmp-"))
            .collect();
        assert!(left_tmps.is_empty(), "no temp files remain after commit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_file_atomically_preserves_completed_temp_file_when_rename_fails() {
        use crate::encode::{EncodeBackend, EncodeSettings, VideoEncoder};
        use editor_types::{AlphaMode, ColorInfo, Matrix, Primaries, Range, Rational, Transfer};

        let dir =
            std::env::temp_dir().join(format!("editor-media-preserve-tmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let blocked_dest = dir.join("blocked.mp4");
        std::fs::create_dir_all(&blocked_dest).unwrap();
        std::fs::write(blocked_dest.join("sentinel"), b"keep").unwrap();

        let raw_tmp = temp_export_path(&blocked_dest).unwrap();
        std::fs::write(&raw_tmp, b"finished-bytes").unwrap();
        let err = replace_file_atomically(&raw_tmp, &blocked_dest).unwrap_err();
        assert!(err.message.contains(&raw_tmp.display().to_string()));
        assert_eq!(std::fs::read(&raw_tmp).unwrap(), b"finished-bytes");
        let _ = std::fs::remove_file(&raw_tmp);

        let settings = EncodeSettings {
            backend: EncodeBackend::Software,
            codec: EncodeCodec::Av1,
            width: 64,
            height: 64,
            frame_rate: Rational::new(30, 1).unwrap(),
            bit_rate: 500_000,
            color: ColorInfo {
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt709,
                matrix: Matrix::Bt709,
                range: Range::Limited,
            },
            gop_size: None,
            max_b_frames: None,
            no_edit_list: false,
            audio: None,
        };
        let mut enc = VideoEncoder::create_transactional(
            &blocked_dest,
            &settings,
            None,
            AlphaMode::None,
            true,
        )
        .unwrap();
        let rgba = vec![0.25_f32; 64 * 64 * 4];
        enc.send_rgba_f32(&rgba, 64, 64, 0, AlphaMode::None)
            .unwrap();
        let finish_err = enc.finish().unwrap_err();
        assert!(finish_err.message.contains("preserved at"));
        let preserved: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".export-tmp-"))
            .collect();
        assert_eq!(preserved.len(), 1);
        assert!(std::fs::metadata(preserved[0].path()).unwrap().len() > 0);
        assert!(
            finish_err
                .message
                .contains(&preserved[0].path().display().to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn h264_level_matches_annex_a_macroblocks_rate_and_bitrate() {
        use editor_types::Rational;
        // 1080x1920 @ 60 fps = 8160 MB/frame * 60 = 489,600 MB/s -> Level 4.2 (42)
        assert_eq!(
            h264_level(1080, 1920, Rational::new(60, 1).unwrap(), 20_000_000),
            42
        );
        assert_eq!(h264_level_cstr(42), c"4.2");
        // 1080x1920 @ 30 fps = 244,800 MB/s at 12 Mbps -> Level 4.0 (40); at 40 Mbps -> Level 4.1 (41)
        assert_eq!(
            h264_level(1080, 1920, Rational::new(30, 1).unwrap(), 12_000_000),
            40
        );
        assert_eq!(
            h264_level(1080, 1920, Rational::new(30, 1).unwrap(), 40_000_000),
            41
        );
        // 4K 30 fps -> 5.1 (51); 4K 60 fps -> 5.2 (52)
        assert_eq!(
            h264_level(3840, 2160, Rational::new(30, 1).unwrap(), 40_000_000),
            51
        );
        assert_eq!(
            h264_level(3840, 2160, Rational::new(60, 1).unwrap(), 60_000_000),
            52
        );
        // Annex A.3.2 per-dimension check: 4096x240 has 3840 MBs (fits 3.2 MaxFS 5120)
        // but 256^2 = 65536 > 5120*8 = 40960 -> must escalate to Level 4.0 (8192*8 = 65536).
        assert_eq!(
            h264_level(4096, 240, Rational::new(30, 1).unwrap(), 10_000_000),
            40
        );
    }

    #[test]
    fn applies_no_edit_list_gates_mp4_and_excludes_mkv_and_webm() {
        assert!(applies_no_edit_list(
            EncodeCodec::H264Nv12,
            Path::new("reel.mp4"),
            true
        ));
        assert!(applies_no_edit_list(
            EncodeCodec::H264Nv12,
            Path::new("reel.mov"),
            true
        ));
        assert!(!applies_no_edit_list(
            EncodeCodec::H264Nv12,
            Path::new("reel.mkv"),
            true
        ));
        assert!(!applies_no_edit_list(
            EncodeCodec::H264Nv12,
            Path::new("reel.webm"),
            true
        ));
        assert!(!applies_no_edit_list(
            EncodeCodec::H264Nv12,
            Path::new("reel.mp4"),
            false
        ));
        assert!(!applies_no_edit_list(
            EncodeCodec::ProRes422Hq,
            Path::new("master.mov"),
            true
        ));
    }

    #[test]
    fn audio_priming_state_trims_leading_samples_and_pads_tail() {
        let mut p = AudioPrimingState::new(true, AudioEncodeCodec::Aac, 4);
        assert_eq!(p.pts_shift(), 4);
        let chunk1 = [1.0, -1.0, 2.0, -2.0]; // 2 stereo frames -> all trimmed
        assert!(p.trim_input(&chunk1, 2).is_empty());
        let chunk2 = [3.0, -3.0, 4.0, -4.0, 5.0, -5.0]; // 2 trimmed, 1 kept
        assert_eq!(p.trim_input(&chunk2, 2), &[5.0, -5.0]);
        let mut pending = vec![5.0, -5.0];
        p.append_trailing_pad(&mut pending, 2);
        assert_eq!(pending.len(), 2 + 4 * 2);
        assert!(pending[2..].iter().all(|&s| s == 0.0));

        // 0-sample stream pads 0 (never over-pads).
        let mut empty = AudioPrimingState::new(true, AudioEncodeCodec::Aac, 1024);
        let mut empty_pending = Vec::new();
        empty.append_trailing_pad(&mut empty_pending, 2);
        assert!(empty_pending.is_empty());

        // Short stream (< 1024 frames) pads only the frames actually trimmed.
        let mut short = AudioPrimingState::new(true, AudioEncodeCodec::Aac, 1024);
        let short_in = vec![0.25_f32; 300 * 2];
        assert!(short.trim_input(&short_in, 2).is_empty());
        let mut short_pending = Vec::new();
        short.append_trailing_pad(&mut short_pending, 2);
        assert_eq!(short_pending.len(), 300 * 2);

        // Disabled when no_edit_list is false or codec is PCM.
        let mut off = AudioPrimingState::new(false, AudioEncodeCodec::Aac, 1024);
        assert_eq!(off.pts_shift(), 0);
        assert_eq!(off.trim_input(&chunk1, 2), &chunk1);
    }

    #[test]
    fn h264_videotoolbox_reorder_compensation_fixes_depth2_b_pyramid_pts_lt_dts() {
        // Depth-2 B-pyramid emitted by Apple Silicon H.264 VideoToolbox when FFmpeg subtracts
        // only dts_delta = 1 (`has_b_frames = 1`): packet 3 has pts=1 < dts=2.
        let mut raw_packets = [(0_i64, -1_i64), (4, 0), (2, 1), (1, 2), (3, 3)];
        let (has_b, dts_shift) =
            h264_vt_reorder_compensation(Some(2), 1, false).expect("compensation expected");
        assert_eq!((has_b, dts_shift), (2, -1));

        let mut prev_dts = i64::MIN;
        let mut reordered = 0usize;
        for (pts, dts) in &mut raw_packets {
            let orig_pts = *pts;
            shift_packet_timestamps(pts, dts, 0, dts_shift);
            assert_eq!(*pts, orig_pts, "PTS must stay unchanged");
            assert!(*pts >= *dts, "shifted packet must satisfy pts >= dts");
            assert!(*dts > prev_dts, "DTS must remain strictly monotonic");
            if *pts != *dts {
                reordered += 1;
            }
            prev_dts = *dts;
        }
        assert_eq!(raw_packets, [(0, -2), (4, -1), (2, 0), (1, 1), (3, 2)]);
        assert!(reordered > 0, "B-frame reordering must be preserved");

        // No double compensation when FFmpeg accepted `reorder_delay`, or when B-frames are off.
        assert_eq!(h264_vt_reorder_compensation(Some(2), 1, true), None);
        assert_eq!(h264_vt_reorder_compensation(Some(2), 2, false), None);
        assert_eq!(h264_vt_reorder_compensation(None, 1, false), None);
        assert_eq!(h264_vt_reorder_compensation(Some(0), 1, false), None);

        // Audio shift leaves AV_NOPTS_VALUE untouched.
        let (mut p, mut d) = (ff::AV_NOPTS_VALUE, 100);
        shift_packet_timestamps(&mut p, &mut d, 1024, 1024);
        assert_eq!((p, d), (ff::AV_NOPTS_VALUE, 1124));
    }
}
