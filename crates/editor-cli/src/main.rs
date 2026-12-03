//! `editor`: the v2 engine without a window or Chromium (Master Plan v8, Step 1's headless entry point; the CLI of
//! section 10 grows from here).
//!
//!   editor probe <file>                              what the file's video stream is, which decoder v2 decodes it
//!                                                    with, and what 0.1.11's media library records for it, as JSON
//!   editor frame <file> --at <seconds> --out <png>   the frame on screen at that time, rendered on the GPU
//!                [--assume-transfer bt709|srgb]      what to take when the file does not say its transfer
//!   editor render <project.json> --frame <n> --out <png> --media <id>=<file>...
//!                                                    a frame of a 0.1.11 project, as 0.1.11 draws it
//!
//! `render` reads the project file with v2's project reader and draws the frame with the engine's scene
//! (`editor_engine::scene::FrameDrawer`): video layers from their files (`--media`, one per media id the project uses),
//! image layers from PNG files the same way; what the engine does not draw yet is refused by name. Held to 0.1.11's
//! frames by `v2/gates/m1-video`.
//!
//! `frame` decodes with the platform's hardware decoder, imports the frame without a copy, converts it to the working
//! space (linear Rec.2020) and from there to an 8-bit sRGB picture: the same passes the editor will use, not a
//! separate CPU path.

use editor_core::project::{Content, Project};
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::source::{self, Policy, backend_for};
use editor_engine::video::Videos;
use editor_gpu::color::{ChromaFilter, Conversion, LinearToSrgb8, YuvToLinear};
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_media::decode::VideoDecoder;
use editor_media::probe::{library_record, probe_media};
use editor_media::thumbnail::{extract_filmstrip, extract_thumbnail};
use editor_types::{Primaries, Transfer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let result = match args.first().map(String::as_str) {
        Some("probe") if args.len() >= 2 => probe(Path::new(&args[1])),
        Some("waveform") if args.len() >= 2 => (|| -> Result<(), String> {
            let rate = flag("--rate")
                .map(|v| {
                    v.parse::<u32>()
                        .map_err(|_| format!("--rate wants integer, got {v:?}"))
                })
                .transpose()?
                .unwrap_or(500);
            waveform(Path::new(&args[1]), rate)
        })(),
        Some("thumbnail") if args.len() >= 2 => match (flag("--at"), flag("--out")) {
            (Some(at), Some(out)) => (|| -> Result<(), String> {
                let at_s = at
                    .parse::<f64>()
                    .map_err(|_| format!("--at wants seconds, got {at:?}"))?;
                let width = flag("--width")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--width wants pixels, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(320);
                let height = flag("--height")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--height wants pixels, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(180);
                thumbnail(
                    Path::new(&args[1]),
                    at_s,
                    width,
                    height,
                    &PathBuf::from(out),
                )
            })(),
            _ => Err("thumbnail needs --at <seconds> and --out <file.png>".into()),
        },
        Some("filmstrip") if args.len() >= 2 => match flag("--out-dir") {
            Some(out_dir) => (|| -> Result<(), String> {
                let count = flag("--count")
                    .map(|v| {
                        v.parse::<usize>()
                            .map_err(|_| format!("--count wants integer, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(10);
                let width = flag("--width")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--width wants pixels, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(160);
                let height = flag("--height")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--height wants pixels, got {v:?}"))
                    })
                    .transpose()?
                    .unwrap_or(90);
                filmstrip(
                    Path::new(&args[1]),
                    Path::new(&out_dir),
                    count,
                    width,
                    height,
                )
            })(),
            None => Err("filmstrip needs --out-dir <dir>".into()),
        },
        Some("proxy") if args.len() >= 2 => match flag("--out") {
            Some(out) => (|| -> Result<(), String> {
                let max_width = flag("--max-width")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--max-width wants pixels, got {v:?}"))
                    })
                    .transpose()?;
                let max_height = flag("--max-height")
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("--max-height wants pixels, got {v:?}"))
                    })
                    .transpose()?;
                let bit_rate = flag("--bitrate")
                    .map(|v| {
                        v.parse::<i64>()
                            .map_err(|_| format!("--bitrate wants bps, got {v:?}"))
                    })
                    .transpose()?;
                let gop_size = flag("--gop")
                    .map(|v| {
                        v.parse::<i32>()
                            .map_err(|_| format!("--gop wants frames, got {v:?}"))
                    })
                    .transpose()?;
                proxy(
                    Path::new(&args[1]),
                    &PathBuf::from(out),
                    max_width,
                    max_height,
                    bit_rate,
                    gop_size,
                )
            })(),
            None => Err("proxy needs --out <file.mp4>".into()),
        },
        Some("frame") if args.len() >= 2 => match (flag("--at"), flag("--out")) {
            (Some(at), Some(out)) => match (
                at.parse::<f64>(),
                assumption(flag("--assume-transfer").as_deref()),
            ) {
                (Ok(at), Ok(assume)) => frame(
                    Path::new(&args[1]),
                    at,
                    &PathBuf::from(out),
                    assume,
                    flag("--reading").as_deref() == Some("scene"),
                ),
                (Err(_), _) => Err(format!("--at wants seconds, got {at:?}")),
                (_, Err(e)) => Err(e),
            },
            _ => Err("frame needs --at <seconds> and --out <file.png>".into()),
        },
        Some("render") if args.len() >= 2 => match (flag("--frame"), flag("--out")) {
            (Some(n), Some(out)) => match n.parse::<i64>() {
                Ok(n) => media_flags(&args)
                    .and_then(|media| render(Path::new(&args[1]), n, &PathBuf::from(out), &media)),
                Err(_) => Err(format!("--frame wants a whole frame, got {n:?}")),
            },
            _ => Err("render needs --frame <n> and --out <file.png>".into()),
        },
        Some("export") if args.len() >= 2 => match flag("--out") {
            Some(out) => {
                let number = |name: &str, fallback: Option<f64>| -> Result<Option<f64>, String> {
                    match flag(name) {
                        Some(v) => v
                            .parse::<f64>()
                            .map(Some)
                            .map_err(|_| format!("{name} wants a number, got {v:?}")),
                        None => Ok(fallback),
                    }
                };
                (|| {
                    let from = number("--from", Some(0.0))?.unwrap_or(0.0) as i64;
                    let to = number("--to", None)?.map(|t| t as i64);
                    let bpp = number("--bits-per-pixel", Some(0.3))?.unwrap_or(0.3);
                    let scale = number("--scale", None)?;
                    let width = number("--width", None)?.map(|v| v as u32);
                    let height = number("--height", None)?.map(|v| v as u32);
                    let bit_rate = number("--bitrate", None)?.map(|v| v.round() as i64);
                    let audio_bit_rate = number("--audio-bitrate", None)?.map(|v| v.round() as i64);
                    let codec = flag("--codec");
                    let audio_codec = flag("--audio-codec");
                    let media = media_flags(&args)?;
                    export(
                        Path::new(&args[1]),
                        &PathBuf::from(out),
                        &media,
                        from,
                        to,
                        bpp,
                        scale,
                        width,
                        height,
                        bit_rate,
                        audio_bit_rate,
                        codec.as_deref(),
                        audio_codec.as_deref(),
                    )
                })()
            }
            None => Err("export needs --out <file.mp4|.mov>".into()),
        },
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("editor: {e}");
            ExitCode::FAILURE
        }
    }
}

const USAGE: &str = "usage: editor probe <file>\n       editor thumbnail <file> --at <seconds> --out <file.png> [--width W] [--height H]\n       editor filmstrip <file> --out-dir <dir> [--count N] [--width W] [--height H]\n       editor proxy <file> --out <file.mp4> [--max-width W] [--max-height H] [--bitrate BPS] [--gop G]\n       editor frame <file> --at <seconds> --out <file.png> [--assume-transfer bt709|srgb] [--reading scene]\n       editor render <project.json> --frame <n> --out <file.png> --media <id>=<file>...\n       editor export <project.json> --out <file> --media <id>=<file>... [--from <n>] [--to <n>] [--codec hevc_main10|h264|prores_422|prores_422_hq] [--audio-codec aac|pcm_s16le|pcm_s24le|none] [--bitrate <bps>] [--audio-bitrate <bps>] [--width W --height H] [--bits-per-pixel <b>] [--scale <1|0.666|0.5>]";

/// `editor export`: frames `from..to` (the project's end when `to` is absent) of the project exported to `out` (M2's
/// export base: HEVC Main 10 by the platform's hardware encoder, `editor_engine::export`).
fn resolve_project_media(
    project_file: &Path,
    project: &Project,
    explicit: &HashMap<String, PathBuf>,
) -> HashMap<String, PathBuf> {
    let base = project_file.parent().unwrap_or_else(|| Path::new("."));
    let mut resolved = HashMap::new();
    for (id, raw) in &project.media {
        let p = Path::new(raw);
        resolved.insert(
            id.clone(),
            if p.is_relative() {
                base.join(p)
            } else {
                p.to_path_buf()
            },
        );
    }
    resolved.extend(explicit.iter().map(|(k, v)| (k.clone(), v.clone())));
    resolved
}

#[allow(clippy::too_many_arguments)]
fn export(
    project_file: &Path,
    out: &Path,
    media: &HashMap<String, PathBuf>,
    from: i64,
    to: Option<i64>,
    bits_per_pixel: f64,
    scale: Option<f64>,
    width: Option<u32>,
    height: Option<u32>,
    bit_rate: Option<i64>,
    audio_bit_rate: Option<i64>,
    codec: Option<&str>,
    audio_codec: Option<&str>,
) -> Result<(), String> {
    use editor_engine::export::{
        ExportAudioCodec, ExportCodec, ExportOptions, export_project_with_options,
    };
    let text = std::fs::read_to_string(project_file)
        .map_err(|e| format!("{}: {e}", project_file.display()))?;
    let project = Project::parse(&text).map_err(|e| e.0)?;
    let resolved_media = resolve_project_media(project_file, &project, media);
    let to = to.unwrap_or_else(|| project.length_in_frames());
    let size = match (width, height, scale) {
        (Some(w), Some(h), _) => Some((w, h)),
        (Some(_), None, _) | (None, Some(_), _) => {
            return Err("--width and --height must be passed together".into());
        }
        (None, None, Some(s)) => Some(editor_engine::export::scaled_export_size(
            (project.width, project.height),
            s,
        )),
        (None, None, None) => None,
    };
    let parsed_codec = match codec {
        Some(c) => ExportCodec::from_str_id(c).ok_or_else(|| format!("unknown --codec {c:?}"))?,
        None => ExportCodec::HevcMain10,
    };
    let has_audio = project
        .audio()
        .map(|a| !a.clips.is_empty())
        .unwrap_or(false);
    let parsed_audio = match audio_codec {
        Some(a) => ExportAudioCodec::from_str_id(a)
            .ok_or_else(|| format!("unknown --audio-codec {a:?}"))?,
        None => {
            if has_audio {
                ExportAudioCodec::Aac
            } else {
                ExportAudioCodec::None
            }
        }
    };
    let options = ExportOptions {
        codec: parsed_codec,
        audio_codec: parsed_audio,
        bits_per_pixel,
        bit_rate,
        audio_bit_rate: audio_bit_rate.unwrap_or(192_000),
        size,
    };
    let gpu = Gpu::new(false)?;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let started = std::time::Instant::now();
    let done = export_project_with_options(
        &gpu,
        &project,
        resolved_media,
        from..to,
        out,
        &options,
        &cancel,
        |_| {},
    )?;
    let seconds = started.elapsed().as_secs_f64();
    println!(
        "editor: {} frames of {} exported to {} ({}x{}, {}, audio={}, {} audio samples, {} bytes, {:.1} frames a second)",
        done.frames,
        project_file.display(),
        out.display(),
        done.size.0,
        done.size.1,
        done.codec.as_str(),
        done.audio_codec.as_str(),
        done.audio_samples,
        done.bytes,
        done.frames as f64 / seconds
    );
    Ok(())
}

/// An IEEE half float's value.
fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((h >> 10) & 0x1f);
    let fraction = f32::from(h & 0x3ff);
    sign * match exponent {
        0 => fraction * 2f32.powi(-24),
        31 => f32::INFINITY,
        e => (1.0 + fraction / 1024.0) * 2f32.powi(e - 15),
    }
}

/// Every `--media <id>=<file>` given.
fn media_flags(args: &[String]) -> Result<HashMap<String, PathBuf>, String> {
    let mut media = HashMap::new();
    for (i, a) in args.iter().enumerate() {
        if a != "--media" {
            continue;
        }
        let value = args.get(i + 1).ok_or("--media wants <id>=<file>")?;
        let (id, file) = value
            .split_once('=')
            .ok_or_else(|| format!("--media wants <id>=<file>, got {value:?}"))?;
        media.insert(id.to_string(), PathBuf::from(file));
    }
    Ok(media)
}

/// A frame of a 0.1.11 project drawn by the engine's scene into a PNG (the module's notes).
fn render(
    project_file: &Path,
    frame: i64,
    out: &Path,
    media: &HashMap<String, PathBuf>,
) -> Result<(), String> {
    let json = std::fs::read_to_string(project_file)
        .map_err(|e| format!("{}: {e}", project_file.display()))?;
    let project = Project::parse(&json).map_err(|e| e.0)?;
    let resolved_media = resolve_project_media(project_file, &project, media);
    let gpu = Gpu::new(false)?;
    let importer = Importer::new(&gpu).map_err(|e| e.0)?;
    // the media every layer uses, the root's and its sub-compositions', each with its file
    let mut videos_used = HashMap::new();
    let mut pictures = HashMap::new();
    let layers = project.layers().iter().chain(
        project
            .compositions
            .values()
            .flat_map(|c| c.timeline.layers()),
    );
    for layer in layers {
        let (id, video) = match &layer.content {
            Content::Video { media_id, .. } => (media_id, true),
            Content::Image { media_id } => (media_id, false),
            _ => continue,
        };
        let file = resolved_media
            .get(id)
            .ok_or_else(|| format!("the media `{id}` has no file (--media {id}=<file>)"))?;
        if video {
            videos_used.insert(id.clone(), file.clone());
        } else if !pictures.contains_key(id) {
            let (rgba, size) = editor_media::picture::read_png(file)?;
            pictures.insert(
                id.clone(),
                (Picture::upload(&gpu.device, &gpu.queue, &rgba, size), size),
            );
        }
    }
    let videos = Videos::new(&gpu.device, &gpu.queue, &importer, videos_used);
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let frame_from_path =
        |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &std::path::Path, s: f64| {
            videos.frame_from_path(e, l, k, p, s)
        };
    let orig_path = |m: &str| videos.original_path(m);
    let format = wgpu::TextureFormat::Rgba32Float;
    let retime = editor_engine::retime::RetimePasses::new(wgpu::TextureFormat::Rgba16Float);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&frame_from_path),
        original_path: Some(&orig_path),
        resolved_path: None,
        stages: None,
        queue: Some(&gpu.queue),
        retime: Some(&retime),
        source_cache: None,
    };
    let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
    // read at the precision the compositor computes in, then rounded to 8 bits as 0.1.11's canvas is
    let compositor = Compositor::new(&gpu.device, format);
    let pool = compositor.pool().clone();
    // effects, adjustment layers, corner pin, text/shapes/captions and all 44 transitions (M4 + M6)
    let effects = editor_engine::kits::Effects::with_pool(&gpu.device, format, pool.clone())?;
    let effect_kit = effects.kit();
    let texts = editor_engine::kits::Texts::new(&gpu.device, format);
    let text_kit = texts.kit(&gpu.queue);
    let transitions =
        editor_engine::kits::Transitions::with_pool(&gpu.device, format, pool.clone())?;
    let transition_kit = transitions.kit();
    let pin = editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, format, pool);
    let drawer = FrameDrawer {
        device: &gpu.device,
        compositor: &compositor,
        format,
        project: &project,
        pictures: &picture_of,
        place: &place,
        text: Some(&text_kit),
        lottie: None,
        transitions: Some(&transition_kit),
        effects: Some(&effect_kit),
        pin: Some(&pin),
        video: Some(&kit),
    };
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let placed = match drawer.layers(&mut encoder, frame) {
        Ok(p) => p,
        Err(e) => {
            drop(encoder);
            videos.abandon();
            return Err(format!("frame {frame}: {e}"));
        }
    };
    let (width, height) = (project.width, project.height);
    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("canvas"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let resolved = drawer.resolve(&placed)?;
    compositor.encode_layers(
        &gpu.device,
        &mut encoder,
        &canvas,
        project.background,
        &resolved,
    );
    let row = (width * 16).next_multiple_of(256);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("render readback"),
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        canvas.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        canvas.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    // the video frames' leases, after the submit that carried them
    videos.retire(&gpu.queue);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    let data = slice.get_mapped_range().map_err(|e| format!("{e:?}"))?;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width * 4 {
            let at = (y * row + x * 4) as usize;
            let v = f32::from_le_bytes(data[at..at + 4].try_into().expect("4 bytes")) * 255.0;
            pixels.push(v.round().clamp(0.0, 255.0) as u8);
        }
    }
    drop(data);
    let file = std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .and_then(|mut w| w.write_image_data(&pixels))
        .map_err(|e| e.to_string())?;
    // a stream the hardware decoder refused, decoded in software: said by name
    for (id, refusal) in videos.refusals() {
        eprintln!("editor: the media `{id}` was decoded in software: {refusal}");
    }
    eprintln!(
        "editor: frame {frame} of {} ({} layer(s)), {width}x{height}, written to {}",
        project_file.display(),
        resolved.len(),
        out.display()
    );
    Ok(())
}

/// What to take for a stream that does not say its transfer function or primaries: nothing unless asked. `bt709`
/// reads the codes through BT.709's camera curve; `srgb` treats them as display-referred sRGB values (what a browser
/// shows). Either assumes BT.709 primaries. The choice is the editor's, so it is never made silently.
fn assumption(value: Option<&str>) -> Result<Option<Transfer>, String> {
    match value {
        None => Ok(None),
        Some("bt709") => Ok(Some(Transfer::Bt709)),
        Some("srgb") => Ok(Some(Transfer::Srgb)),
        Some(other) => Err(format!("--assume-transfer is bt709 or srgb, not {other:?}")),
    }
}

fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn probe(path: &Path) -> Result<(), String> {
    let mp = probe_media(path).map_err(|e| e.to_string())?;
    let opt_num = |v: Option<u32>| v.map(|x| x.to_string()).unwrap_or_else(|| "null".into());
    let opt_str = |v: Option<&str>| v.map(json_str).unwrap_or_else(|| "null".into());

    if mp.media_type != "video" {
        println!(
            "{{\"file\": {}, \"mediaType\": {}, \"mimeType\": {}, \"width\": {}, \"height\": {}, \"durationSeconds\": {:.6}, \"audioCodec\": {}, \"audioSampleRate\": {}, \"audioChannels\": {}}}",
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
    // which decoder v2 decodes it with (the engine's opening policy), and its first frame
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

fn thumbnail(path: &Path, at: f64, width: u32, height: u32, out: &Path) -> Result<(), String> {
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

fn filmstrip(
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

fn proxy(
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

/// `editor frame`: the frame shown at `at`, as the product reads it (D17: the codes taken as display values, chroma
/// interpolated where the codec sites it), or, with `scene`, through the stream's own transfer function (the reading
/// D17 set aside, kept for the passthrough parity's comparison of the two).
fn frame(
    path: &Path,
    at: f64,
    out: &Path,
    assume: Option<Transfer>,
    scene: bool,
) -> Result<(), String> {
    let gpu = Gpu::new(false)?;
    let importer = Importer::new(&gpu).map_err(|e| e.0)?;
    let mut decoder =
        VideoDecoder::open(path, backend_for(&importer)).map_err(|e| e.to_string())?;
    let decoded = decoder
        .frame_at(at)
        .map_err(|e| e.to_string())?
        .ok_or("no frame at that time")?;
    let mut info = decoded.info;
    if let Some(transfer) = assume {
        let mut assumed = Vec::new();
        if info.color.transfer == Transfer::Unspecified {
            info.color.transfer = transfer;
            assumed.push(format!("transfer {transfer:?}"));
        }
        if info.color.primaries == Primaries::Unspecified {
            info.color.primaries = Primaries::Bt709;
            assumed.push("primaries Bt709".into());
        }
        if !assumed.is_empty() {
            eprintln!(
                "editor: the file does not say its {}; assumed as asked",
                assumed.join(" and ")
            );
        }
    }
    // A picture to look at: chroma interpolated where the codec sites it, as a player shows it.
    let conv = if scene {
        Conversion::for_frame(info.format, info.color).map_err(|e| e.0)?
    } else {
        Conversion::display_referred(info.format, info.color).map_err(|e| e.to_string())?
    }
    .with_chroma(ChromaFilter::Bilinear);
    let lease = importer
        .import_surface(&gpu.device, decoded.surface, info)
        .map_err(|e| e.0)?;
    let linear = YuvToLinear::output_texture(
        &gpu.device,
        &info,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
    );
    let srgb = LinearToSrgb8::output_texture(&gpu.device, info.width, info.height);
    let to_srgb = LinearToSrgb8::new(&gpu.device);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    YuvToLinear::new(&gpu.device).encode(&gpu.device, &mut encoder, &lease.planes, &conv, &linear);
    // the scene reading's values are linear light, written through sRGB's encoding; the product's are display values
    // already, written as codes (`round(v x 255)`, as `editor render` writes the compositor's)
    let (read, texel) = if scene {
        to_srgb.encode(&gpu.device, &mut encoder, &linear, &srgb);
        (&srgb, 4)
    } else {
        (&linear, 8)
    };
    let (width, height) = (info.width, info.height);
    let row = width * texel;
    let padded = row.div_ceil(256) * 256;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("png readback"),
        size: padded as u64 * height as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        read.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        read.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    lease.retire(&gpu.queue);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    let data = slice.get_mapped_range().map_err(|e| format!("{e:?}"))?;
    let mut pixels = Vec::with_capacity((width * 4 * height) as usize);
    for y in 0..height as usize {
        let line = &data[y * padded as usize..y * padded as usize + row as usize];
        if texel == 4 {
            pixels.extend_from_slice(line);
        } else {
            for (i, half) in line.as_chunks::<2>().0.iter().enumerate() {
                pixels.push(if i % 4 == 3 {
                    255
                } else {
                    let v = half_to_f32(u16::from_le_bytes(*half));
                    (v * 255.0).round().clamp(0.0, 255.0) as u8
                });
            }
        }
    }
    drop(data);
    let file = std::fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    png.write_header()
        .and_then(|mut w| w.write_image_data(&pixels))
        .map_err(|e| e.to_string())?;
    eprintln!(
        "editor: frame at {at} s (pts {}, {:.6} s) of {}, {width}x{height} {:?} {:?}, written to {}",
        info.pts,
        info.seconds(),
        path.display(),
        info.format,
        info.color,
        out.display()
    );
    Ok(())
}

fn waveform(path: &Path, rate: u32) -> Result<(), String> {
    let wf = editor_media::audio::extract_waveform_peaks(path, rate).map_err(|e| e.to_string())?;
    let max_peak = wf.peaks.iter().copied().fold(0.0_f32, f32::max);
    println!(
        "{{\"duration\":{:.6},\"samplesPerSecond\":{},\"count\":{},\"maxPeak\":{:.6}}}",
        wf.duration,
        wf.samples_per_second,
        wf.peaks.len(),
        max_peak
    );
    Ok(())
}
