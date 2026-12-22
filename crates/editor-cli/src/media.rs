//! `editor probe`, `thumbnail`, `filmstrip` and `proxy`: what a media file is, and small pictures or a light copy of it.

use crate::json_str;
use editor_engine::source::{self, Policy};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_media::decode::VideoDecoder;
use editor_media::probe::{library_record, probe_media};
use editor_media::thumbnail::{extract_filmstrip, extract_thumbnail};
use serde::Serialize;
use std::path::Path;

/// What a media library keeps about a file: the same names and values the desktop host's probe returns.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MediaRecord {
    media_type: String,
    mime_type: String,
    duration: f64,
    width: u32,
    height: u32,
    fps: f64,
    codec: Option<String>,
    bitrate: u64,
    audio_codec: Option<String>,
    audio_codec_supported: bool,
    audio_channels: Option<u32>,
    drone_model: Option<String>,
    frame_rate_is_constant: bool,
    min_fps: f64,
    max_fps: f64,
    gop_interval: f64,
    keyframe_timestamps: Vec<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

/// `editor probe --record`: the file's library record, without opening a GPU.
pub fn record(path: &Path) -> Result<(), String> {
    let mp = probe_media(path).map_err(|e| e.to_string())?;
    let record = MediaRecord {
        media_type: mp.media_type,
        mime_type: mp.mime_type,
        duration: mp.duration,
        width: mp.width,
        height: mp.height,
        fps: mp.fps,
        codec: mp.codec,
        bitrate: mp.bitrate,
        audio_codec: mp.audio_codec,
        audio_codec_supported: mp.audio_codec_supported,
        audio_channels: mp.audio_channels,
        drone_model: mp.drone_model,
        frame_rate_is_constant: mp.frame_rate_is_constant,
        min_fps: mp.min_fps,
        max_fps: mp.max_fps,
        gop_interval: mp.gop_interval,
        keyframe_timestamps: mp.keyframe_timestamps,
        warnings: mp.warnings,
    };
    println!(
        "{}",
        serde_json::to_string(&record).map_err(|e| e.to_string())?
    );
    Ok(())
}

pub fn probe(path: &Path) -> Result<(), String> {
    let mp = probe_media(path).map_err(|e| e.to_string())?;
    let opt_num = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or_else(|| "null".into());
    let opt_str = |v: Option<&str>| v.map(json_str).unwrap_or_else(|| "null".into());

    if mp.media_type != "video" {
        let warnings_json = if mp.warnings.is_empty() {
            String::new()
        } else {
            let list = serde_json::to_string(&mp.warnings).map_err(|e| e.to_string())?;
            format!(", \"warnings\": {list}")
        };
        println!(
            "{{\"file\": {}, \"mediaType\": {}, \"mimeType\": {}, \"width\": {}, \"height\": {}, \"durationSeconds\": {:.6}, \"audioCodec\": {}, \"audioSampleRate\": {}, \"audioChannels\": {}{warnings_json}}}",
            json_str(&path.display().to_string()),
            json_str(&mp.media_type),
            json_str(&mp.mime_type),
            mp.width,
            mp.height,
            mp.duration,
            opt_str(mp.audio_codec.as_deref()),
            opt_num(mp.audio_sample_rate),
            opt_num(mp.audio_channels),
        );
        return Ok(());
    }

    let info = VideoDecoder::probe(path).map_err(|e| e.to_string())?;
    let gpu = Gpu::new(false)?;
    let importer = Importer::new(&gpu).map_err(|e| e.0)?;
    let (decoded_by, first) = match source::open(&importer, path, Policy::Fallback) {
        Ok(mut decoder) => {
            let by = match decoder.refusal() {
                None => "hardware".to_string(),
                Some(r) => format!("software: {r}"),
            };
            let first = decoder.next_frame()?.map(|f| *f.info());
            (by, first)
        }
        Err(e) => (format!("refused: {e}"), None),
    };
    let rate = info
        .frame_rate
        .map(|r| format!("[{}, {}]", r.num, r.den))
        .unwrap_or_else(|| "null".into());
    let first_field = |f: &dyn Fn(&editor_types::FrameInfo) -> String| {
        first.as_ref().map(f).unwrap_or_else(|| "null".into())
    };
    let library = match library_record(path) {
        Ok(r) => {
            let audio = r
                .audio_codec
                .as_ref()
                .map(|c| format!(", \"audioCodec\": {}", json_str(c)))
                .unwrap_or_default();
            let drone = r
                .drone_model
                .as_ref()
                .map(|d| format!(", \"droneModel\": {}", json_str(d)))
                .unwrap_or_default();
            format!(
                "{{\"mimeType\": {}, \"duration\": {}, \"width\": {}, \"height\": {}, \"fps\": {}, \"fpsFraction\": [{}, {}], \"codec\": {}, \"bitrate\": {}{audio}, \"audioCodecSupported\": {}{drone}, \"bitDepth\": {}, \"isVfr\": {}, \"frameRateIsConstant\": {}, \"minFps\": {:.3}, \"maxFps\": {:.3}, \"gopInterval\": {:.4}, \"keyframeCount\": {}}}",
                json_str(&r.mime_type),
                r.duration,
                r.width,
                r.height,
                r.fps,
                r.fps_fraction.0,
                r.fps_fraction.1,
                json_str(&r.codec),
                r.bitrate,
                r.audio_codec_supported,
                opt_num(mp.bit_depth),
                mp.is_vfr,
                mp.frame_rate_is_constant,
                mp.min_fps,
                mp.max_fps,
                mp.gop_interval,
                mp.keyframe_timestamps.len(),
            )
        }
        Err(e) => format!("{{\"refused\": {}}}", json_str(&e.to_string())),
    };
    println!(
        "{{\"file\": {}, \"mediaType\": {}, \"codec\": {}, \"width\": {}, \"height\": {}, \"bitDepth\": {}, \"rotationDegrees\": {:.1}, \"timeBase\": [{}, {}], \"frameRate\": {rate}, \"durationSeconds\": {}, \"pixelFormat\": {}, \"color\": {}, \"decodedBy\": {}, \"isVfr\": {}, \"gopInterval\": {:.4}, \"keyframeCount\": {}, \"audioSampleRate\": {}, \"audioChannels\": {}, \"library\": {library}}}",
        json_str(&path.display().to_string()),
        json_str(&mp.media_type),
        json_str(&info.codec),
        info.width,
        info.height,
        opt_num(mp.bit_depth),
        mp.rotation_degrees,
        info.time_base.num,
        info.time_base.den,
        info.duration_seconds
            .map(|d| format!("{d:.6}"))
            .unwrap_or_else(|| "null".into()),
        first_field(&|f| json_str(&format!("{:?}", f.format))),
        first_field(&|f| json_str(&format!("{:?}", f.color))),
        json_str(&decoded_by),
        mp.is_vfr,
        mp.gop_interval,
        mp.keyframe_timestamps.len(),
        opt_num(mp.audio_sample_rate),
        opt_num(mp.audio_channels),
    );
    Ok(())
}

/// Prints the beats and bars of a file as JSON, or `null` when it has no beat.
pub fn beats(
    path: &Path,
    models: &Path,
    runtime: &Path,
    known: &editor_engine::beats::KnownSong,
) -> Result<(), String> {
    let found = editor_engine::beats::song_beats(path, models, runtime, known)?;
    println!(
        "{}",
        serde_json::to_string(&found).map_err(|e| e.to_string())?
    );
    Ok(())
}

pub fn thumbnail(path: &Path, at: f64, width: u32, height: u32, out: &Path) -> Result<(), String> {
    let bytes = extract_thumbnail(path, at, width, height).map_err(|e| e.to_string())?;
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(out, &bytes.png).map_err(|e| format!("{}: {e}", out.display()))?;
    println!(
        "{{\"out\": {}, \"width\": {width}, \"height\": {height}, \"at\": {at:.3}, \"bytes\": {}}}",
        json_str(&out.display().to_string()),
        bytes.png.len()
    );
    Ok(())
}

pub fn filmstrip(
    path: &Path,
    out_dir: &Path,
    count: usize,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let mp = probe_media(path).map_err(|e| e.to_string())?;
    let n = count.max(1);
    let dur = mp.duration.max(0.0);
    let timestamps: Vec<f64> = (0..n)
        .map(|i| {
            if n == 1 || dur <= 0.0 {
                0.0
            } else {
                (i as f64 + 0.5) * dur / (n as f64)
            }
        })
        .collect();
    let tiles = extract_filmstrip(path, &timestamps, width, height, Some(out_dir))
        .map_err(|e| e.to_string())?;
    println!(
        "{{\"outDir\": {}, \"tiles\": {}, \"width\": {width}, \"height\": {height}}}",
        json_str(&out_dir.display().to_string()),
        tiles.len()
    );
    Ok(())
}

pub fn proxy(
    source: &Path,
    out: &Path,
    max_width: Option<u32>,
    max_height: Option<u32>,
    bit_rate: Option<i64>,
    gop_size: Option<i32>,
) -> Result<(), String> {
    let mut opts = editor_engine::proxy::ProxyOptions::default();
    if let Some(w) = max_width {
        opts.max_width = w;
    }
    if let Some(h) = max_height {
        opts.max_height = h;
    }
    if let Some(b) = bit_rate {
        opts.bit_rate = b;
    }
    if let Some(g) = gop_size {
        opts.gop_size = g;
    }
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let summary = editor_engine::proxy::generate_proxy(source, out, &opts, &cancel, |_| {})?;
    println!(
        "{{\"out\": {}, \"width\": {}, \"height\": {}, \"frames\": {}, \"bytes\": {}, \"codec\": {}}}",
        json_str(&summary.path.display().to_string()),
        summary.width,
        summary.height,
        summary.frames,
        summary.bytes,
        json_str(&summary.codec)
    );
    Ok(())
}
