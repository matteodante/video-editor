use editor_core::lottie::LottieTiming;
use editor_core::project::Project;
use editor_engine::disk_cache::{DEFAULT_DISK_CACHE_QUOTA_BYTES, DiskCacheConfig};
use editor_engine::lottie::LottieKit;
use editor_engine::render_graph::TwoTierNodeCache;
use editor_engine::scene::{FrameDrawer, VideoKit, place};
use editor_engine::source::{self, Policy, backend_for};
use editor_engine::video::Videos;
use editor_gpu::color::{ChromaFilter, Conversion, LinearToSrgb8, YuvToLinear};
use editor_gpu::compositing::Compositor;
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::working::WorkingFormat;
use editor_types::{Primaries, Transfer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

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
pub(super) fn export(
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
    alpha: Option<&str>,
    hdr: Option<&str>,
    no_edit_list: bool,
) -> Result<(), String> {
    use editor_engine::export::{
        ExportAudioCodec, ExportCodec, ExportHdr, ExportOptions, export_project_with_alpha_options,
    };
    let text = std::fs::read_to_string(project_file)
        .map_err(|e| format!("{}: {e}", project_file.display()))?;
    let project = editor_core::project::RenderProject::parse(&text).map_err(|e| e.0)?;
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
    let parsed_alpha = match alpha {
        Some(a) => editor_types::AlphaMode::parse(a).ok_or_else(|| {
            format!("unknown --alpha {a:?} (expected none, straight, premultiplied)")
        })?,
        None => parsed_codec.default_alpha_mode(),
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
                parsed_codec.default_audio_codec()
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
        hdr: hdr
            .map(|h| ExportHdr::from_str_id(h).ok_or_else(|| format!("unknown --hdr {h:?}")))
            .transpose()?,
        no_edit_list,
    };
    let gpu = Gpu::new(false)?;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let started = std::time::Instant::now();
    let done = export_project_with_alpha_options(
        &gpu,
        &project,
        resolved_media,
        from..to,
        out,
        &options,
        parsed_alpha,
        &cancel,
        |_| {},
    )?;
    let seconds = started.elapsed().as_secs_f64();
    let loudness = done
        .loudness
        .map(|l| {
            format!(
                ", mix {} LUFS integrated, {} dBTP true-peak",
                lufs_text(l.integrated),
                lufs_text(l.true_peak_db)
            )
        })
        .unwrap_or_default();
    println!(
        "editor: {} frames of {} exported to {} ({}x{}, {}, alpha={}, audio={}, {} audio samples, {} bytes, {:.1} frames a second, {} working format{loudness})",
        done.frames,
        project_file.display(),
        out.display(),
        done.size.0,
        done.size.1,
        done.codec.as_str(),
        parsed_alpha.as_str(),
        done.audio_codec.as_str(),
        done.audio_samples,
        done.bytes,
        done.frames as f64 / seconds,
        done.working_format.as_str()
    );
    Ok(())
}

pub(super) fn run_render_queue(args: &[String]) -> Result<(), String> {
    use editor_engine::export::{ExportAudioCodec, ExportCodec, ExportHdr};
    use editor_engine::render_queue::{DefaultExportExecutor, RenderQueue, RenderQueueJobSpec};

    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let store = flag("--store").ok_or("render-queue needs --store <render-queue.json>")?;
    let store_path = PathBuf::from(&store);
    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "list" => {
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let json = serde_json::to_string_pretty(&q.snapshot())
                .map_err(|e| format!("serialize render queue: {e}"))?;
            println!("{json}");
            Ok(())
        }
        "enqueue" => {
            let project_arg = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .ok_or("render-queue enqueue needs <project.json>")?;
            let out = flag("--out").ok_or("render-queue enqueue needs --out <file|dir>")?;
            let project_file = Path::new(project_arg);
            let text = std::fs::read_to_string(project_file)
                .map_err(|e| format!("{}: {e}", project_file.display()))?;
            let project = editor_core::project::RenderProject::parse(&text).map_err(|e| e.0)?;
            let explicit_media = media_flags(args)?;
            let resolved_media = resolve_project_media(project_file, &project, &explicit_media);
            let codec = match flag("--codec") {
                Some(c) => {
                    ExportCodec::from_str_id(&c).ok_or_else(|| format!("unknown --codec {c:?}"))?
                }
                None => ExportCodec::HevcMain10,
            };
            let alpha = match flag("--alpha") {
                Some(a) => editor_types::AlphaMode::parse(&a)
                    .ok_or_else(|| format!("unknown --alpha {a:?}"))?,
                None => codec.default_alpha_mode(),
            };
            let has_audio = project
                .audio()
                .map(|a| !a.clips.is_empty())
                .unwrap_or(false);
            let audio_codec = match flag("--audio-codec") {
                Some(a) => ExportAudioCodec::from_str_id(&a)
                    .ok_or_else(|| format!("unknown --audio-codec {a:?}"))?,
                None => {
                    if has_audio {
                        codec.default_audio_codec()
                    } else {
                        ExportAudioCodec::None
                    }
                }
            };
            let hdr = flag("--hdr")
                .map(|h| ExportHdr::from_str_id(&h).ok_or_else(|| format!("unknown --hdr {h:?}")))
                .transpose()?
                .map(|h| h.as_str().to_string());
            let parse_i64 = |name: &str| -> Result<Option<i64>, String> {
                flag(name)
                    .map(|v| {
                        v.parse::<i64>()
                            .map_err(|_| format!("{name} wants integer, got {v:?}"))
                    })
                    .transpose()
            };
            let parse_u32 = |name: &str| -> Result<Option<u32>, String> {
                flag(name)
                    .map(|v| {
                        v.parse::<u32>()
                            .map_err(|_| format!("{name} wants integer, got {v:?}"))
                    })
                    .transpose()
            };
            let name = flag("--name").unwrap_or_else(|| {
                Path::new(&out)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Export")
                    .to_string()
            });
            let spec = RenderQueueJobSpec {
                name,
                project_id: None,
                project_fps: None,
                project_json: text,
                media_files: resolved_media,
                out_path: PathBuf::from(&out),
                codec: codec.as_str().to_string(),
                audio_codec: audio_codec.as_str().to_string(),
                alpha_mode: alpha.as_str().to_string(),
                hdr,
                width: parse_u32("--width")?,
                height: parse_u32("--height")?,
                bits_per_pixel: 0.25,
                bit_rate: parse_i64("--bitrate")?,
                audio_bit_rate: parse_i64("--audio-bitrate")?.unwrap_or(192_000),
                from_frame: parse_i64("--from")?,
                to_frame: parse_i64("--to")?,
                overwrite: true,
                no_edit_list: args.iter().any(|a| a == "--no-edit-list"),
            };
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let job = q.enqueue(spec)?;
            let json = serde_json::to_string_pretty(&job)
                .map_err(|e| format!("serialize queued job: {e}"))?;
            println!("{json}");
            Ok(())
        }
        "run" => {
            let q = RenderQueue::open(&store_path)?;
            q.set_paused(false)?;
            loop {
                let snap = q.snapshot();
                let pending = snap
                    .jobs
                    .iter()
                    .any(|j| matches!(j.status.as_str(), "queued" | "running"));
                if !pending {
                    let json = serde_json::to_string_pretty(&snap)
                        .map_err(|e| format!("serialize render queue: {e}"))?;
                    println!("{json}");
                    q.shutdown();
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        "cancel" => {
            let id = flag("--id").ok_or("render-queue cancel needs --id <job-id>")?;
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let ok = q.cancel(&id)?;
            println!("{{\"cancelled\":{ok}}}");
            Ok(())
        }
        "retry" => {
            let id = flag("--id").ok_or("render-queue retry needs --id <job-id>")?;
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let ok = q.retry(&id)?;
            println!("{{\"retried\":{ok}}}");
            Ok(())
        }
        "remove" => {
            let id = flag("--id").ok_or("render-queue remove needs --id <job-id>")?;
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let ok = q.remove(&id)?;
            println!("{{\"removed\":{ok}}}");
            Ok(())
        }
        "clear-completed" => {
            let q = RenderQueue::open_with_executor(
                &store_path,
                std::sync::Arc::new(DefaultExportExecutor::default()),
                false,
            )?;
            let cleared = q.clear_completed()?;
            println!("{{\"cleared\":{cleared}}}");
            Ok(())
        }
        other => Err(format!(
            "unknown render-queue subcommand {other:?} (expected list, enqueue, run, cancel, retry, remove, clear-completed)"
        )),
    }
}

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

pub(super) fn media_flags(args: &[String]) -> Result<HashMap<String, PathBuf>, String> {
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

pub(super) fn render(
    project_file: &Path,
    frame: i64,
    out: &Path,
    media: &HashMap<String, PathBuf>,
    omit_guide_layers: bool,
    cache_dir: Option<&Path>,
    cache_quota_mb: Option<u64>,
) -> Result<(), String> {
    let json = std::fs::read_to_string(project_file)
        .map_err(|e| format!("{}: {e}", project_file.display()))?;
    let project = editor_core::project::RenderProject::parse(&json).map_err(|e| e.0)?;
    let resolved_media = resolve_project_media(project_file, &project, media);
    let missing_media =
        |media_id: &str| format!("the media `{media_id}` has no file (--media {media_id}=<file>)");
    let gpu = Gpu::new(false)?;
    let importer = Importer::new(&gpu).map_err(|e| e.0)?;
    let editor_engine::svg_targets::PreloadedFrameMedia {
        videos: videos_used,
        pictures,
        lotties: lottie_files,
    } = editor_engine::svg_targets::preload_frame_media(
        &gpu,
        &project,
        frame,
        &resolved_media,
        Some(&missing_media),
    )?;
    // The canvas is 32-bit float in either working format; the project's format picks the passes' precision.
    let working = editor_engine::kits::working_format_for(&gpu.device, project.working_format);
    let videos =
        Videos::new(&gpu.device, &gpu.queue, &importer, videos_used).with_working_format(working);
    let color = editor_engine::color_kit::kit_for(&gpu.device, &project, &videos)?;
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
    let frame_from_path =
        |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &std::path::Path, s: f64| {
            videos.frame_from_path(e, l, k, p, s)
        };
    let orig_path = |m: &str| resolved_media.get(m).cloned();
    let format = wgpu::TextureFormat::Rgba32Float;
    let retime = editor_engine::retime::RetimePasses::new(working);
    let kit = VideoKit {
        frames: &frames,
        frame_from_path: Some(&frame_from_path),
        original_path: Some(&orig_path),
        resolved_path: None,
        stages: None,
        queue: Some(&gpu.queue),
        retime: Some(&retime),
        require_providers: true,
    };
    let picture_of = |id: &str| pictures.get(id).map(|(p, s)| (p, *s));
    let compositor = Compositor::new(&gpu.device, format, working);
    let pool = compositor.pool().clone();
    let effects =
        editor_engine::kits::Effects::with_pool(&gpu.device, format, working, pool.clone())?;
    let effect_kit = effects.kit();
    let texts = editor_engine::kits::Texts::new(&gpu.device, format);
    let text_kit = texts.kit(&gpu.queue);
    let lotties = LottieKit::new(lottie_files);
    let lottie_frames =
        |id: &str, timing: &LottieTiming, local: i64, fps: f64, size: (u32, u32)| {
            lotties.frame(&gpu.device, &gpu.queue, id, timing, local, fps, size)
        };
    let transitions =
        editor_engine::kits::Transitions::with_pool(&gpu.device, format, working, pool.clone())?;
    let transition_kit = transitions.kit();
    let pin = editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, format, pool);
    let node_cache = cache_dir
        .map(|dir| {
            let quota_bytes = cache_quota_mb
                .map(|mb| mb.saturating_mul(1024 * 1024))
                .unwrap_or(DEFAULT_DISK_CACHE_QUOTA_BYTES);
            TwoTierNodeCache::open(
                256 * 1024 * 1024,
                Some(DiskCacheConfig::with_dir(dir, quota_bytes)),
            )
        })
        .transpose()?;
    let drawer = FrameDrawer {
        device: &gpu.device,
        queue: Some(&gpu.queue),
        compositor: &compositor,
        format,
        project: &project,
        pictures: &picture_of,
        place: &place,
        text: Some(&text_kit),
        lottie: Some(&lottie_frames),
        transitions: Some(&transition_kit),
        effects: Some(&effect_kit),
        pin: Some(&pin),
        video: Some(&kit),
        media_paths: Some(&resolved_media),
        node_cache: node_cache.as_ref(),
        svg_cache: None,
        color: color.as_ref(),
    };
    let (width, height) = (project.width, project.height);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let (placed, mut diag) = match drawer.layers_with_diagnostics(
        &mut encoder,
        frame,
        (width, height),
        omit_guide_layers,
    ) {
        Ok(p) => p,
        Err(e) => {
            drop(encoder);
            videos.abandon();
            return Err(format!("frame {frame}: {e}"));
        }
    };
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
    drawer.composite_frame(
        &mut encoder,
        &canvas,
        &resolved,
        editor_engine::color_kit::OutputTarget::Sdr,
    )?;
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
    texts.after_submit();
    videos.retire(&gpu.queue);
    if let Some(cache) = &node_cache {
        cache.flush_pending_disk_writes(&gpu.device)?;
        let (vram_bytes, ssd_bytes) = cache.snapshot_sizes();
        diag.vram_bytes = vram_bytes;
        diag.ssd_bytes = ssd_bytes;
        eprintln!(
            "render-cache: {{\"totalNodes\":{},\"vramHits\":{},\"ssdHits\":{},\"renderedNodes\":{},\"vramBytes\":{},\"ssdBytes\":{}}}",
            diag.total_nodes,
            diag.vram_hits,
            diag.ssd_hits,
            diag.rendered_nodes,
            diag.vram_bytes,
            diag.ssd_bytes
        );
    }
    let data = map_read_buffer(&gpu.device, &buffer)?;
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let row_start = (y * row) as usize;
        let row_end = row_start + (width * 16) as usize;
        for chunk in data[row_start..row_end].as_chunks::<4>().0 {
            let v = f32::from_le_bytes(*chunk) * 255.0;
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

pub(super) fn assumption(value: Option<&str>) -> Result<Option<Transfer>, String> {
    match value {
        None => Ok(None),
        Some("bt709") => Ok(Some(Transfer::Bt709)),
        Some("srgb") => Ok(Some(Transfer::Srgb)),
        Some(other) => Err(format!("--assume-transfer is bt709 or srgb, not {other:?}")),
    }
}

pub(super) fn frame(
    path: &Path,
    at: f64,
    out: &Path,
    assume: Option<Transfer>,
    scene: bool,
) -> Result<(), String> {
    let gpu = Gpu::new(false)?;
    let importer = Importer::new(&gpu).map_err(|e| e.0)?;
    let backend = backend_for(&importer)?;
    let (_decoder, shown) = source::open_at(backend, path, Policy::Fallback, at)?;
    let decoded = shown.ok_or("no frame at that time")?;
    let mut info = *decoded.info();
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
    let conv = if scene {
        Conversion::for_frame(info.format, info.color).map_err(|e| e.0)?
    } else {
        Conversion::display_referred(info.format, info.color).map_err(|e| e.to_string())?
    }
    .with_chroma(ChromaFilter::Bilinear);
    let lease = source::import(&importer, &gpu.device, &gpu.queue, decoded)?;
    let linear = YuvToLinear::output_texture(
        &gpu.device,
        &info,
        WorkingFormat::Float16,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
    );
    let srgb = LinearToSrgb8::output_texture(&gpu.device, info.width, info.height);
    let to_srgb = LinearToSrgb8::new(&gpu.device);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    YuvToLinear::new(&gpu.device, WorkingFormat::Float16).encode(
        &gpu.device,
        &mut encoder,
        &lease.planes,
        &conv,
        &linear,
    );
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
    let data = map_read_buffer(&gpu.device, &buffer)?;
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

fn lufs_text(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.2}")
    } else {
        "-inf".to_owned()
    }
}

fn map_read_buffer(device: &wgpu::Device, buffer: &wgpu::Buffer) -> Result<Vec<u8>, String> {
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| e.to_string())?;
    rx.recv()
        .map_err(|e| format!("readback channel closed: {e}"))?
        .map_err(|e| format!("buffer map failed: {e:?}"))?;
    let view = slice.get_mapped_range().map_err(|e| format!("{e:?}"))?;
    let bytes = view.to_vec();
    drop(view);
    buffer.unmap();
    Ok(bytes)
}
