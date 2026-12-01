//! What 0.1.11's media library records for a video file (`MediaMetadata`, made by its media processor over mediabunny:
//! `studio/src/features/media-library/workers/media-processor.worker.ts`), read with FFmpeg. Held to 0.1.11's own records
//! by `v2/gates/m1-video` ("Probe"): FFmpeg's packet times equal mediabunny's on every file measured (MP4 and MOV, edit
//! lists, a late start, AAC, AC-3 and DTS sound, DJI's files), so the duration is computed as mediabunny computes it.
//!
//! - **MIME type**: by the file's extension (0.1.11's `getMimeType`, its table).
//! - **Duration**: the latest end of any track's last packet, the packet with the latest time, its time plus its
//!   duration (mediabunny's `computeDuration`, every track it lists: video and sound, not data tracks or a cover picture).
//! - **Size**: the primary video track's display size (a quarter turn in its matrix swaps the two).
//! - **Codec**: the video codec's name as mediabunny names it, `unknown` for one it does not know.
//! - **Bitrate**: the file's average, its size over its duration (0.1.11's `computeAverageBitrate`).
//! - **Sound**: the primary sound track's codec as mediabunny names it, and whether 0.1.11 can make a waveform of it (its
//!   list of codecs it cannot decode).
//! - **Drone model**: the first DJI model named in the file's `©too` tag (0.1.11's `droneModelFromTags`).
//!
//! Not read here, each said by name where it is left out: the frame rate (mediabunny's estimate from the packet times,
//! whose code is MPL-2.0: a decision for Matteo, plan Appendix C), whether Chrome can decode the stream (0.1.11's
//! `videoCodecSupported` is Chrome's answer, not the file's), and the keyframe times of a full import. Refused by name
//! until measured: other containers, more than one video or sound track, a codec whose mediabunny name is not measured,
//! a turn that is not a quarter.

use crate::decode::{DecodeError, av_error, checked_build, plain_error};
use crate::index::VideoIndex;
use editor_ffmpeg_sys as ff;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::ptr;

/// Complete media metadata returned by [`probe_media`] for UI import, library persistence, and CLI inspection (M8b).
#[derive(Clone, Debug, PartialEq)]
pub struct MediaProbe {
    pub media_type: String,
    pub mime_type: String,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub fps_fraction: (u32, u32),
    pub codec: Option<String>,
    pub bitrate: u64,
    pub bit_depth: Option<u32>,
    pub audio_codec: Option<String>,
    pub audio_codec_supported: bool,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
    pub drone_model: Option<String>,
    pub rotation_degrees: f64,
    pub is_vfr: bool,
    pub frame_rate_is_constant: bool,
    pub min_fps: f64,
    pub max_fps: f64,
    pub gop_interval: f64,
    pub keyframe_timestamps: Vec<f64>,
}

/// 0.1.11's record of a video file (`MediaMetadata`'s fields its probe fills, the frame rate apart).
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryRecord {
    pub mime_type: String,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub bitrate: u64,
    /// The primary sound track's codec (`None` without one; a codec whose mediabunny name is not measured is refused).
    pub audio_codec: Option<String>,
    pub audio_codec_supported: bool,
    pub drone_model: Option<String>,
    /// The video's frame rate, v2's own reading (D20; [`frame_rate`]): `fps` as a number, and as the fraction it
    /// came from.
    pub fps: f64,
    pub fps_fraction: (u32, u32),
}

/// The extensions 0.1.11 maps to a MIME type (`EXTENSION_TO_MIME`); its probe passes a file name without a type, so the
/// extension decides.
const EXTENSION_TO_MIME: &[(&str, &str)] = &[
    (".mp4", "video/mp4"),
    (".webm", "video/webm"),
    (".mov", "video/quicktime"),
    (".mkv", "video/x-matroska"),
    (".avi", "video/x-msvideo"),
    (".mp3", "audio/mpeg"),
    (".wav", "audio/wav"),
    (".aac", "audio/aac"),
    (".m4a", "audio/x-m4a"),
    (".ogg", "audio/ogg"),
    (".opus", "audio/ogg"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".png", "image/png"),
    (".gif", "image/gif"),
    (".webp", "image/webp"),
    (".svg", "image/svg+xml"),
    (".json", "application/lottie+json"),
    (".lottie", "application/lottie+json"),
];

/// 0.1.11's `getMimeType` for a file name with no reported type.
pub fn mime_type(file_name: &str) -> String {
    let lower = file_name.to_lowercase();
    let ext = lower.rfind('.').map(|i| &lower[i..]);
    ext.and_then(|e| EXTENSION_TO_MIME.iter().find(|(x, _)| *x == e))
        .map(|(_, m)| m.to_string())
        .unwrap_or_default()
}

/// 0.1.11's `computeAverageBitrate`: bits a second over the file, rounded; 0 without a size or a duration.
pub fn average_bitrate(size: u64, duration: f64) -> u64 {
    if size == 0 || !(duration.is_finite() && duration > 0.0) {
        return 0;
    }
    ((size as f64 * 8.0) / duration).round() as u64
}

/// The sound codecs 0.1.11 cannot decode for a waveform (`UNSUPPORTED_AUDIO_CODECS`), matched as it matches them: the
/// name lower-cased, trimmed, containing one.
const UNSUPPORTED_AUDIO_CODECS: &[&str] =
    &["dts", "dtsc", "dtse", "dtsh", "dtsl", "truehd", "mlpa"];

/// 0.1.11's `isAudioCodecSupported`: no codec name counts as supported.
pub fn audio_codec_supported(codec: Option<&str>) -> bool {
    let Some(codec) = codec else { return true };
    let normalized = codec.to_lowercase();
    let normalized = normalized.trim();
    !UNSUPPORTED_AUDIO_CODECS
        .iter()
        .any(|u| normalized.contains(u))
}

/// 0.1.11's `djiModelIn`: the first `DJI` model name in a tag's text (`/\bDJI[ -][A-Za-z0-9][A-Za-z0-9 -]{0,30}/`, the
/// trailing spaces and hyphens trimmed).
pub fn dji_model(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let tail = |c: u8| c.is_ascii_alphanumeric() || c == b' ' || c == b'-';
    for start in 0..b.len() {
        if !b[start..].starts_with(b"DJI") || (start > 0 && word(b[start - 1])) {
            continue;
        }
        let (sep, first) = (start + 3, start + 4);
        if first >= b.len()
            || !(b[sep] == b' ' || b[sep] == b'-')
            || !b[first].is_ascii_alphanumeric()
        {
            continue;
        }
        let mut end = first + 1;
        while end < b.len() && end - (first + 1) < 30 && tail(b[end]) {
            end += 1;
        }
        return Some(text[start..end].trim_end_matches([' ', '-']).to_string());
    }
    None
}

/// mediabunny's name of a video codec, for the codecs measured against 0.1.11 (`None`: not measured).
fn video_codec_name(id: ff::AVCodecID::Type) -> Option<&'static str> {
    use ff::AVCodecID as C;
    Some(match id {
        C::AV_CODEC_ID_H264 => "avc",
        C::AV_CODEC_ID_HEVC => "hevc",
        C::AV_CODEC_ID_VP9 => "vp9",
        C::AV_CODEC_ID_AV1 => "av1",
        C::AV_CODEC_ID_PRORES => "prores",
        // mediabunny names neither (its `codec` is null: 0.1.11 records `unknown`)
        C::AV_CODEC_ID_MPEG2VIDEO | C::AV_CODEC_ID_MPEG4 => "unknown",
        _ => return None,
    })
}

/// mediabunny's name of a sound codec, for the codecs measured against 0.1.11 (`None`: not measured).
fn audio_codec_name(id: ff::AVCodecID::Type) -> Option<&'static str> {
    use ff::AVCodecID as C;
    Some(match id {
        C::AV_CODEC_ID_AAC => "aac",
        C::AV_CODEC_ID_AC3 => "ac3",
        C::AV_CODEC_ID_DTS => "dts",
        _ => return None,
    })
}

/// FFmpeg's `av_display_rotation_get` over a 16.16 display matrix: the turn, counter-clockwise, in degrees.
fn display_rotation(m: &[i32; 9]) -> Option<f64> {
    let f = |v: i32| f64::from(v) / 65536.0;
    let s0 = f(m[0]).hypot(f(m[3]));
    let s1 = f(m[1]).hypot(f(m[4]));
    if s0 == 0.0 || s1 == 0.0 {
        return None;
    }
    Some(-((f(m[1]) / s1).atan2(f(m[0]) / s0).to_degrees()))
}

/// 0.1.11's record of `path` (the module's notes).
pub fn library_record(path: &Path) -> Result<LibraryRecord, DecodeError> {
    library_record_with(path, 0)
}

/// [`library_record`] under a check's mutation: 1 the container's duration, 3 a quarter turn ignored, 4 the `©too` tag
/// ignored, 5 the frame rate from the mean step between frames instead of the median. (The latest end of any packet instead of the latest packet's end is the same reading on every MP4: a
/// packet's duration is its decode-time step, so nothing after the latest packet in time can end later.)
pub fn library_record_with(path: &Path, mutation: u32) -> Result<LibraryRecord, DecodeError> {
    checked_build()?;
    let refuse = |what: String| plain_error("probe", what);
    let size = std::fs::metadata(path)
        .map_err(|e| refuse(format!("{}: {e}", path.display())))?
        .len();
    let c_path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| refuse("path has a NUL".into()))?;
    // SAFETY: one format context opened, read and closed on every path; streams and packets read within it.
    unsafe {
        // packets as the container times them: without FFmpeg's parsers, which give a sound frame's own length where
        // the container's last sample is shorter (an AC-3 track's last frame, 904 of 1536 samples: mediabunny reads 904)
        let mut format: *mut ff::AVFormatContext = ff::avformat_alloc_context();
        if format.is_null() {
            return Err(plain_error("avformat_alloc_context", "out of memory"));
        }
        (*format).flags |= ff::AVFMT_FLAG_NOPARSE as i32;
        let r = ff::avformat_open_input(&mut format, c_path.as_ptr(), ptr::null(), ptr::null_mut());
        if r < 0 {
            return Err(av_error("avformat_open_input", r));
        }
        let record = (|| {
            let r = ff::avformat_find_stream_info(format, ptr::null_mut());
            if r < 0 {
                return Err(av_error("avformat_find_stream_info", r));
            }
            let container = CStr::from_ptr((*(*format).iformat).name).to_string_lossy();
            if !container.contains("mp4") {
                return Err(refuse(format!(
                    "the container {container}: what 0.1.11 records for it is not measured yet"
                )));
            }
            // mediabunny's tracks: video and sound, not data tracks nor a cover picture FFmpeg shows as a stream
            let streams: Vec<*mut ff::AVStream> = (0..(*format).nb_streams as usize)
                .map(|i| *(*format).streams.add(i))
                .filter(|&s| {
                    let kind = (*(*s).codecpar).codec_type;
                    (kind == ff::AVMediaType::AVMEDIA_TYPE_VIDEO
                        || kind == ff::AVMediaType::AVMEDIA_TYPE_AUDIO)
                        && (*s).disposition & ff::AV_DISPOSITION_ATTACHED_PIC as i32 == 0
                })
                .collect();
            let of_kind = |kind| -> Vec<*mut ff::AVStream> {
                streams
                    .iter()
                    .copied()
                    .filter(|&s| (*(*s).codecpar).codec_type == kind)
                    .collect()
            };
            let videos = of_kind(ff::AVMediaType::AVMEDIA_TYPE_VIDEO);
            let audios = of_kind(ff::AVMediaType::AVMEDIA_TYPE_AUDIO);
            let video = match videos.as_slice() {
                [v] => *v,
                [] => return Err(refuse("no video track".into())),
                _ => {
                    return Err(refuse(format!(
                        "{} video tracks: which one 0.1.11 takes is not read yet",
                        videos.len()
                    )));
                }
            };
            if audios.len() > 1 {
                return Err(refuse(format!(
                    "{} sound tracks: which one 0.1.11 takes is not read yet",
                    audios.len()
                )));
            }
            let params = (*video).codecpar;
            let codec = video_codec_name((*params).codec_id).ok_or_else(|| {
                let name =
                    CStr::from_ptr(ff::avcodec_get_name((*params).codec_id)).to_string_lossy();
                refuse(format!(
                    "the video codec {name}: its name in 0.1.11's record is not measured yet"
                ))
            })?;
            let audio_codec = match audios.first() {
                None => None,
                Some(&a) => {
                    let id = (*(*a).codecpar).codec_id;
                    let name = audio_codec_name(id).ok_or_else(|| {
                        let name = CStr::from_ptr(ff::avcodec_get_name(id)).to_string_lossy();
                        refuse(format!("the sound codec {name}: its name in 0.1.11's record is not measured yet"))
                    })?;
                    Some(name.to_string())
                }
            };
            // the display size: a quarter turn in the track's matrix swaps the two
            let (mut width, mut height) = ((*params).width as u32, (*params).height as u32);
            let side = ff::av_packet_side_data_get(
                (*params).coded_side_data,
                (*params).nb_coded_side_data,
                ff::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
            );
            if !side.is_null() && (*side).size >= 36 {
                let matrix: [i32; 9] = std::array::from_fn(|i| {
                    i32::from_ne_bytes(
                        std::slice::from_raw_parts((*side).data.add(i * 4), 4)
                            .try_into()
                            .unwrap(),
                    )
                });
                if let Some(turn) = display_rotation(&matrix) {
                    let quarter = (turn / 90.0).round();
                    if (turn - quarter * 90.0).abs() > 0.5 {
                        return Err(refuse(format!("a turn of {turn}° that is not a quarter")));
                    }
                    if (quarter as i64).rem_euclid(2) == 1 && mutation != 3 {
                        std::mem::swap(&mut width, &mut height);
                    }
                }
            }
            let fps_fraction = frame_rate(format, video, mutation == 5)?;
            let duration = if mutation == 1 {
                (*format).duration as f64 / ff::AV_TIME_BASE as f64
            } else {
                last_packets_end(format, &streams)?
            };
            let encoder = ff::av_dict_get((*format).metadata, c"encoder".as_ptr(), ptr::null(), 0);
            let drone_model = if encoder.is_null() || mutation == 4 {
                None
            } else {
                dji_model(&CStr::from_ptr((*encoder).value).to_string_lossy())
            };
            let audio_name = audio_codec.clone();
            Ok(LibraryRecord {
                mime_type: mime_type(
                    &path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default(),
                ),
                duration,
                width,
                height,
                codec: codec.to_string(),
                bitrate: average_bitrate(size, duration),
                audio_codec_supported: audio_codec_supported(audio_name.as_deref()),
                audio_codec,
                drone_model,
                fps: f64::from(fps_fraction.0) / f64::from(fps_fraction.1),
                fps_fraction,
            })
        })();
        ff::avformat_close_input(&mut format);
        record
    }
}

/// The standard rates a measured rate is taken to (D20: v2's own reading): every whole rate up to 480 and every one of
/// them slowed by 1000/1001 (NTSC's 23.976, 29.97, 59.94, 119.88 ...).
fn standard_rates() -> impl Iterator<Item = (u32, u32)> {
    (1..=480u32).flat_map(|k| [(k, 1), (k * 1000, 1001)])
}

/// How near a measured rate must be to a standard one to be taken as it: a twentieth of a percent (29.97 and 30 are a
/// tenth apart).
const SNAP: f64 = 5e-4;

/// A video's frame rate, read v2's own way (D20, 27 Nov 2026; not mediabunny's estimate, whose code is MPL-2.0): the
/// presentation times of its first packets (up to 240), sorted, their median step in the stream's time base, the rate
/// that step gives, taken to the nearest standard rate within [`SNAP`] (a constant-rate clip's own fraction, exactly;
/// a jittered one's, the rate the eye sees). A clip of one frame takes FFmpeg's average rate, or 30. `mean` takes the
/// mean step instead (a check's mutation).
///
/// # Safety
/// `format` is an open format context and `video` one of its streams.
unsafe fn frame_rate(
    format: *mut ff::AVFormatContext,
    video: *mut ff::AVStream,
    mean: bool,
) -> Result<(u32, u32), DecodeError> {
    unsafe {
        let r = ff::av_seek_frame(format, (*video).index, 0, ff::AVSEEK_FLAG_BACKWARD as i32);
        if r < 0 {
            return Err(av_error("av_seek_frame", r));
        }
        let mut times = Vec::new();
        let mut packet = ff::av_packet_alloc();
        if packet.is_null() {
            return Err(plain_error("av_packet_alloc", "out of memory"));
        }
        while times.len() < 240 {
            let r = ff::av_read_frame(format, packet);
            if r == ff::AVERROR_EOF {
                break;
            }
            if r < 0 {
                ff::av_packet_free(&mut packet);
                return Err(av_error("av_read_frame", r));
            }
            if (*packet).stream_index == (*video).index && (*packet).pts != ff::AV_NOPTS_VALUE {
                times.push((*packet).pts);
            }
            ff::av_packet_unref(packet);
        }
        ff::av_packet_free(&mut packet);
        times.sort_unstable();
        times.dedup();
        let mut steps: Vec<i64> = times.windows(2).map(|w| w[1] - w[0]).collect();
        let tb = (*video).time_base;
        let measured = if steps.is_empty() {
            let avg = (*video).avg_frame_rate;
            if avg.num > 0 && avg.den > 0 {
                f64::from(avg.num) / f64::from(avg.den)
            } else {
                30.0
            }
        } else {
            steps.sort_unstable();
            let step = if mean {
                steps.iter().sum::<i64>() as f64 / steps.len() as f64
            } else {
                steps[steps.len() / 2] as f64
            };
            f64::from(tb.den) / (step * f64::from(tb.num))
        };
        let near = standard_rates()
            .map(|(n, d)| {
                (
                    n,
                    d,
                    (f64::from(n) / f64::from(d) - measured).abs() / measured,
                )
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .expect("standard rates");
        if near.2 <= SNAP {
            return Ok((near.0, near.1));
        }
        // off every standard rate: the measured one, in thousandths
        Ok(((measured * 1000.0).round().max(1.0) as u32, 1000))
    }
}

/// mediabunny's `computeDuration` over `streams`: for each, its packet with the latest time, that time plus its
/// duration, in its time base; the latest of them. Read
/// from a keyframe five seconds before the container's end, so a clip of gigabytes is not read whole (the latest packet
/// is in the last group of pictures).
///
/// # Safety
/// `format` is an open format context whose streams include `streams`.
unsafe fn last_packets_end(
    format: *mut ff::AVFormatContext,
    streams: &[*mut ff::AVStream],
) -> Result<f64, DecodeError> {
    unsafe {
        let total = (*format).duration;
        let from = if total > 0 {
            (total - 5 * ff::AV_TIME_BASE as i64).max(0)
        } else {
            0
        };
        let r = ff::av_seek_frame(format, -1, from, ff::AVSEEK_FLAG_BACKWARD as i32);
        if r < 0 {
            return Err(av_error("av_seek_frame", r));
        }
        let mut latest: Vec<Option<(i64, i64)>> = vec![None; streams.len()];
        let mut packet = ff::av_packet_alloc();
        if packet.is_null() {
            return Err(plain_error("av_packet_alloc", "out of memory"));
        }
        loop {
            let r = ff::av_read_frame(format, packet);
            if r == ff::AVERROR_EOF {
                break;
            }
            if r < 0 {
                ff::av_packet_free(&mut packet);
                return Err(av_error("av_read_frame", r));
            }
            let index = (*packet).stream_index;
            if let Some(k) = streams.iter().position(|&s| (*s).index == index) {
                let (pts, duration) = ((*packet).pts, (*packet).duration);
                if pts != ff::AV_NOPTS_VALUE && latest[k].is_none_or(|(p, _)| pts > p) {
                    latest[k] = Some((pts, duration));
                }
            }
            ff::av_packet_unref(packet);
        }
        ff::av_packet_free(&mut packet);
        let mut end = 0.0f64;
        for (k, &s) in streams.iter().enumerate() {
            let tb = (*s).time_base;
            if tb.num != 1 {
                return Err(plain_error(
                    "probe",
                    format!(
                        "a time base of {}/{}: not measured against 0.1.11 yet",
                        tb.num, tb.den
                    ),
                ));
            }
            if let Some((pts, duration)) = latest[k] {
                // mediabunny's `roundToDivisor(timestamp + duration, timeResolution)`: the end's ticks over the rate
                end = end.max((pts + duration) as f64 / f64::from(tb.den));
            }
        }
        Ok(end)
    }
}

fn image_dimensions_from_header(path: &Path) -> Option<(u32, u32)> {
    let mut file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.by_ref().take(65536).read_to_end(&mut buf).ok()?;
    if buf.starts_with(b"\x89PNG\r\n\x1a\n") {
        let decoder = png::Decoder::new(std::io::Cursor::new(&buf));
        if let Ok(reader) = decoder.read_info() {
            let info = reader.info();
            return Some((info.width, info.height));
        }
    }
    if (buf.starts_with(b"GIF87a") || buf.starts_with(b"GIF89a")) && buf.len() >= 10 {
        let w = u16::from_le_bytes([buf[6], buf[7]]) as u32;
        let h = u16::from_le_bytes([buf[8], buf[9]]) as u32;
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    if buf.starts_with(b"RIFF") && buf.get(8..12) == Some(b"WEBP") {
        if buf.get(12..16) == Some(b"VP8 ") && buf.len() >= 30 {
            let w = (u16::from_le_bytes([buf[26], buf[27]]) & 0x3fff) as u32;
            let h = (u16::from_le_bytes([buf[28], buf[29]]) & 0x3fff) as u32;
            return Some((w, h));
        }
        if buf.get(12..16) == Some(b"VP8X") && buf.len() >= 30 {
            let w = 1 + (buf[24] as u32 | ((buf[25] as u32) << 8) | ((buf[26] as u32) << 16));
            let h = 1 + (buf[27] as u32 | ((buf[28] as u32) << 8) | ((buf[29] as u32) << 16));
            return Some((w, h));
        }
    }
    if buf.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        while i + 9 < buf.len() {
            if buf[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = buf[i + 1];
            if marker == 0xd9 || marker == 0xda {
                break;
            }
            let len = u16::from_be_bytes([buf[i + 2], buf[i + 3]]) as usize;
            if len < 2 || i + 2 + len > buf.len() {
                break;
            }
            if matches!(
                marker,
                0xc0 | 0xc1
                    | 0xc2
                    | 0xc3
                    | 0xc5
                    | 0xc6
                    | 0xc7
                    | 0xc9
                    | 0xca
                    | 0xcb
                    | 0xcd
                    | 0xce
                    | 0xcf
            ) && len >= 7
            {
                let h = u16::from_be_bytes([buf[i + 5], buf[i + 6]]) as u32;
                let w = u16::from_be_bytes([buf[i + 7], buf[i + 8]]) as u32;
                if w > 0 && h > 0 {
                    return Some((w, h));
                }
            }
            i += 2 + len;
        }
    }
    None
}

unsafe fn stream_rotation_degrees(params: *const ff::AVCodecParameters) -> f64 {
    unsafe {
        let side = ff::av_packet_side_data_get(
            (*params).coded_side_data,
            (*params).nb_coded_side_data,
            ff::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
        );
        if side.is_null() || (*side).size < 36 {
            return 0.0;
        }
        let matrix: [i32; 9] = std::array::from_fn(|i| {
            i32::from_ne_bytes(
                std::slice::from_raw_parts((*side).data.add(i * 4), 4)
                    .try_into()
                    .unwrap(),
            )
        });
        display_rotation(&matrix).unwrap_or(0.0)
    }
}

/// Probes any supported media file (video, audio-only, or still image) with FFmpeg and header inspection.
pub fn probe_media(path: &Path) -> Result<MediaProbe, DecodeError> {
    checked_build()?;
    let refuse = |what: String| plain_error("probe", what);
    let size = std::fs::metadata(path)
        .map_err(|e| refuse(format!("{}: {e}", path.display())))?
        .len();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mime = mime_type(&file_name);

    if mime.starts_with("image/")
        && let Some((width, height)) = image_dimensions_from_header(path)
    {
        return Ok(MediaProbe {
            media_type: "image".into(),
            mime_type: mime,
            duration: 0.0,
            width,
            height,
            fps: 0.0,
            fps_fraction: (0, 1),
            codec: None,
            bitrate: 0,
            bit_depth: None,
            audio_codec: None,
            audio_codec_supported: true,
            audio_sample_rate: None,
            audio_channels: None,
            drone_model: None,
            rotation_degrees: 0.0,
            is_vfr: false,
            frame_rate_is_constant: true,
            min_fps: 0.0,
            max_fps: 0.0,
            gop_interval: 0.0,
            keyframe_timestamps: Vec::new(),
        });
    }

    let c_path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| refuse("path has a NUL".into()))?;
    // SAFETY: format context is opened, inspected, and freed cleanly on every exit path.
    unsafe {
        let mut format: *mut ff::AVFormatContext = ptr::null_mut();
        let r = ff::avformat_open_input(&mut format, c_path.as_ptr(), ptr::null(), ptr::null_mut());
        if r < 0 {
            return Err(av_error("avformat_open_input", r));
        }
        let result = (|| {
            let r = ff::avformat_find_stream_info(format, ptr::null_mut());
            if r < 0 {
                return Err(av_error("avformat_find_stream_info", r));
            }
            let streams: Vec<*mut ff::AVStream> = (0..(*format).nb_streams as usize)
                .map(|i| *(*format).streams.add(i))
                .filter(|&s| (*s).disposition & ff::AV_DISPOSITION_ATTACHED_PIC as i32 == 0)
                .collect();
            let video = streams
                .iter()
                .copied()
                .find(|&s| (*(*s).codecpar).codec_type == ff::AVMediaType::AVMEDIA_TYPE_VIDEO);
            let audio = streams
                .iter()
                .copied()
                .find(|&s| (*(*s).codecpar).codec_type == ff::AVMediaType::AVMEDIA_TYPE_AUDIO);
            if video.is_none() && audio.is_none() {
                return Err(refuse("no video or audio track".into()));
            }

            let media_type = if video.is_some() {
                "video".to_string()
            } else {
                "audio".to_string()
            };

            let (width, height, codec, bit_depth, rotation_degrees, fps_fraction, fps) =
                if let Some(v) = video {
                    let params = (*v).codecpar;
                    let mut w = (*params).width.max(0) as u32;
                    let mut h = (*params).height.max(0) as u32;
                    let rot = stream_rotation_degrees(params);
                    let quarter = (rot / 90.0).round();
                    if (rot - quarter * 90.0).abs() <= 0.5 && (quarter as i64).rem_euclid(2) == 1 {
                        std::mem::swap(&mut w, &mut h);
                    }
                    let codec_name = video_codec_name((*params).codec_id)
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            CStr::from_ptr(ff::avcodec_get_name((*params).codec_id))
                                .to_string_lossy()
                                .to_string()
                        });
                    let pix_desc =
                        ff::av_pix_fmt_desc_get((*params).format as ff::AVPixelFormat::Type);
                    let depth = if !pix_desc.is_null() && (*pix_desc).comp[0].depth > 0 {
                        Some((*pix_desc).comp[0].depth as u32)
                    } else {
                        Some(8)
                    };
                    let fps_frac = frame_rate(format, v, false).unwrap_or((30, 1));
                    let fps_val = f64::from(fps_frac.0) / f64::from(fps_frac.1.max(1));
                    (w, h, Some(codec_name), depth, rot, fps_frac, fps_val)
                } else {
                    (0, 0, None, None, 0.0, (0, 1), 0.0)
                };

            let (audio_codec, audio_sample_rate, audio_channels) = if let Some(a) = audio {
                let ap = (*a).codecpar;
                let name = audio_codec_name((*ap).codec_id)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| {
                        CStr::from_ptr(ff::avcodec_get_name((*ap).codec_id))
                            .to_string_lossy()
                            .to_string()
                    });
                let sr = ((*ap).sample_rate > 0).then_some((*ap).sample_rate as u32);
                let ch =
                    ((*ap).ch_layout.nb_channels > 0).then_some((*ap).ch_layout.nb_channels as u32);
                (Some(name), sr, ch)
            } else {
                (None, None, None)
            };

            let mut duration = if (*format).duration > 0 && (*format).duration != ff::AV_NOPTS_VALUE
            {
                (*format).duration as f64 / ff::AV_TIME_BASE as f64
            } else {
                0.0
            };

            let encoder_tag =
                ff::av_dict_get((*format).metadata, c"encoder".as_ptr(), ptr::null(), 0);
            let drone_model = if encoder_tag.is_null() {
                None
            } else {
                dji_model(&CStr::from_ptr((*encoder_tag).value).to_string_lossy())
            };

            let (
                is_vfr,
                frame_rate_is_constant,
                min_fps,
                max_fps,
                gop_interval,
                keyframe_timestamps,
            ) = if video.is_some() {
                if let Ok(index) = VideoIndex::build(path) {
                    if let Some(last) = index.entries.last() {
                        duration = duration.max(last.pts_seconds);
                    }
                    let m = index.metrics;
                    (
                        m.is_vfr,
                        m.frame_rate_is_constant,
                        m.min_fps,
                        m.max_fps,
                        m.gop_interval_seconds,
                        m.keyframe_timestamps,
                    )
                } else {
                    (false, true, fps, fps, 0.0, Vec::new())
                }
            } else {
                (false, true, 0.0, 0.0, 0.0, Vec::new())
            };

            let audio_supported = audio_codec_supported(audio_codec.as_deref());
            let bitrate = average_bitrate(size, duration);

            Ok(MediaProbe {
                media_type,
                mime_type: mime,
                duration,
                width,
                height,
                fps,
                fps_fraction,
                codec,
                bitrate,
                bit_depth,
                audio_codec,
                audio_codec_supported: audio_supported,
                audio_sample_rate,
                audio_channels,
                drone_model,
                rotation_degrees,
                is_vfr,
                frame_rate_is_constant,
                min_fps,
                max_fps,
                gop_interval,
                keyframe_timestamps,
            })
        })();
        ff::avformat_close_input(&mut format);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_fields_0_1_11_computes_without_the_file() {
        assert_eq!(mime_type("DJI_0001.MP4"), "video/mp4");
        assert_eq!(mime_type("clip.mov"), "video/quicktime");
        assert_eq!(mime_type("noext"), "");
        assert_eq!(average_bitrate(1000, 3.0), 2667);
        assert_eq!(average_bitrate(0, 3.0), 0);
        assert!(audio_codec_supported(Some("aac")));
        assert!(!audio_codec_supported(Some(" DTS ")));
        assert!(audio_codec_supported(None));
        assert_eq!(dji_model("DJI Avata2  "), Some("DJI Avata2".into()));
        assert_eq!(
            dji_model("made by DJI Mavic 3 Pro-"),
            Some("DJI Mavic 3 Pro".into())
        );
        assert_eq!(dji_model("XDJI Avata2"), None);
        assert_eq!(dji_model("Lavf63.1.102"), None);
    }

    #[test]
    fn probes_video_and_still_image() {
        let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../editor-engine/tests/fixtures/testsrc2-256x144-30fps.mp4");
        let video = probe_media(&fixture).expect("probe video fixture");
        assert_eq!(video.media_type, "video");
        assert_eq!(video.mime_type, "video/mp4");
        assert_eq!((video.width, video.height), (256, 144));
        assert!(video.fps > 29.0 && video.fps < 31.0);
        assert!(video.duration > 0.0);
        assert!(!video.keyframe_timestamps.is_empty());

        let img_path = std::env::temp_dir().join(format!(
            "editor-media-probe-test-{}.png",
            std::process::id()
        ));
        {
            let file = File::create(&img_path).expect("create temp png");
            let mut enc = png::Encoder::new(file, 16, 12);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().expect("png header");
            writer
                .write_image_data(&vec![128u8; 16 * 12 * 4])
                .expect("png data");
        }
        let img = probe_media(&img_path).expect("probe still image");
        let _ = std::fs::remove_file(&img_path);
        assert_eq!(img.media_type, "image");
        assert_eq!(img.mime_type, "image/png");
        assert_eq!((img.width, img.height), (16, 12));
    }
}
