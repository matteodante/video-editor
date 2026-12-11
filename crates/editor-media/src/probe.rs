use crate::decode::{DecodeError, av_error, checked_build, plain_error};
use crate::index::VideoIndex;
use editor_ffmpeg_sys as ff;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::ptr;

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

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryRecord {
    pub mime_type: String,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub bitrate: u64,
    pub audio_codec: Option<String>,
    pub audio_codec_supported: bool,
    pub drone_model: Option<String>,
    pub fps: f64,
    pub fps_fraction: (u32, u32),
}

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

pub fn mime_type(file_name: &str) -> String {
    let lower = file_name.to_lowercase();
    let ext = lower.rfind('.').map(|i| &lower[i..]);
    ext.and_then(|e| EXTENSION_TO_MIME.iter().find(|(x, _)| *x == e))
        .map(|(_, m)| m.to_string())
        .unwrap_or_default()
}

pub fn average_bitrate(size: u64, duration: f64) -> u64 {
    if size == 0 || !(duration.is_finite() && duration > 0.0) {
        return 0;
    }
    ((size as f64 * 8.0) / duration).round() as u64
}

const UNSUPPORTED_AUDIO_CODECS: &[&str] =
    &["dts", "dtsc", "dtse", "dtsh", "dtsl", "truehd", "mlpa"];

pub fn audio_codec_supported(codec: Option<&str>) -> bool {
    let Some(codec) = codec else { return true };
    let normalized = codec.to_lowercase();
    let normalized = normalized.trim();
    !UNSUPPORTED_AUDIO_CODECS
        .iter()
        .any(|u| normalized.contains(u))
}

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

fn video_codec_name(id: ff::AVCodecID::Type) -> Option<&'static str> {
    use ff::AVCodecID as C;
    Some(match id {
        C::AV_CODEC_ID_H264 => "avc",
        C::AV_CODEC_ID_HEVC => "hevc",
        C::AV_CODEC_ID_VP9 => "vp9",
        C::AV_CODEC_ID_AV1 => "av1",
        C::AV_CODEC_ID_PRORES => "prores",
        C::AV_CODEC_ID_MPEG2VIDEO | C::AV_CODEC_ID_MPEG4 => "unknown",
        _ => return None,
    })
}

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

pub fn library_record(path: &Path) -> Result<LibraryRecord, DecodeError> {
    checked_build()?;
    let refuse = |what: String| plain_error("probe", what);
    let size = std::fs::metadata(path)
        .map_err(|e| refuse(format!("{}: {e}", path.display())))?
        .len();
    let c_path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| refuse("path has a NUL".into()))?;
    // SAFETY: one format context opened, read and closed on every path; streams and packets read within it.
    unsafe {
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
            let (mut width, mut height) = ((*params).width as u32, (*params).height as u32);
            let side = ff::av_packet_side_data_get(
                (*params).coded_side_data,
                (*params).nb_coded_side_data,
                ff::AVPacketSideDataType::AV_PKT_DATA_DISPLAYMATRIX,
            );
            if !side.is_null() && (*side).size >= 36 {
                let matrix: [i32; 9] = std::array::from_fn(|i| {
                    let p = (*side).data.add(i * 4);
                    i32::from_ne_bytes([*p, *p.add(1), *p.add(2), *p.add(3)])
                });
                if let Some(turn) = display_rotation(&matrix) {
                    let quarter = (turn / 90.0).round();
                    if (turn - quarter * 90.0).abs() > 0.5 {
                        return Err(refuse(format!("a turn of {turn}° that is not a quarter")));
                    }
                    if (quarter as i64).rem_euclid(2) == 1 {
                        std::mem::swap(&mut width, &mut height);
                    }
                }
            }
            let fps_fraction = frame_rate(format, video)?;
            let duration = last_packets_end(format, &streams)?;
            let encoder = ff::av_dict_get((*format).metadata, c"encoder".as_ptr(), ptr::null(), 0);
            let drone_model = if encoder.is_null() {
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

fn standard_rates() -> impl Iterator<Item = (u32, u32)> {
    (1..=480u32).flat_map(|k| [(k, 1), (k * 1000, 1001)])
}

const SNAP: f64 = 5e-4;

/// A video's frame rate, read v2's own way (D20, 27 Nov 2026; not mediabunny's estimate, whose code is MPL-2.0): the
/// presentation times of its first packets (up to 240), sorted, their median step in the stream's time base, the rate
/// that step gives, taken to the nearest standard rate within [`SNAP`] (a constant-rate clip's own fraction, exactly;
/// a jittered one's, the rate the eye sees). A clip of one frame takes FFmpeg's average rate, or 30.
///
/// # Safety
/// `format` is an open format context and `video` one of its streams.
unsafe fn frame_rate(
    format: *mut ff::AVFormatContext,
    video: *mut ff::AVStream,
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
            let step = steps[steps.len() / 2] as f64;
            f64::from(tb.den) / (step * f64::from(tb.num))
        };
        if let Some(near) = standard_rates()
            .map(|(n, d)| {
                (
                    n,
                    d,
                    (f64::from(n) / f64::from(d) - measured).abs() / measured,
                )
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            && near.2 <= SNAP
        {
            return Ok((near.0, near.1));
        }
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
            let p = (*side).data.add(i * 4);
            i32::from_ne_bytes([*p, *p.add(1), *p.add(2), *p.add(3)])
        });
        display_rotation(&matrix).unwrap_or(0.0)
    }
}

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
                    let fps_frac = frame_rate(format, v).unwrap_or((30, 1));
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MasteringDisplayInfo {
    /// CIE 1931 xy chromaticity of mastering display primaries in `(R, G, B)` order as `(num, den)`.
    pub display_primaries: [[(i32, i32); 2]; 3],
    /// CIE 1931 xy chromaticity of the mastering display white point as `[(num, den); 2]`.
    pub white_point: [(i32, i32); 2],
    /// Minimum mastering luminance (cd/m²) as `(num, den)`.
    pub min_luminance: (i32, i32),
    /// Maximum mastering luminance (cd/m²) as `(num, den)`.
    pub max_luminance: (i32, i32),
    pub has_primaries: bool,
    pub has_luminance: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentLightInfo {
    pub max_cll: u32,
    pub max_fall: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoStreamColorMetadata {
    /// Raw FFmpeg / ITU-T H.273 `AVColorPrimaries` value.
    pub color_primaries: u32,
    /// Raw FFmpeg / ITU-T H.273 `AVColorTransferCharacteristic` value.
    pub color_trc: u32,
    /// Raw FFmpeg / ITU-T H.273 `AVColorSpace` value.
    pub color_space: u32,
    /// Raw FFmpeg `AVColorRange` value.
    pub color_range: u32,
    pub mastering_display: Option<MasteringDisplayInfo>,
    pub content_light_level: Option<ContentLightInfo>,
}

/// Reads the first video stream's colour tagging and HDR10 static side data directly from the container's
/// `AVCodecParameters` via libavformat.
#[allow(
    clippy::unnecessary_cast,
    reason = "bindgen types FFmpeg C enums as u32 with clang on macOS and as i32 with MSVC"
)]
pub fn probe_video_color_metadata(path: &Path) -> Result<VideoStreamColorMetadata, DecodeError> {
    checked_build()?;
    let c_path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| plain_error("probe_video_color_metadata", "path has a NUL"))?;
    // SAFETY: format context is opened, inspected read-only, and closed on every exit path.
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
            let video = (0..(*format).nb_streams as usize)
                .map(|i| *(*format).streams.add(i))
                .find(|&s| {
                    (*(*s).codecpar).codec_type == ff::AVMediaType::AVMEDIA_TYPE_VIDEO
                        && (*s).disposition & ff::AV_DISPOSITION_ATTACHED_PIC as i32 == 0
                })
                .ok_or_else(|| plain_error("probe_video_color_metadata", "no video stream"))?;
            let params = (*video).codecpar;
            let mdm_side = ff::av_packet_side_data_get(
                (*params).coded_side_data,
                (*params).nb_coded_side_data,
                ff::AVPacketSideDataType::AV_PKT_DATA_MASTERING_DISPLAY_METADATA,
            );
            let mastering_display = if !mdm_side.is_null()
                && (*mdm_side).size >= std::mem::size_of::<ff::AVMasteringDisplayMetadata>()
            {
                let mdm =
                    ptr::read_unaligned((*mdm_side).data as *const ff::AVMasteringDisplayMetadata);
                let r = |q: ff::AVRational| (q.num, q.den);
                Some(MasteringDisplayInfo {
                    display_primaries: [
                        [
                            r(mdm.display_primaries[0][0]),
                            r(mdm.display_primaries[0][1]),
                        ],
                        [
                            r(mdm.display_primaries[1][0]),
                            r(mdm.display_primaries[1][1]),
                        ],
                        [
                            r(mdm.display_primaries[2][0]),
                            r(mdm.display_primaries[2][1]),
                        ],
                    ],
                    white_point: [r(mdm.white_point[0]), r(mdm.white_point[1])],
                    min_luminance: r(mdm.min_luminance),
                    max_luminance: r(mdm.max_luminance),
                    has_primaries: mdm.has_primaries != 0,
                    has_luminance: mdm.has_luminance != 0,
                })
            } else {
                None
            };
            let cll_side = ff::av_packet_side_data_get(
                (*params).coded_side_data,
                (*params).nb_coded_side_data,
                ff::AVPacketSideDataType::AV_PKT_DATA_CONTENT_LIGHT_LEVEL,
            );
            let content_light_level = if !cll_side.is_null()
                && (*cll_side).size >= std::mem::size_of::<ff::AVContentLightMetadata>()
            {
                let cll =
                    ptr::read_unaligned((*cll_side).data as *const ff::AVContentLightMetadata);
                Some(ContentLightInfo {
                    max_cll: cll.MaxCLL,
                    max_fall: cll.MaxFALL,
                })
            } else {
                None
            };
            Ok(VideoStreamColorMetadata {
                color_primaries: (*params).color_primaries as u32,
                color_trc: (*params).color_trc as u32,
                color_space: (*params).color_space as u32,
                color_range: (*params).color_range as u32,
                mastering_display,
                content_light_level,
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
