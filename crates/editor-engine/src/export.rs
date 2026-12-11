use crate::audio_mixer::{AUDIO_MIX_RATE, AudioMixer, LoudnessReading};
use crate::color_kit::{ColorKit, OutputTarget, Signal};
#[cfg(any(target_os = "macos", windows))]
use crate::lottie::LottieKit;
use crate::ram_cache::{MemoryBudget, PreviewRamCache};
use crate::scene::ClipStageProvider;
#[cfg(any(target_os = "macos", windows))]
use crate::scene::{FrameDrawer, VideoKit, place};
#[cfg(any(target_os = "macos", windows))]
use crate::video::Videos;
#[cfg(any(target_os = "macos", windows))]
use editor_core::lottie::LottieTiming;
use editor_core::project::Project;
use editor_gpu::color::ColorSpaceRegistry;
#[cfg(any(target_os = "macos", windows))]
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
#[cfg(any(target_os = "macos", windows))]
use editor_gpu::pool::TexturePool;
#[cfg(any(target_os = "macos", windows))]
use editor_media::encode::{AudioEncodeCodec, AudioEncodeSettings, EncodeCodec, Hdr10Metadata};
#[cfg(any(target_os = "macos", windows))]
use editor_types::{ColorInfo, FrameInfo, Matrix, Primaries, Range, Rational, Transfer};
use std::collections::HashMap;
#[cfg(any(target_os = "macos", windows))]
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

#[cfg(target_os = "macos")]
mod pipeline_macos;
#[cfg(target_os = "macos")]
use pipeline_macos as platform;
#[cfg(windows)]
mod pipeline_windows;
#[cfg(windows)]
use pipeline_windows as platform;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ExportCodec {
    #[default]
    HevcMain10,
    H264,
    ProRes422,
    ProRes422Hq,
}

impl ExportCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HevcMain10 => "hevc_main10",
            Self::H264 => "h264",
            Self::ProRes422 => "prores_422",
            Self::ProRes422Hq => "prores_422_hq",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hevc" | "hevc_main10" | "h265" | "h265_main10" => Some(Self::HevcMain10),
            "h264" | "avc" | "h264_nv12" => Some(Self::H264),
            "prores" | "prores422" | "prores_422" => Some(Self::ProRes422),
            "prores422hq" | "prores_422_hq" | "prores-hq" => Some(Self::ProRes422Hq),
            _ => None,
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    fn encode_codec(self) -> EncodeCodec {
        match self {
            Self::HevcMain10 => EncodeCodec::HevcMain10,
            Self::H264 => EncodeCodec::H264Nv12,
            Self::ProRes422 => EncodeCodec::ProRes422,
            Self::ProRes422Hq => EncodeCodec::ProRes422Hq,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ExportAudioCodec {
    #[default]
    Aac,
    PcmS16Le,
    PcmS24Le,
    None,
}

impl ExportAudioCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Aac => "aac",
            Self::PcmS16Le => "pcm_s16le",
            Self::PcmS24Le => "pcm_s24le",
            Self::None => "none",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "aac" => Some(Self::Aac),
            "pcm_s16le" | "pcm16" | "pcm" => Some(Self::PcmS16Le),
            "pcm_s24le" | "pcm24" => Some(Self::PcmS24Le),
            "none" | "off" | "muted" => Some(Self::None),
            _ => None,
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    fn encode_codec(self) -> Option<AudioEncodeCodec> {
        match self {
            Self::Aac => Some(AudioEncodeCodec::Aac),
            Self::PcmS16Le => Some(AudioEncodeCodec::PcmS16Le),
            Self::PcmS24Le => Some(AudioEncodeCodec::PcmS24Le),
            Self::None => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub codec: ExportCodec,
    pub audio_codec: ExportAudioCodec,
    pub bits_per_pixel: f64,
    pub bit_rate: Option<i64>,
    pub audio_bit_rate: i64,
    pub size: Option<(u32, u32)>,
    /// HDR output (10-bit HEVC tagged BT.2020 with the PQ or HLG transfer), rendered through a colour-managed
    /// project's HDR view; `None` exports SDR BT.709.
    pub hdr: Option<ExportHdr>,
}

/// The transfer of an HDR export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportHdr {
    /// SMPTE ST 2084.
    Pq,
    /// ARIB STD-B67 (ITU-R BT.2100 HLG).
    Hlg,
}

impl ExportHdr {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pq => "pq",
            Self::Hlg => "hlg",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pq" | "hdr10" | "smpte2084" | "st2084" => Some(Self::Pq),
            "hlg" | "arib-std-b67" | "arib_std_b67" => Some(Self::Hlg),
            _ => None,
        }
    }

    pub fn target(self) -> OutputTarget {
        match self {
            Self::Pq => OutputTarget::Pq,
            Self::Hlg => OutputTarget::Hlg,
        }
    }

    pub fn transfer(self) -> Transfer {
        match self {
            Self::Pq => Transfer::Pq,
            Self::Hlg => Transfer::Hlg,
        }
    }
}

/// Derives static HDR10 mastering-display and content-light-level metadata from the project's HDR view name
/// (e.g. `"ACES 2.0 - HDR 1000 nits (P3 D65)"`), defaulting to Display P3 D65 `0.005..1000` cd/m², `MaxCLL=1000`,
/// `MaxFALL=400`.
#[cfg(any(target_os = "macos", windows))]
pub fn hdr10_metadata_for_view(view: Option<&str>) -> Hdr10Metadata {
    let Some(view) = view else {
        return Hdr10Metadata::DISPLAY_P3_D65_1000_NITS;
    };
    let lower = view.to_ascii_lowercase();
    let mut meta = if lower.contains("2020") {
        Hdr10Metadata::BT2020_D65_1000_NITS
    } else {
        Hdr10Metadata::DISPLAY_P3_D65_1000_NITS
    };
    if let Some(nits) = parse_view_peak_nits(&lower) {
        meta.max_luminance_10000 = nits.saturating_mul(10_000);
        meta.max_cll = nits;
        meta.max_fall = ((nits * 2) / 5).clamp(1, 400).min(nits);
    }
    meta
}

#[cfg(any(target_os = "macos", windows))]
fn parse_view_peak_nits(lower_view: &str) -> Option<u32> {
    let tokens: Vec<&str> = lower_view
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    for pair in tokens.windows(2) {
        if (pair[1] == "nits" || pair[1] == "nit")
            && let Ok(n) = pair[0].parse::<u32>()
            && (100..=10_000).contains(&n)
        {
            return Some(n);
        }
    }
    None
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            codec: ExportCodec::HevcMain10,
            audio_codec: ExportAudioCodec::Aac,
            bits_per_pixel: 0.2,
            bit_rate: None,
            audio_bit_rate: 192_000,
            size: None,
            hdr: None,
        }
    }
}

#[derive(Clone)]
pub struct ExportHooks {
    pub color_spaces: Arc<ColorSpaceRegistry>,
    pub stage_provider: Option<Arc<dyn ClipStageProvider>>,
    pub memory_budget: Option<MemoryBudget>,
    pub preview_ram_cache: Option<Arc<Mutex<PreviewRamCache>>>,
}

impl Default for ExportHooks {
    fn default() -> Self {
        Self {
            color_spaces: Arc::new(ColorSpaceRegistry::with_defaults()),
            stage_provider: None,
            memory_budget: None,
            preview_ram_cache: None,
        }
    }
}

/// Evicts any cached preview RAM frames before allocating export targets.
pub fn evict_preview_cache_for_export(cache: Option<&Arc<Mutex<PreviewRamCache>>>) {
    if let Some(cache) = cache
        && let Ok(mut guard) = cache.lock()
    {
        guard.clear();
    }
}

#[derive(Clone, Debug)]
pub struct ExportProgress {
    pub done_frames: usize,
    pub total_frames: usize,
    pub fps: f64,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct ExportSummary {
    pub path: PathBuf,
    pub frames: usize,
    pub size: (u32, u32),
    pub bytes: u64,
    pub audio_samples: i64,
    pub elapsed_ms: u64,
    pub codec: ExportCodec,
    pub audio_codec: ExportAudioCodec,
    /// The exported mix's BS.1770 loudness and true-peak, measured on the master as it was mixed (before
    /// encoding); `None` without audio.
    pub loudness: Option<LoudnessReading>,
    /// The working format the frames were drawn in: the project's, or `Float16` where the adapter cannot filter
    /// 32-bit float textures.
    pub working_format: editor_gpu::working::WorkingFormat,
}

#[derive(Debug)]
pub struct Exported {
    pub frames: usize,
    pub size: (u32, u32),
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct ExportCapabilities {
    pub codecs: Vec<&'static str>,
    pub audio_codecs: Vec<&'static str>,
    pub hardware_prores: bool,
}

pub fn capabilities() -> ExportCapabilities {
    #[cfg(target_os = "macos")]
    {
        ExportCapabilities {
            codecs: vec!["hevc_main10", "h264", "prores_422", "prores_422_hq"],
            audio_codecs: vec!["aac", "pcm_s16le", "pcm_s24le", "none"],
            hardware_prores: true,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        ExportCapabilities {
            codecs: vec!["hevc_main10", "h264"],
            audio_codecs: vec!["aac", "pcm_s16le", "pcm_s24le", "none"],
            hardware_prores: false,
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
fn project_rate(fps: f64) -> Result<Rational, String> {
    let r = editor_core::time::to_rate(fps);
    Rational::new(r.num, r.den).ok_or_else(|| "invalid frame rate".to_string())
}

pub fn scaled_export_size(project: (u32, u32), scale: f64) -> (u32, u32) {
    let dim = |v: u32| {
        let scaled = (f64::from(v) * scale).round().max(2.0) as u32;
        if scaled.is_multiple_of(2) {
            scaled
        } else {
            scaled + 1
        }
    };
    (dim(project.0), dim(project.1))
}

#[allow(clippy::too_many_arguments)]
pub fn export_project(
    gpu: &Gpu,
    project: &Project,
    files: HashMap<String, PathBuf>,
    range: std::ops::Range<i64>,
    out: &Path,
    bits_per_pixel: f64,
    size: Option<(u32, u32)>,
    mut progress: impl FnMut(usize),
) -> Result<Exported, String> {
    let has_audio = project
        .audio()
        .map(|a| !a.clips.is_empty())
        .unwrap_or(false);
    let options = ExportOptions {
        codec: ExportCodec::HevcMain10,
        audio_codec: if has_audio {
            ExportAudioCodec::Aac
        } else {
            ExportAudioCodec::None
        },
        bits_per_pixel,
        bit_rate: None,
        audio_bit_rate: 192_000,
        size,
        hdr: None,
    };
    let cancel = AtomicBool::new(false);
    let summary =
        export_project_with_options(gpu, project, files, range, out, &options, &cancel, |p| {
            progress(p.done_frames);
        })?;
    Ok(Exported {
        frames: summary.frames,
        size: summary.size,
        bytes: summary.bytes,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn export_project_with_options(
    gpu: &Gpu,
    project: &Project,
    files: HashMap<String, PathBuf>,
    range: std::ops::Range<i64>,
    out: &Path,
    options: &ExportOptions,
    cancel: &AtomicBool,
    progress: impl FnMut(ExportProgress),
) -> Result<ExportSummary, String> {
    export_project_with_hooks(
        gpu,
        project,
        files,
        range,
        out,
        options,
        &ExportHooks::default(),
        cancel,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_project_with_hooks(
    gpu: &Gpu,
    project: &Project,
    files: HashMap<String, PathBuf>,
    range: std::ops::Range<i64>,
    out: &Path,
    options: &ExportOptions,
    hooks: &ExportHooks,
    cancel: &AtomicBool,
    mut progress: impl FnMut(ExportProgress),
) -> Result<ExportSummary, String> {
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (
            gpu,
            project,
            files,
            range,
            out,
            options,
            hooks,
            cancel,
            &mut progress,
        );
        Err("hardware video export runs on macOS (VideoToolbox) and Windows (NVENC)".into())
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        use editor_gpu::color::{Conversion, LinearToYuv};
        use editor_gpu::interop::Importer;
        use editor_media::encode::{EncodeSettings, EncoderSurface, VideoEncoder};

        if cancel.load(Ordering::Acquire) {
            return Err("export cancelled".into());
        }
        platform::Pipeline::check_codec(options.codec)?;
        if range.is_empty() || range.start < 0 {
            return Err(format!("no frames to export in {range:?}"));
        }
        let size = options.size.unwrap_or((project.width, project.height));
        if size.0 < 2 || size.1 < 2 || !size.0.is_multiple_of(2) || !size.1.is_multiple_of(2) {
            return Err(format!(
                "export size {}x{} must be even and at least 2x2",
                size.0, size.1
            ));
        }

        // Release playback preview RAM cache before allocating export GPU targets.
        evict_preview_cache_for_export(hooks.preview_ram_cache.as_ref());
        let budget = hooks
            .memory_budget
            .unwrap_or_else(|| MemoryBudget::for_gpu(gpu));

        let color = project
            .color_management
            .as_ref()
            .map(|settings| ColorKit::new(&gpu.device, settings))
            .transpose()?;
        let target = options.hdr.map_or(OutputTarget::Sdr, ExportHdr::target);
        if let Some(hdr) = options.hdr {
            if options.codec != ExportCodec::HevcMain10 {
                return Err(format!(
                    "{} HDR export is 10-bit HEVC, not {}",
                    hdr.as_str(),
                    options.codec.as_str()
                ));
            }
            if !color.as_ref().is_some_and(|kit| kit.renders(target)) {
                return Err(format!(
                    "{} HDR export renders through a colour-managed project's HDR view, and this project's colour \
                     config has no {} display",
                    hdr.as_str(),
                    match hdr {
                        ExportHdr::Pq => crate::color_kit::PQ_DISPLAY,
                        ExportHdr::Hlg => crate::color_kit::HLG_DISPLAY,
                    }
                ));
            }
        }
        let encode_codec = options.codec.encode_codec();
        let pix_fmt = encode_codec.pixel_format();
        let rate = project_rate(project.fps)?;
        let info = FrameInfo {
            pts: 0,
            time_base: Rational::new(rate.den, rate.num)
                .ok_or_else(|| "invalid time base".to_string())?,
            width: size.0,
            height: size.1,
            format: pix_fmt,
            color: match options.hdr {
                None => ColorInfo {
                    primaries: Primaries::Bt709,
                    transfer: Transfer::Bt709,
                    matrix: Matrix::Bt709,
                    range: Range::Limited,
                },
                Some(hdr) => ColorInfo {
                    primaries: Primaries::Bt2020,
                    transfer: hdr.transfer(),
                    matrix: Matrix::Bt2020Ncl,
                    range: Range::Limited,
                },
            },
        };
        // The HDR frame already holds the PQ or HLG codes its output transform wrote: they go to YCbCr as they are.
        let conv = match options.hdr {
            None => Conversion::display_referred(info.format, info.color),
            Some(_) => Conversion::source_codes(info.format, info.color),
        }
        .map_err(|e| e.to_string())?;
        let importer = Importer::new(gpu).map_err(|e| e.to_string())?;
        let mut pipeline = platform::Pipeline::new(gpu, &importer, info)?;
        let to_yuv = LinearToYuv::new(&gpu.device);
        let export_pool = TexturePool::with_budget_bytes(budget.export_texture_pool_bytes);
        let working = crate::kits::working_format_for(&gpu.device, project.working_format);
        let canvas_format = editor_gpu::working::texture_format(working);
        let compositor = Compositor::with_pool(&gpu.device, canvas_format, working, export_pool);

        let mut all_media_paths = files.clone();
        crate::color_kit::insert_color_config_path(project, &mut all_media_paths);
        let audio_files = files.clone();
        let mut video_files = HashMap::new();
        let mut pictures = HashMap::new();
        for (id, file) in files {
            if editor_media::picture::is_picture(&file) {
                let (rgba, dim) = editor_media::picture::read_png(&file)?;
                pictures.insert(
                    id,
                    (Picture::upload(&gpu.device, &gpu.queue, &rgba, dim), dim),
                );
            } else {
                video_files.insert(id, file);
            }
        }

        let mut audio_mixer = if options.audio_codec != ExportAudioCodec::None {
            let plan = Arc::new(project.audio().map_err(|e| e.0)?);
            Some(AudioMixer::new(plan, audio_files))
        } else {
            None
        };

        let picture_of = |id: &str| pictures.get(id).map(|(p, d)| (p, *d));
        let lotties = LottieKit::new(video_files.clone());
        let lottie_frames =
            |id: &str, timing: &LottieTiming, local: i64, fps: f64, size: (u32, u32)| {
                lotties.frame(&gpu.device, &gpu.queue, id, timing, local, fps, size)
            };
        let timeline_has_retime = |tl: &editor_core::project::Timeline| {
            tl.layers().iter().any(|layer| {
                matches!(
                    &layer.content,
                    editor_core::project::Content::Video {
                        clip,
                        motion_blur,
                        ..
                    } if clip.timing.speed.is_some_and(|s| s < 0.0)
                        || clip.timing.speed_curve.is_some()
                        || motion_blur.is_some()
                )
            })
        };
        let has_retime = timeline_has_retime(&project.timeline)
            || project
                .compositions
                .values()
                .any(|comp| timeline_has_retime(&comp.timeline));
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, video_files)
            .with_max_decoders(budget.export_max_decoders)
            .with_frame_cache_bytes(budget.export_frame_cache_bytes)
            .with_decoder_surface_cap(budget.decoder_surface_cap)
            .with_retain_previous(has_retime)
            .with_idle_close(budget.export_idle_decoder_frames)
            .with_working_format(working);
        if let Some(kit) = &color {
            videos.set_hdr_signals(kit.accepts(Signal::Pq), kit.accepts(Signal::Hlg));
        }
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
        let frame_from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, t: f64| {
            videos.frame_from_path(e, l, k, p, t)
        };
        let orig_path = |m: &str| videos.original_path(m);
        let retime = crate::retime::RetimePasses::new(working);
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: Some(&frame_from_path),
            original_path: Some(&orig_path),
            resolved_path: None,
            stages: hooks.stage_provider.as_deref(),
            queue: Some(&gpu.queue),
            retime: Some(&retime),
        };
        let pool = compositor.pool().clone();
        let effects = crate::kits::Effects::with_pool_and_color_spaces(
            &gpu.device,
            canvas_format,
            working,
            pool.clone(),
            hooks.color_spaces.clone(),
        )?;
        let effect_plan = |fx: &[editor_core::effects::Effect], w: f64, h: f64, t: f64| {
            crate::kits::plan_effects_for_color(color.as_ref(), fx, w, h, t)
        };
        let effect_kit = effects.kit_with_plan(&effect_plan);
        let texts = crate::kits::Texts::new(&gpu.device, canvas_format);
        let text_kit = texts.kit(&gpu.queue);
        let transitions =
            crate::kits::Transitions::with_pool(&gpu.device, canvas_format, working, pool.clone())?;
        let transition_kit = transitions.kit();
        let pin =
            editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, canvas_format, pool);
        let drawer = FrameDrawer {
            device: &gpu.device,
            queue: Some(&gpu.queue),
            compositor: &compositor,
            format: canvas_format,
            project,
            pictures: &picture_of,
            place: &place,
            text: Some(&text_kit),
            lottie: Some(&lottie_frames),
            transitions: Some(&transition_kit),
            effects: Some(&effect_kit),
            pin: Some(&pin),
            video: Some(&kit),
            media_paths: Some(&all_media_paths),
            node_cache: None,
            color: color.as_ref(),
        };
        let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("export canvas"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: canvas_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });

        let bit_rate = options.bit_rate.unwrap_or_else(|| {
            (f64::from(size.0) * f64::from(size.1) * rate.num as f64 / rate.den as f64
                * options.bits_per_pixel)
                .round() as i64
        });
        let audio_settings = options
            .audio_codec
            .encode_codec()
            .map(|codec| AudioEncodeSettings {
                codec,
                sample_rate: AUDIO_MIX_RATE,
                channels: 2,
                bit_rate: options.audio_bit_rate,
            });
        let hdr10_metadata = match options.hdr {
            Some(ExportHdr::Pq) => Some(hdr10_metadata_for_view(
                project
                    .color_management
                    .as_ref()
                    .map(|cm| cm.hdr_view.as_str()),
            )),
            Some(ExportHdr::Hlg) | None => None,
        };
        let mut encoder = VideoEncoder::create_with_hdr_metadata(
            out,
            &EncodeSettings {
                backend: platform::Pipeline::backend(&importer)?,
                codec: encode_codec,
                width: size.0,
                height: size.1,
                frame_rate: rate,
                bit_rate,
                color: info.color,
                gop_size: None,
                max_b_frames: None,
                audio: audio_settings,
            },
            hdr10_metadata,
        )
        .map_err(|e| e.to_string())?;

        let total_frames = (range.end - range.start) as usize;
        let initial = total_frames.min(platform::DEPTH);
        let (recycle_tx, recycle_rx) = mpsc::sync_channel::<EncoderSurface>(platform::DEPTH);
        for _ in 0..initial {
            let s = encoder.surface().map_err(|e| e.to_string())?;
            recycle_tx
                .send(s)
                .map_err(|_| "surface queue closed".to_string())?;
        }

        struct EncodedPayload {
            surface: EncoderSurface,
            index: i64,
            audio: Vec<f32>,
            ready: platform::Ready,
        }
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Option<EncodedPayload>>(platform::DEPTH);
        let enc_cancel = Arc::new(AtomicBool::new(false));
        let enc_cancel_thread = Arc::clone(&enc_cancel);
        let enc_thread = std::thread::Builder::new()
            .name("export-encode".into())
            .spawn(move || {
                let mut issued = initial;
                loop {
                    if enc_cancel_thread.load(Ordering::Acquire) {
                        encoder.cancel();
                        return Err("export cancelled".to_string());
                    }
                    match ready_rx.recv() {
                        Ok(Some(item)) => {
                            if enc_cancel_thread.load(Ordering::Acquire) {
                                drop(item);
                                encoder.cancel();
                                return Err("export cancelled".to_string());
                            }
                            if let Err(e) = item.ready.wait() {
                                encoder.cancel();
                                return Err(e);
                            }
                            if let Err(e) = encoder.send(item.surface, item.index) {
                                encoder.cancel();
                                return Err(e.to_string());
                            }
                            if !item.audio.is_empty()
                                && let Err(e) = encoder.send_audio(&item.audio)
                            {
                                encoder.cancel();
                                return Err(e.to_string());
                            }
                            if issued < total_frames {
                                match encoder.surface() {
                                    Ok(next_s) => {
                                        if recycle_tx.send(next_s).is_err() {
                                            encoder.cancel();
                                            return Err("export cancelled".to_string());
                                        }
                                        issued += 1;
                                    }
                                    Err(e) => {
                                        encoder.cancel();
                                        return Err(e.to_string());
                                    }
                                }
                            }
                        }
                        Ok(None) => return encoder.finish().map_err(|e| e.to_string()),
                        Err(_) => {
                            encoder.cancel();
                            return Err("export cancelled".to_string());
                        }
                    }
                }
            })
            .map_err(|e| format!("spawn encoder thread: {e}"))?;

        struct InFlightFrame {
            index: i64,
            audio: Vec<f32>,
            frame: platform::InFlight,
        }

        let started = Instant::now();
        let mut in_flight: VecDeque<InFlightFrame> = VecDeque::with_capacity(platform::DEPTH);
        let mut done_frames = 0usize;

        let record_progress = |done: &mut usize, progress: &mut dyn FnMut(ExportProgress)| {
            *done += 1;
            let elapsed = started.elapsed();
            let elapsed_secs = elapsed.as_secs_f64();
            let fps = if elapsed_secs > 0.0 {
                *done as f64 / elapsed_secs
            } else {
                0.0
            };
            let eta_ms = if *done > 0 && *done < total_frames && fps > 0.0 {
                Some((((total_frames - *done) as f64 / fps) * 1000.0).round() as u64)
            } else {
                None
            };
            progress(ExportProgress {
                done_frames: *done,
                total_frames,
                fps,
                elapsed_ms: elapsed.as_millis() as u64,
                eta_ms,
            });
        };

        let flush_completed = |pipeline: &mut platform::Pipeline,
                               recycle_rx: &mpsc::Receiver<EncoderSurface>,
                               in_flight: &mut VecDeque<InFlightFrame>,
                               ready_tx: &mpsc::SyncSender<Option<EncodedPayload>>,
                               done_frames: &mut usize,
                               progress: &mut dyn FnMut(ExportProgress),
                               wait_next: bool|
         -> Result<(), String> {
            pipeline.poll(gpu, wait_next && !in_flight.is_empty())?;
            while let Some(front) = in_flight.front() {
                let Some((surface, ready)) =
                    pipeline.try_hand_over(&front.frame, recycle_rx, wait_next)?
                else {
                    break;
                };
                let Some(item) = in_flight.pop_front() else {
                    continue;
                };
                let payload = EncodedPayload {
                    surface,
                    index: item.index,
                    audio: item.audio,
                    ready,
                };
                if ready_tx.send(Some(payload)).is_err() {
                    return Err("encoder thread terminated early".into());
                }
                record_progress(done_frames, progress);
                if wait_next && in_flight.len() < platform::DEPTH {
                    break;
                }
            }
            Ok(())
        };

        let abort_cleanup = |videos: Videos<'_>,
                             in_flight: VecDeque<InFlightFrame>,
                             ready_tx: mpsc::SyncSender<Option<EncodedPayload>>,
                             recycle_rx: mpsc::Receiver<EncoderSurface>,
                             enc_cancel: &AtomicBool,
                             enc_thread: std::thread::JoinHandle<
            Result<editor_media::encode::EncodeSummary, String>,
        >,
                             err_msg: String|
         -> String {
            enc_cancel.store(true, Ordering::Release);
            drop(ready_tx);
            drop(recycle_rx);
            videos.abandon();
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            for item in in_flight {
                item.frame.abandon();
            }
            drop(videos);
            match enc_thread.join() {
                Ok(Err(e)) if err_msg == "export cancelled" || e != "export cancelled" => e,
                _ => err_msg,
            }
        };

        for (index, n) in range.clone().enumerate() {
            if cancel.load(Ordering::Acquire) {
                return Err(abort_cleanup(
                    videos,
                    in_flight,
                    ready_tx,
                    recycle_rx,
                    &enc_cancel,
                    enc_thread,
                    "export cancelled".into(),
                ));
            }
            while in_flight.len() >= platform::DEPTH {
                if let Err(e) = flush_completed(
                    &mut pipeline,
                    &recycle_rx,
                    &mut in_flight,
                    &ready_tx,
                    &mut done_frames,
                    &mut progress,
                    true,
                ) {
                    return Err(abort_cleanup(
                        videos,
                        in_flight,
                        ready_tx,
                        recycle_rx,
                        &enc_cancel,
                        enc_thread,
                        e,
                    ));
                }
            }

            compositor.pool().advance_frame();
            let mut commands = gpu.device.create_command_encoder(&Default::default());
            let placed = match if size == (project.width, project.height) {
                drawer.layers_for_export(&mut commands, n)
            } else {
                drawer.layers_at_for_export(&mut commands, n, size)
            } {
                Ok(p) => p,
                Err(e) => {
                    drop(commands);
                    return Err(abort_cleanup(
                        videos,
                        in_flight,
                        ready_tx,
                        recycle_rx,
                        &enc_cancel,
                        enc_thread,
                        format!("frame {n}: {e}"),
                    ));
                }
            };
            let layers = match drawer.resolve(&placed) {
                Ok(l) => l,
                Err(e) => {
                    drop(commands);
                    return Err(abort_cleanup(
                        videos,
                        in_flight,
                        ready_tx,
                        recycle_rx,
                        &enc_cancel,
                        enc_thread,
                        e,
                    ));
                }
            };
            if let Err(e) = drawer.composite_frame(&mut commands, &canvas, &layers, target) {
                drop(layers);
                drop(commands);
                return Err(abort_cleanup(
                    videos,
                    in_flight,
                    ready_tx,
                    recycle_rx,
                    &enc_cancel,
                    enc_thread,
                    format!("frame {n}: {e}"),
                ));
            }
            drop(layers);
            compositor.pool().trim_stale(2);

            let sample_start =
                ((n as u128 * AUDIO_MIX_RATE as u128 * rate.den as u128) / rate.num as u128) as u64;
            let sample_end = (((n + 1) as u128 * AUDIO_MIX_RATE as u128 * rate.den as u128)
                / rate.num as u128) as u64;
            let n_samples = sample_end.saturating_sub(sample_start) as usize;
            let mut audio_chunk = if audio_mixer.is_some() && n_samples > 0 {
                vec![0.0_f32; n_samples * 2]
            } else {
                Vec::new()
            };
            if let Some(ref mut mixer) = audio_mixer
                && n_samples > 0
            {
                mixer.mix_block(sample_start, &mut audio_chunk, 1.0, false);
            }

            let submitted = pipeline.submit(
                gpu,
                commands,
                |commands, planes| {
                    to_yuv.encode(&gpu.device, commands, &canvas, planes, info.format, &conv);
                },
                &videos,
                &recycle_rx,
            );
            let frame = match submitted {
                Ok(f) => f,
                Err(e) => {
                    return Err(abort_cleanup(
                        videos,
                        in_flight,
                        ready_tx,
                        recycle_rx,
                        &enc_cancel,
                        enc_thread,
                        e,
                    ));
                }
            };
            in_flight.push_back(InFlightFrame {
                index: index as i64,
                audio: audio_chunk,
                frame,
            });

            if let Err(e) = flush_completed(
                &mut pipeline,
                &recycle_rx,
                &mut in_flight,
                &ready_tx,
                &mut done_frames,
                &mut progress,
                false,
            ) {
                return Err(abort_cleanup(
                    videos,
                    in_flight,
                    ready_tx,
                    recycle_rx,
                    &enc_cancel,
                    enc_thread,
                    e,
                ));
            }
        }

        while !in_flight.is_empty() {
            if cancel.load(Ordering::Acquire) {
                return Err(abort_cleanup(
                    videos,
                    in_flight,
                    ready_tx,
                    recycle_rx,
                    &enc_cancel,
                    enc_thread,
                    "export cancelled".into(),
                ));
            }
            if let Err(e) = flush_completed(
                &mut pipeline,
                &recycle_rx,
                &mut in_flight,
                &ready_tx,
                &mut done_frames,
                &mut progress,
                true,
            ) {
                return Err(abort_cleanup(
                    videos,
                    in_flight,
                    ready_tx,
                    recycle_rx,
                    &enc_cancel,
                    enc_thread,
                    e,
                ));
            }
        }

        if cancel.load(Ordering::Acquire) {
            return Err(abort_cleanup(
                videos,
                in_flight,
                ready_tx,
                recycle_rx,
                &enc_cancel,
                enc_thread,
                "export cancelled".into(),
            ));
        }

        let _ = ready_tx.send(None);
        drop(ready_tx);
        drop(recycle_rx);
        drop(videos);

        let encode_summary = enc_thread
            .join()
            .map_err(|_| "encoder thread panicked".to_string())??;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(ExportSummary {
            path: encode_summary.path,
            frames: done_frames,
            size,
            bytes: encode_summary.bytes,
            audio_samples: encode_summary.audio_samples,
            elapsed_ms,
            codec: options.codec,
            audio_codec: options.audio_codec,
            loudness: audio_mixer.as_ref().map(AudioMixer::loudness),
            working_format: working,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ram_cache::{EvictPolicy, InsertOutcome, ycbcr420_bytes};

    #[test]
    fn evict_preview_cache_for_export_clears_cached_frames() {
        let frame_bytes = ycbcr420_bytes(16, 16);
        let mut cache = PreviewRamCache::new(frame_bytes * 4);
        cache.configure(16, 16, vec![1, 2]);
        assert_eq!(
            cache.insert_encoded(0, 1, vec![0u8; frame_bytes], EvictPolicy::Lru),
            InsertOutcome::Inserted
        );
        assert_eq!(cache.total_bytes(), frame_bytes);

        let arc = Arc::new(Mutex::new(cache));
        evict_preview_cache_for_export(Some(&arc));

        let guard = arc.lock().unwrap();
        assert_eq!(guard.total_bytes(), 0);
        assert!(guard.cached_ranges().is_empty());
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn hdr10_metadata_for_view_matches_p3_and_bt2020_nits() {
        let p3_1000 = hdr10_metadata_for_view(Some("ACES 2.0 - HDR 1000 nits (P3 D65)"));
        assert_eq!(p3_1000, Hdr10Metadata::DISPLAY_P3_D65_1000_NITS);

        let p3_2000 = hdr10_metadata_for_view(Some("ACES 2.0 - HDR 2000 nits (P3 D65)"));
        assert_eq!(
            p3_2000.display_primaries_50000,
            Hdr10Metadata::DISPLAY_P3_D65_1000_NITS.display_primaries_50000
        );
        assert_eq!(p3_2000.max_luminance_10000, 20_000_000);
        assert_eq!(p3_2000.max_cll, 2000);
        assert_eq!(p3_2000.max_fall, 400);

        let bt2020_500 = hdr10_metadata_for_view(Some("ACES 2.0 - HDR 500 nits (Rec.2020)"));
        assert_eq!(
            bt2020_500.display_primaries_50000,
            Hdr10Metadata::BT2020_D65_1000_NITS.display_primaries_50000
        );
        assert_eq!(bt2020_500.max_luminance_10000, 5_000_000);
        assert_eq!(bt2020_500.max_cll, 500);
        assert_eq!(bt2020_500.max_fall, 200);
    }
}
