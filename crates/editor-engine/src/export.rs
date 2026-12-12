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
use editor_core::project::RenderProject;
use editor_gpu::color::ColorSpaceRegistry;
#[cfg(any(target_os = "macos", windows))]
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
#[cfg(any(target_os = "macos", windows))]
use editor_gpu::pool::TexturePool;
#[cfg(any(target_os = "macos", windows))]
use editor_media::encode::{AudioEncodeCodec, AudioEncodeSettings, EncodeCodec, Hdr10Metadata};
use editor_types::AlphaMode;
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
    ProRes4444,
    WebmVp9Alpha,
    OpenExrSequence16f,
    OpenExrSequence32f,
    PngSequence8,
    PngSequence16,
    DnxHrHq,
    DnxHrHqx,
    DnxHr444,
    Av1,
}

impl ExportCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HevcMain10 => "hevc_main10",
            Self::H264 => "h264",
            Self::ProRes422 => "prores_422",
            Self::ProRes422Hq => "prores_422_hq",
            Self::ProRes4444 => "prores_4444",
            Self::WebmVp9Alpha => "webm_vp9_alpha",
            Self::OpenExrSequence16f => "exr_16f",
            Self::OpenExrSequence32f => "exr_32f",
            Self::PngSequence8 => "png_8",
            Self::PngSequence16 => "png_16",
            Self::DnxHrHq => "dnxhr_hq",
            Self::DnxHrHqx => "dnxhr_hqx",
            Self::DnxHr444 => "dnxhr_444",
            Self::Av1 => "av1",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hevc" | "hevc_main10" | "h265" | "h265_main10" => Some(Self::HevcMain10),
            "h264" | "avc" | "h264_nv12" => Some(Self::H264),
            "prores" | "prores422" | "prores_422" => Some(Self::ProRes422),
            "prores422hq" | "prores_422_hq" | "prores-hq" => Some(Self::ProRes422Hq),
            "prores4444" | "prores_4444" | "prores-4444" => Some(Self::ProRes4444),
            "webm_vp9_alpha" | "webm-vp9-alpha" | "vp9_alpha" | "vp9-alpha" | "vp9" => {
                Some(Self::WebmVp9Alpha)
            }
            "exr" | "exr_16f" | "exr-16f" | "openexr" | "openexr_16f" | "openexr_sequence"
            | "exr_sequence" => Some(Self::OpenExrSequence16f),
            "exr_32f" | "exr-32f" | "openexr_32f" | "exr32" => Some(Self::OpenExrSequence32f),
            "png" | "png_8" | "png-8" | "png_sequence" | "png_sequence_8" => {
                Some(Self::PngSequence8)
            }
            "png_16" | "png-16" | "png16" | "png_sequence_16" => Some(Self::PngSequence16),
            "dnxhr" | "dnxhr_hq" | "dnxhr-hq" => Some(Self::DnxHrHq),
            "dnxhr_hqx" | "dnxhr-hqx" => Some(Self::DnxHrHqx),
            "dnxhr_444" | "dnxhr-444" => Some(Self::DnxHr444),
            "av1" | "av1_nvenc" | "svt_av1" | "libsvtav1" => Some(Self::Av1),
            _ => None,
        }
    }

    pub fn supports_alpha(self) -> bool {
        matches!(
            self,
            Self::ProRes4444
                | Self::WebmVp9Alpha
                | Self::OpenExrSequence16f
                | Self::OpenExrSequence32f
                | Self::PngSequence8
                | Self::PngSequence16
        )
    }

    pub fn default_alpha_mode(self) -> AlphaMode {
        if self.supports_alpha() {
            AlphaMode::Straight
        } else {
            AlphaMode::None
        }
    }

    pub fn is_image_sequence(self) -> bool {
        matches!(
            self,
            Self::OpenExrSequence16f
                | Self::OpenExrSequence32f
                | Self::PngSequence8
                | Self::PngSequence16
        )
    }

    pub fn default_extension(self) -> &'static str {
        match self {
            Self::HevcMain10 | Self::H264 | Self::Av1 => "mp4",
            Self::ProRes422
            | Self::ProRes422Hq
            | Self::ProRes4444
            | Self::DnxHrHq
            | Self::DnxHrHqx
            | Self::DnxHr444 => "mov",
            Self::WebmVp9Alpha => "webm",
            Self::OpenExrSequence16f | Self::OpenExrSequence32f => "exr",
            Self::PngSequence8 | Self::PngSequence16 => "png",
        }
    }

    pub fn default_audio_codec(self) -> ExportAudioCodec {
        match self {
            Self::WebmVp9Alpha => ExportAudioCodec::Opus,
            Self::ProRes422
            | Self::ProRes422Hq
            | Self::ProRes4444
            | Self::DnxHrHq
            | Self::DnxHrHqx
            | Self::DnxHr444
            | Self::OpenExrSequence16f
            | Self::OpenExrSequence32f
            | Self::PngSequence8
            | Self::PngSequence16 => ExportAudioCodec::PcmS24Le,
            Self::HevcMain10 | Self::H264 | Self::Av1 => ExportAudioCodec::Aac,
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    fn encode_codec(self) -> Option<EncodeCodec> {
        match self {
            Self::HevcMain10 => Some(EncodeCodec::HevcMain10),
            Self::H264 => Some(EncodeCodec::H264Nv12),
            Self::ProRes422 => Some(EncodeCodec::ProRes422),
            Self::ProRes422Hq => Some(EncodeCodec::ProRes422Hq),
            Self::ProRes4444 => Some(EncodeCodec::ProRes4444),
            Self::WebmVp9Alpha => Some(EncodeCodec::WebmVp9Alpha),
            Self::DnxHrHq => Some(EncodeCodec::DnxHrHq),
            Self::DnxHrHqx => Some(EncodeCodec::DnxHrHqx),
            Self::DnxHr444 => Some(EncodeCodec::DnxHr444),
            Self::Av1 => Some(EncodeCodec::Av1),
            Self::OpenExrSequence16f
            | Self::OpenExrSequence32f
            | Self::PngSequence8
            | Self::PngSequence16 => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ExportAudioCodec {
    #[default]
    Aac,
    PcmS16Le,
    PcmS24Le,
    Opus,
    None,
}

impl ExportAudioCodec {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Aac => "aac",
            Self::PcmS16Le => "pcm_s16le",
            Self::PcmS24Le => "pcm_s24le",
            Self::Opus => "opus",
            Self::None => "none",
        }
    }

    pub fn from_str_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "aac" => Some(Self::Aac),
            "pcm_s16le" | "pcm16" | "pcm" => Some(Self::PcmS16Le),
            "pcm_s24le" | "pcm24" => Some(Self::PcmS24Le),
            "opus" | "libopus" => Some(Self::Opus),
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
            Self::Opus => Some(AudioEncodeCodec::Opus),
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
    pub font_book: Option<crate::fonts::BundledFontBook>,
}

impl Default for ExportHooks {
    fn default() -> Self {
        Self {
            color_spaces: Arc::new(ColorSpaceRegistry::with_defaults()),
            stage_provider: None,
            memory_budget: None,
            preview_ram_cache: None,
            font_book: None,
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
            codecs: vec![
                "hevc_main10",
                "h264",
                "prores_422",
                "prores_422_hq",
                "prores_4444",
                "webm_vp9_alpha",
                "exr_16f",
                "exr_32f",
                "png_8",
                "png_16",
                "dnxhr_hq",
                "dnxhr_hqx",
                "dnxhr_444",
                "av1",
            ],
            audio_codecs: vec!["aac", "pcm_s16le", "pcm_s24le", "opus", "none"],
            hardware_prores: true,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        ExportCapabilities {
            codecs: vec![
                "hevc_main10",
                "h264",
                "prores_4444",
                "webm_vp9_alpha",
                "exr_16f",
                "exr_32f",
                "png_8",
                "png_16",
                "dnxhr_hq",
                "dnxhr_hqx",
                "dnxhr_444",
                "av1",
            ],
            audio_codecs: vec!["aac", "pcm_s16le", "pcm_s24le", "opus", "none"],
            hardware_prores: false,
        }
    }
}

/// Computes the numbered frame file path for an image sequence export (`exr` or `png`).
pub fn sequence_frame_path(out: &Path, frame_index: usize, ext: &str) -> PathBuf {
    let has_ext = out
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext));
    if has_ext {
        let parent = out.parent().unwrap_or_else(|| Path::new("."));
        let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("frame");
        let name = if stem.contains("%06d") {
            stem.replace("%06d", &format!("{frame_index:06}"))
        } else if stem.contains("######") {
            stem.replace("######", &format!("{frame_index:06}"))
        } else {
            format!("{stem}_{frame_index:06}")
        };
        parent.join(format!("{name}.{ext}"))
    } else {
        out.join(format!("frame_{frame_index:06}.{ext}"))
    }
}

/// Computes the optional WAV audio sidecar path for an image sequence export.
pub fn sequence_audio_sidecar_path(out: &Path, ext: &str) -> PathBuf {
    let has_ext = out
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext));
    if has_ext {
        let parent = out.parent().unwrap_or_else(|| Path::new("."));
        let stem = out
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio")
            .replace("_%06d", "")
            .replace("%06d", "")
            .replace("_######", "")
            .replace("######", "");
        let clean = if stem.is_empty() {
            "audio"
        } else {
            stem.as_str()
        };
        parent.join(format!("{clean}.wav"))
    } else {
        out.join("audio.wav")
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
    project: &RenderProject,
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
    project: &RenderProject,
    files: HashMap<String, PathBuf>,
    range: std::ops::Range<i64>,
    out: &Path,
    options: &ExportOptions,
    cancel: &AtomicBool,
    progress: impl FnMut(ExportProgress),
) -> Result<ExportSummary, String> {
    export_project_with_alpha_hooks(
        gpu,
        project,
        files,
        range,
        out,
        options,
        options.codec.default_alpha_mode(),
        &ExportHooks::default(),
        cancel,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_project_with_alpha_options(
    gpu: &Gpu,
    project: &RenderProject,
    files: HashMap<String, PathBuf>,
    range: std::ops::Range<i64>,
    out: &Path,
    options: &ExportOptions,
    alpha_mode: AlphaMode,
    cancel: &AtomicBool,
    progress: impl FnMut(ExportProgress),
) -> Result<ExportSummary, String> {
    export_project_with_alpha_hooks(
        gpu,
        project,
        files,
        range,
        out,
        options,
        alpha_mode,
        &ExportHooks::default(),
        cancel,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_project_with_hooks(
    gpu: &Gpu,
    project: &RenderProject,
    files: HashMap<String, PathBuf>,
    range: std::ops::Range<i64>,
    out: &Path,
    options: &ExportOptions,
    hooks: &ExportHooks,
    cancel: &AtomicBool,
    progress: impl FnMut(ExportProgress),
) -> Result<ExportSummary, String> {
    export_project_with_alpha_hooks(
        gpu,
        project,
        files,
        range,
        out,
        options,
        options.codec.default_alpha_mode(),
        hooks,
        cancel,
        progress,
    )
}

#[cfg(any(target_os = "macos", windows))]
fn check_gpu_device_lost(gpu: &Gpu) -> Result<(), String> {
    if let Some(reason) = editor_gpu::interop::device_removed_reason(&gpu.device) {
        return Err(format!("the GPU device was removed: {reason}"));
    }
    if Gpu::shared_lost() {
        return Err("the GPU device was lost during export".into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn export_project_with_alpha_hooks(
    gpu: &Gpu,
    project: &RenderProject,
    files: HashMap<String, PathBuf>,
    range: std::ops::Range<i64>,
    out: &Path,
    options: &ExportOptions,
    alpha_mode: AlphaMode,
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
            alpha_mode,
            hooks,
            cancel,
            &mut progress,
        );
        Err("video export runs on macOS and Windows".into())
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        use editor_gpu::color::{Conversion, LinearToYuv};
        use editor_gpu::interop::Importer;
        use editor_media::encode::{EncodeBackend, EncodeSettings, EncoderSurface, VideoEncoder};

        if cancel.load(Ordering::Acquire) {
            return Err("export cancelled".into());
        }
        platform::Pipeline::check_codec(options.codec)?;
        if alpha_mode.preserves_alpha() && !options.codec.supports_alpha() {
            return Err(format!(
                "codec {} does not preserve alpha (use prores_4444, webm_vp9_alpha, exr_16f, exr_32f, png_8, or png_16)",
                options.codec.as_str()
            ));
        }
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
        let rate = project_rate(project.fps)?;
        let out_color = match options.hdr {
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
        };
        let importer = Importer::new(gpu).map_err(|e| e.to_string())?;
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

        // Image sequences (OpenEXR 16f/32f, PNG 8/16-bit) run through the float RGBA readback pipeline.
        if options.codec.is_image_sequence() {
            return export_rgba_pipeline(
                gpu,
                &importer,
                project,
                files,
                range,
                out,
                options,
                alpha_mode,
                hooks,
                budget,
                color.as_ref(),
                target,
                rate,
                size,
                None,
                cancel,
                &mut progress,
            );
        }

        let encode_codec = options
            .codec
            .encode_codec()
            .ok_or_else(|| format!("codec {} has no video encoder", options.codec.as_str()))?;
        let backend = match options.codec {
            ExportCodec::WebmVp9Alpha
            | ExportCodec::DnxHrHq
            | ExportCodec::DnxHrHqx
            | ExportCodec::DnxHr444 => EncodeBackend::Software,
            #[cfg(not(target_os = "macos"))]
            ExportCodec::ProRes4444 => EncodeBackend::Software,
            #[cfg(target_os = "macos")]
            ExportCodec::Av1 => EncodeBackend::Software,
            _ => platform::Pipeline::backend(&importer)?,
        };
        let mut encoder = VideoEncoder::create_with_alpha_and_hdr(
            out,
            &EncodeSettings {
                backend,
                codec: encode_codec,
                width: size.0,
                height: size.1,
                frame_rate: rate,
                bit_rate,
                color: out_color,
                gop_size: None,
                max_b_frames: None,
                audio: audio_settings,
            },
            hdr10_metadata,
            alpha_mode,
        )
        .map_err(|e| e.to_string())?;

        // Software and alpha-preserving video codecs (ProRes 4444, WebM VP9 alpha, DNxHR, SVT-AV1) read float RGBA directly.
        if !encoder.uses_hardware_surfaces() {
            return export_rgba_pipeline(
                gpu,
                &importer,
                project,
                files,
                range,
                out,
                options,
                alpha_mode,
                hooks,
                budget,
                color.as_ref(),
                target,
                rate,
                size,
                Some(encoder),
                cancel,
                &mut progress,
            );
        }

        let pix_fmt = encode_codec.pixel_format();
        let info = FrameInfo {
            pts: 0,
            time_base: Rational::new(rate.den, rate.num)
                .ok_or_else(|| "invalid time base".to_string())?,
            width: size.0,
            height: size.1,
            format: pix_fmt,
            color: out_color,
        };
        // The HDR frame already holds the PQ or HLG codes its output transform wrote: they go to YCbCr as they are.
        let conv = match options.hdr {
            None => Conversion::display_referred(info.format, info.color),
            Some(_) => Conversion::source_codes(info.format, info.color),
        }
        .map_err(|e| e.to_string())?;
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
                let (rgba, dim) = editor_media::picture::read_picture(&file)?;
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
            let mut mixer = AudioMixer::new(plan, audio_files);
            mixer.set_start_ramp_enabled(false);
            Some(mixer)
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
                    } if clip.timing.reversed
                        || clip.timing.speed.is_some_and(|s| s < 0.0)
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
        let texts = match hooks.font_book.clone() {
            Some(book) => crate::kits::Texts::with_font_book(&gpu.device, canvas_format, book),
            None => crate::kits::Texts::new(&gpu.device, canvas_format),
        };
        let text_kit = texts.kit(&gpu.queue);
        let transitions =
            crate::kits::Transitions::with_pool(&gpu.device, canvas_format, working, pool.clone())?;
        let transition_kit = transitions.kit();
        let scene_passes =
            crate::render_graph::PersistentScenePasses::new(canvas_format, working, pool.clone());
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
            surface: Option<EncoderSurface>,
            index: i64,
            audio: Vec<f32>,
            ready: Option<platform::Ready>,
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
                            if let Some(ready) = item.ready
                                && let Err(e) = ready.wait()
                            {
                                encoder.cancel();
                                return Err(e);
                            }
                            let had_surface = item.surface.is_some();
                            if let Some(surface) = item.surface
                                && let Err(e) = encoder.send(surface, item.index)
                            {
                                encoder.cancel();
                                return Err(e.to_string());
                            }
                            if !item.audio.is_empty()
                                && let Err(e) = encoder.send_audio(&item.audio)
                            {
                                encoder.cancel();
                                return Err(e.to_string());
                            }
                            if had_surface && issued < total_frames {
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
                    surface: Some(surface),
                    index: item.index,
                    audio: item.audio,
                    ready: Some(ready),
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

        let mut pdc_audio = audio_mixer
            .as_ref()
            .map(|m| PdcAudioCompensator::new(m.total_pdc_latency_samples() as usize));
        let mut last_sample_end =
            ((range.start as u128 * AUDIO_MIX_RATE as u128 * rate.den as u128) / rate.num as u128)
                as u64;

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
            if let Err(e) = check_gpu_device_lost(gpu) {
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
            let placed = match drawer.layers_with_passes(
                &mut commands,
                n,
                size,
                true,
                Default::default(),
                Some(&scene_passes),
            ) {
                Ok((p, _)) => p,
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
            last_sample_end = sample_end;
            let n_samples = sample_end.saturating_sub(sample_start) as usize;
            let audio_chunk = if let (Some(mixer), Some(pdc)) =
                (audio_mixer.as_mut(), pdc_audio.as_mut())
                && n_samples > 0
            {
                pdc.mix_compensated(mixer, sample_start, n_samples)
            } else {
                Vec::new()
            };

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
            if (index + 1).is_multiple_of(32) {
                importer.flush();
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

        if let (Some(mixer), Some(pdc)) = (audio_mixer.as_mut(), pdc_audio.as_mut()) {
            let tail = pdc.flush_tail(mixer, last_sample_end);
            if !tail.is_empty()
                && ready_tx
                    .send(Some(EncodedPayload {
                        surface: None,
                        index: total_frames as i64,
                        audio: tail,
                        ready: None,
                    }))
                    .is_err()
            {
                return Err(abort_cleanup(
                    videos,
                    in_flight,
                    ready_tx,
                    recycle_rx,
                    &enc_cancel,
                    enc_thread,
                    "encoder thread terminated early".into(),
                ));
            }
        }

        let _ = ready_tx.send(None);
        drop(ready_tx);
        drop(recycle_rx);
        drop(videos);
        importer.flush();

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

#[cfg(any(target_os = "macos", windows))]
#[allow(clippy::too_many_arguments)]
fn export_rgba_pipeline(
    gpu: &Gpu,
    importer: &editor_gpu::interop::Importer,
    project: &RenderProject,
    files: HashMap<String, PathBuf>,
    range: std::ops::Range<i64>,
    out: &Path,
    options: &ExportOptions,
    alpha_mode: AlphaMode,
    hooks: &ExportHooks,
    budget: MemoryBudget,
    color: Option<&ColorKit>,
    target: OutputTarget,
    rate: Rational,
    size: (u32, u32),
    video_encoder: Option<editor_media::encode::VideoEncoder>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(ExportProgress),
) -> Result<ExportSummary, String> {
    let export_pool = TexturePool::with_budget_bytes(budget.export_texture_pool_bytes);
    let requested_working = if options.codec == ExportCodec::OpenExrSequence32f {
        editor_gpu::working::WorkingFormat::Float32
    } else {
        project.working_format
    };
    let working = crate::kits::working_format_for(&gpu.device, requested_working);
    let canvas_format = rgba_canvas_format(&gpu.device, working);
    let compositor = Compositor::with_pool(&gpu.device, canvas_format, working, export_pool);

    let mut all_media_paths = files.clone();
    crate::color_kit::insert_color_config_path(project, &mut all_media_paths);
    let audio_files = files.clone();
    let mut video_files = HashMap::new();
    let mut pictures = HashMap::new();
    for (id, file) in files {
        if editor_media::picture::is_picture(&file) {
            let (rgba, dim) = editor_media::picture::read_picture(&file)?;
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
        let mut mixer = AudioMixer::new(plan, audio_files);
        mixer.set_start_ramp_enabled(false);
        Some(mixer)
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
                } if clip.timing.reversed
                    || clip.timing.speed.is_some_and(|s| s < 0.0)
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
    let videos = Videos::new(&gpu.device, &gpu.queue, importer, video_files)
        .with_max_decoders(budget.export_max_decoders)
        .with_frame_cache_bytes(budget.export_frame_cache_bytes)
        .with_decoder_surface_cap(budget.decoder_surface_cap)
        .with_retain_previous(has_retime)
        .with_idle_close(budget.export_idle_decoder_frames)
        .with_working_format(working);
    if let Some(kit) = color {
        videos.set_hdr_signals(kit.accepts(Signal::Pq), kit.accepts(Signal::Hlg));
    }
    let frames = |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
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
        crate::kits::plan_effects_for_color(color, fx, w, h, t)
    };
    let effect_kit = effects.kit_with_plan(&effect_plan);
    let texts = match hooks.font_book.clone() {
        Some(book) => crate::kits::Texts::with_font_book(&gpu.device, canvas_format, book),
        None => crate::kits::Texts::new(&gpu.device, canvas_format),
    };
    let text_kit = texts.kit(&gpu.queue);
    let transitions =
        crate::kits::Transitions::with_pool(&gpu.device, canvas_format, working, pool.clone())?;
    let transition_kit = transitions.kit();
    let scene_passes =
        crate::render_graph::PersistentScenePasses::new(canvas_format, working, pool.clone());
    let pin = editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, canvas_format, pool);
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
        color,
    };

    let canvas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("export rgba canvas"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: canvas_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let bpp = readback_bytes_per_pixel(canvas_format);
    let row_bytes = (size.0 * bpp).next_multiple_of(256);
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("export rgba readback"),
        size: u64::from(row_bytes) * u64::from(size.1),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    // Ensure sequence output directory exists up front.
    if options.codec.is_image_sequence() {
        let first_frame = sequence_frame_path(out, 0, options.codec.default_extension());
        if let Some(parent) = first_frame.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| format!("create sequence dir: {e}"))?;
        }
    }

    struct SwVideoPayload {
        rgba: Option<Vec<f32>>,
        audio: Vec<f32>,
        index: i64,
    }
    type SwEncoderChannel = (
        mpsc::SyncSender<Option<SwVideoPayload>>,
        Arc<AtomicBool>,
        std::thread::JoinHandle<Result<editor_media::encode::EncodeSummary, String>>,
    );
    let mut enc_channel: Option<SwEncoderChannel> = if let Some(mut enc) = video_encoder {
        let (tx, rx) = mpsc::sync_channel::<Option<SwVideoPayload>>(2);
        let enc_cancel = Arc::new(AtomicBool::new(false));
        let enc_cancel_thread = Arc::clone(&enc_cancel);
        let handle = std::thread::Builder::new()
            .name("export-sw-encode".into())
            .spawn(move || {
                loop {
                    if enc_cancel_thread.load(Ordering::Acquire) {
                        enc.cancel();
                        return Err("export cancelled".to_string());
                    }
                    match rx.recv() {
                        Ok(Some(item)) => {
                            if enc_cancel_thread.load(Ordering::Acquire) {
                                enc.cancel();
                                return Err("export cancelled".to_string());
                            }
                            if let Some(ref rgba) = item.rgba
                                && let Err(e) =
                                    enc.send_rgba_f32(rgba, size.0, size.1, item.index, alpha_mode)
                            {
                                enc.cancel();
                                return Err(e.to_string());
                            }
                            if !item.audio.is_empty()
                                && let Err(e) = enc.send_audio(&item.audio)
                            {
                                enc.cancel();
                                return Err(e.to_string());
                            }
                        }
                        Ok(None) => return enc.finish().map_err(|e| e.to_string()),
                        Err(_) => {
                            enc.cancel();
                            return Err("export cancelled".to_string());
                        }
                    }
                }
            })
            .map_err(|e| format!("spawn software encoder thread: {e}"))?;
        Some((tx, enc_cancel, handle))
    } else {
        None
    };

    let abort_sw = |enc_channel: &mut Option<SwEncoderChannel>, err_msg: String| -> String {
        if let Some((tx, enc_cancel, handle)) = enc_channel.take() {
            enc_cancel.store(true, Ordering::Release);
            drop(tx);
            match handle.join() {
                Ok(Err(e)) if err_msg == "export cancelled" || e != "export cancelled" => e,
                _ => err_msg,
            }
        } else {
            err_msg
        }
    };

    let started = Instant::now();
    let total_frames = (range.end - range.start) as usize;
    let mut done_frames = 0usize;
    let mut seq_bytes = 0u64;
    let mut seq_audio_samples = Vec::<f32>::new();
    let mut pdc_audio = audio_mixer
        .as_ref()
        .map(|m| PdcAudioCompensator::new(m.total_pdc_latency_samples() as usize));
    let mut last_sample_end = ((range.start as u128 * AUDIO_MIX_RATE as u128 * rate.den as u128)
        / rate.num as u128) as u64;
    let is_openexr = matches!(
        options.codec,
        ExportCodec::OpenExrSequence16f | ExportCodec::OpenExrSequence32f
    );

    for (index, n) in range.clone().enumerate() {
        if cancel.load(Ordering::Acquire) {
            videos.abandon();
            return Err(abort_sw(&mut enc_channel, "export cancelled".into()));
        }
        if let Err(e) = check_gpu_device_lost(gpu) {
            videos.abandon();
            return Err(abort_sw(&mut enc_channel, e));
        }
        compositor.pool().advance_frame();
        let mut commands = gpu.device.create_command_encoder(&Default::default());
        let placed = match drawer.layers_with_passes(
            &mut commands,
            n,
            size,
            true,
            Default::default(),
            Some(&scene_passes),
        ) {
            Ok((p, _)) => p,
            Err(e) => {
                drop(commands);
                videos.abandon();
                return Err(abort_sw(&mut enc_channel, format!("frame {n}: {e}")));
            }
        };
        let layers = match drawer.resolve(&placed) {
            Ok(l) => l,
            Err(e) => {
                drop(commands);
                videos.abandon();
                return Err(abort_sw(&mut enc_channel, e));
            }
        };
        let comp_res = if is_openexr && color.is_some() {
            // Color-managed OpenEXR exports preserve scene-linear working-space values without
            // baking an SDR display view transform or sRGB OETF.
            if alpha_mode.preserves_alpha() {
                compositor.encode_picture_layers(&gpu.device, &mut commands, &canvas, &layers);
                Ok(())
            } else {
                drawer.composite_over_background(
                    &mut commands,
                    &canvas,
                    project.background,
                    &layers,
                )
            }
        } else if alpha_mode.preserves_alpha() {
            composite_transparent_frame(
                &gpu.device,
                &gpu.queue,
                &compositor,
                color,
                &mut commands,
                &canvas,
                &layers,
                target,
            )
        } else {
            drawer.composite_frame(&mut commands, &canvas, &layers, target)
        };
        drop(layers);
        if let Err(e) = comp_res {
            drop(commands);
            videos.abandon();
            return Err(abort_sw(&mut enc_channel, format!("frame {n}: {e}")));
        }
        compositor.pool().trim_stale(2);

        commands.copy_texture_to_buffer(
            canvas.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: Some(size.1),
                },
            },
            canvas.size(),
        );
        gpu.queue.submit([commands.finish()]);
        videos.retire(&gpu.queue);
        if (index + 1).is_multiple_of(32) {
            importer.flush();
        }

        let rgba = match readback_rgba_f32(
            &gpu.device,
            &readback,
            size.0,
            size.1,
            row_bytes,
            canvas_format,
        ) {
            Ok(buf) => buf,
            Err(e) => {
                videos.abandon();
                return Err(abort_sw(&mut enc_channel, e));
            }
        };

        let sample_start =
            ((n as u128 * AUDIO_MIX_RATE as u128 * rate.den as u128) / rate.num as u128) as u64;
        let sample_end = (((n + 1) as u128 * AUDIO_MIX_RATE as u128 * rate.den as u128)
            / rate.num as u128) as u64;
        last_sample_end = sample_end;
        let n_samples = sample_end.saturating_sub(sample_start) as usize;
        let audio_chunk = if let (Some(mixer), Some(pdc)) =
            (audio_mixer.as_mut(), pdc_audio.as_mut())
            && n_samples > 0
        {
            pdc.mix_compensated(mixer, sample_start, n_samples)
        } else {
            Vec::new()
        };

        if let Some((ref tx, _, _)) = enc_channel {
            if tx
                .send(Some(SwVideoPayload {
                    rgba: Some(rgba),
                    audio: audio_chunk,
                    index: index as i64,
                }))
                .is_err()
            {
                videos.abandon();
                return Err(abort_sw(
                    &mut enc_channel,
                    "encoder thread terminated early".into(),
                ));
            }
        } else {
            let ext = options.codec.default_extension();
            let frame_path = sequence_frame_path(out, index, ext);
            let written = match options.codec {
                ExportCodec::OpenExrSequence16f => {
                    write_exr_frame(&frame_path, size.0, size.1, &rgba, alpha_mode, false)?
                }
                ExportCodec::OpenExrSequence32f => {
                    write_exr_frame(&frame_path, size.0, size.1, &rgba, alpha_mode, true)?
                }
                ExportCodec::PngSequence8 => {
                    write_png_frame(&frame_path, size.0, size.1, &rgba, alpha_mode, false)?
                }
                ExportCodec::PngSequence16 => {
                    write_png_frame(&frame_path, size.0, size.1, &rgba, alpha_mode, true)?
                }
                _ => return Err("unexpected non-sequence codec without video encoder".into()),
            };
            seq_bytes = seq_bytes.saturating_add(written);
            if !audio_chunk.is_empty() {
                seq_audio_samples.extend_from_slice(&audio_chunk);
            }
        }

        done_frames += 1;
        let elapsed = started.elapsed();
        let elapsed_secs = elapsed.as_secs_f64();
        let fps = if elapsed_secs > 0.0 {
            done_frames as f64 / elapsed_secs
        } else {
            0.0
        };
        let eta_ms = if done_frames > 0 && done_frames < total_frames && fps > 0.0 {
            Some((((total_frames - done_frames) as f64 / fps) * 1000.0).round() as u64)
        } else {
            None
        };
        progress(ExportProgress {
            done_frames,
            total_frames,
            fps,
            elapsed_ms: elapsed.as_millis() as u64,
            eta_ms,
        });
    }

    drop(videos);
    importer.flush();

    if cancel.load(Ordering::Acquire) {
        return Err(abort_sw(&mut enc_channel, "export cancelled".into()));
    }

    let trailing_audio =
        if let (Some(mixer), Some(pdc)) = (audio_mixer.as_mut(), pdc_audio.as_mut()) {
            pdc.flush_tail(mixer, last_sample_end)
        } else {
            Vec::new()
        };

    if let Some((tx, _, handle)) = enc_channel.take() {
        if !trailing_audio.is_empty() {
            let _ = tx.send(Some(SwVideoPayload {
                rgba: None,
                audio: trailing_audio,
                index: total_frames as i64,
            }));
        }
        let _ = tx.send(None);
        drop(tx);
        let encode_summary = handle
            .join()
            .map_err(|_| "software encoder thread panicked".to_string())??;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        return Ok(ExportSummary {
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
        });
    }

    if !trailing_audio.is_empty() {
        seq_audio_samples.extend_from_slice(&trailing_audio);
    }

    // Write optional WAV audio sidecar for image sequences.
    let mut audio_samples = 0i64;
    if !seq_audio_samples.is_empty() {
        let wav_path = sequence_audio_sidecar_path(out, options.codec.default_extension());
        let bits_per_sample = match options.audio_codec {
            ExportAudioCodec::PcmS16Le => 16u16,
            _ => 24u16,
        };
        let wav_bytes = write_wav_sidecar(
            &wav_path,
            &seq_audio_samples,
            AUDIO_MIX_RATE,
            2,
            bits_per_sample,
        )?;
        seq_bytes = seq_bytes.saturating_add(wav_bytes);
        audio_samples = (seq_audio_samples.len() / 2) as i64;
    }

    let elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(ExportSummary {
        path: out.to_path_buf(),
        frames: done_frames,
        size,
        bytes: seq_bytes,
        audio_samples,
        elapsed_ms,
        codec: options.codec,
        audio_codec: options.audio_codec,
        loudness: audio_mixer.as_ref().map(AudioMixer::loudness),
        working_format: working,
    })
}

#[cfg(any(target_os = "macos", windows))]
#[allow(clippy::too_many_arguments)]
fn composite_transparent_frame(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    compositor: &Compositor,
    color: Option<&ColorKit>,
    encoder: &mut wgpu::CommandEncoder,
    canvas: &wgpu::Texture,
    layers: &[crate::scene::ResolvedLayer<'_>],
    target: OutputTarget,
) -> Result<(), String> {
    let Some(kit) = color else {
        compositor.encode_picture_layers(device, encoder, canvas, layers);
        return Ok(());
    };
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let working = compositor.pool().take(
        device,
        "alpha working frame",
        (canvas.width(), canvas.height()),
        canvas.format(),
        usage,
    );
    compositor.encode_picture_layers(device, encoder, working.texture(), layers);
    let view = working.texture().create_view(&Default::default());
    kit.to_target(device, queue, encoder, &view, canvas, target)
}

/// Selects the canvas and intermediate texture format for RGBA readback pipelines
/// (`export_rgba_pipeline`, `EngineApi::render_frame_rgba`, MCP `render_project_frame`).
/// Uses `Rgba32Float` whenever the adapter supports `FLOAT32_FILTERABLE` so high-bit-depth exports
/// (12-bit ProRes 4444, 16-bit PNG, OpenEXR) and cached-vs-uncached comparisons keep full 32-bit
/// precision, and falls back to `editor_gpu::working::texture_format(working)` (`Rgba16Float`) on
/// adapters lacking `FLOAT32_FILTERABLE` so filterable bindings never fail wgpu validation.
pub fn rgba_canvas_format(
    device: &wgpu::Device,
    working: editor_gpu::working::WorkingFormat,
) -> wgpu::TextureFormat {
    if editor_gpu::working::supported(device, editor_gpu::working::WorkingFormat::Float32) {
        wgpu::TextureFormat::Rgba32Float
    } else {
        editor_gpu::working::texture_format(working)
    }
}

/// Bytes per pixel for GPU readback of a working texture format (`Rgba32Float` = 16, `Rgba16Float` = 8).
pub fn readback_bytes_per_pixel(format: wgpu::TextureFormat) -> u32 {
    match format {
        wgpu::TextureFormat::Rgba32Float => 16,
        wgpu::TextureFormat::Rgba16Float => 8,
        _ => 4,
    }
}

/// Decodes mapped GPU readback bytes from `Rgba32Float` or `Rgba16Float` into packed `f32` RGBA samples.
pub fn decode_rgba_readback_to_f32(
    format: wgpu::TextureFormat,
    mapped: &[u8],
    width: u32,
    height: u32,
    row_bytes: u32,
) -> Vec<f32> {
    let row_floats = (width as usize) * 4;
    let mut out = Vec::with_capacity(row_floats * (height as usize));
    for y in 0..height as usize {
        let start = y * (row_bytes as usize);
        match format {
            wgpu::TextureFormat::Rgba32Float => {
                let end = start + row_floats * 4;
                for chunk in mapped[start..end].as_chunks::<4>().0 {
                    out.push(f32::from_le_bytes(*chunk));
                }
            }
            wgpu::TextureFormat::Rgba16Float => {
                let end = start + row_floats * 2;
                for chunk in mapped[start..end].as_chunks::<2>().0 {
                    out.push(exr::prelude::f16::from_bits(u16::from_le_bytes(*chunk)).to_f32());
                }
            }
            _ => {
                let end = start + row_floats;
                for &b in &mapped[start..end] {
                    out.push(f32::from(b) / 255.0);
                }
            }
        }
    }
    out
}

/// Stateful offline audio PDC compensator: discards the first `L = total_pdc_latency_samples()`
/// stereo frames of plugin/DSP pre-roll and flushes `L` trailing stereo frames after the final
/// video frame so exported audio stays sample-accurate with video.
pub(crate) struct PdcAudioCompensator {
    known_latency: usize,
    pending_discard: usize,
    total_flush: usize,
}

impl PdcAudioCompensator {
    pub(crate) fn new(initial_latency_samples: usize) -> Self {
        Self {
            known_latency: initial_latency_samples,
            pending_discard: initial_latency_samples,
            total_flush: initial_latency_samples,
        }
    }

    pub(crate) fn apply_chunk(&mut self, buf: Vec<f32>, current_latency: usize) -> Vec<f32> {
        let n_samples = buf.len() / 2;
        if current_latency > self.known_latency {
            let delta = current_latency - self.known_latency;
            self.known_latency = current_latency;
            self.pending_discard += delta;
            self.total_flush += delta;
        }
        if self.pending_discard == 0 {
            return buf;
        }
        let drop_frames = self.pending_discard.min(n_samples);
        self.pending_discard -= drop_frames;
        if drop_frames == n_samples {
            Vec::new()
        } else {
            buf[(drop_frames * 2)..].to_vec()
        }
    }

    pub(crate) fn mix_compensated(
        &mut self,
        mixer: &mut AudioMixer,
        sample_start: u64,
        n_samples: usize,
    ) -> Vec<f32> {
        if n_samples == 0 {
            return Vec::new();
        }
        let mut buf = vec![0.0_f32; n_samples * 2];
        mixer.mix_block(sample_start, &mut buf, 1.0, false);
        let cur = mixer.total_pdc_latency_samples() as usize;
        self.apply_chunk(buf, cur)
    }

    pub(crate) fn flush_tail(&mut self, mixer: &mut AudioMixer, mut sample_pos: u64) -> Vec<f32> {
        let cur = mixer.total_pdc_latency_samples() as usize;
        if cur > self.known_latency {
            let delta = cur - self.known_latency;
            self.known_latency = cur;
            self.pending_discard += delta;
            self.total_flush += delta;
        }
        if self.total_flush == 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.total_flush * 2);
        let mut remaining = self.total_flush;
        self.total_flush = 0;
        while remaining > 0 {
            let chunk_frames = remaining.min(4096);
            let mut buf = vec![0.0_f32; chunk_frames * 2];
            mixer.mix_block(sample_pos, &mut buf, 1.0, false);
            sample_pos = sample_pos.saturating_add(chunk_frames as u64);
            let drop_frames = self.pending_discard.min(chunk_frames);
            self.pending_discard -= drop_frames;
            if drop_frames < chunk_frames {
                out.extend_from_slice(&buf[(drop_frames * 2)..]);
            }
            remaining -= chunk_frames;
        }
        out
    }
}

#[cfg(any(target_os = "macos", windows))]
fn readback_rgba_f32(
    device: &wgpu::Device,
    buffer: &wgpu::Buffer,
    width: u32,
    height: u32,
    row_bytes: u32,
    format: wgpu::TextureFormat,
) -> Result<Vec<f32>, String> {
    let slice = buffer.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| format!("gpu poll readback: {e}"))?;
    rx.recv()
        .map_err(|_| "gpu readback map channel closed".to_string())?
        .map_err(|e| format!("gpu readback map failed: {e}"))?;
    let mapped = slice
        .get_mapped_range()
        .map_err(|e| format!("gpu readback range failed: {e}"))?;
    let out = decode_rgba_readback_to_f32(format, &mapped, width, height, row_bytes);
    drop(mapped);
    buffer.unmap();
    Ok(out)
}

#[inline]
fn apply_alpha_mode_pixel(rgba: &[f32], idx: usize, alpha_mode: AlphaMode) -> (f32, f32, f32, f32) {
    let r = rgba[idx];
    let g = rgba[idx + 1];
    let b = rgba[idx + 2];
    let a = rgba[idx + 3].clamp(0.0, 1.0);
    match alpha_mode {
        AlphaMode::None => (r, g, b, 1.0),
        AlphaMode::Straight => (r, g, b, a),
        AlphaMode::Premultiplied => (r * a, g * a, b * a, a),
    }
}

fn write_exr_frame(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[f32],
    alpha_mode: AlphaMode,
    float32: bool,
) -> Result<u64, String> {
    let w = width as usize;
    let h = height as usize;
    if float32 {
        exr::prelude::write_rgba_file(path, w, h, |x, y| {
            let idx = (y * w + x) * 4;
            apply_alpha_mode_pixel(rgba, idx, alpha_mode)
        })
        .map_err(|e| format!("write EXR 32f {}: {e}", path.display()))?;
    } else {
        exr::prelude::write_rgba_file(path, w, h, |x, y| {
            let idx = (y * w + x) * 4;
            let (r, g, b, a) = apply_alpha_mode_pixel(rgba, idx, alpha_mode);
            (
                exr::prelude::f16::from_f32(r),
                exr::prelude::f16::from_f32(g),
                exr::prelude::f16::from_f32(b),
                exr::prelude::f16::from_f32(a),
            )
        })
        .map_err(|e| format!("write EXR 16f {}: {e}", path.display()))?;
    }
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

fn write_png_frame(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[f32],
    alpha_mode: AlphaMode,
    bit16: bool,
) -> Result<u64, String> {
    let file =
        std::fs::File::create(path).map_err(|e| format!("create PNG {}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    let pixels = (width as usize) * (height as usize);
    if bit16 {
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut data = Vec::with_capacity(pixels * 8);
        for p in 0..pixels {
            let (r, g, b, a) = apply_alpha_mode_pixel(rgba, p * 4, alpha_mode);
            for ch in [r, g, b, a] {
                let v = (ch.clamp(0.0, 1.0) * 65535.0).round() as u16;
                data.extend_from_slice(&v.to_be_bytes());
            }
        }
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(&data))
            .map_err(|e| format!("write PNG 16-bit {}: {e}", path.display()))?;
    } else {
        encoder.set_depth(png::BitDepth::Eight);
        let mut data = Vec::with_capacity(pixels * 4);
        for p in 0..pixels {
            let (r, g, b, a) = apply_alpha_mode_pixel(rgba, p * 4, alpha_mode);
            for ch in [r, g, b, a] {
                data.push((ch.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(&data))
            .map_err(|e| format!("write PNG 8-bit {}: {e}", path.display()))?;
    }
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

fn write_wav_sidecar(
    path: &Path,
    interleaved_f32: &[f32],
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
) -> Result<u64, String> {
    use std::io::Write;
    let bytes_per_sample = u32::from(bits_per_sample / 8);
    let data_bytes = (interleaved_f32.len() as u32).saturating_mul(bytes_per_sample);
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(block_align);
    let file =
        std::fs::File::create(path).map_err(|e| format!("create WAV {}: {e}", path.display()))?;
    let mut w = std::io::BufWriter::new(file);
    let mut write_all = |b: &[u8]| w.write_all(b).map_err(|e| format!("write WAV: {e}"));
    write_all(b"RIFF")?;
    write_all(&36u32.saturating_add(data_bytes).to_le_bytes())?;
    write_all(b"WAVE")?;
    write_all(b"fmt ")?;
    write_all(&16u32.to_le_bytes())?;
    write_all(&1u16.to_le_bytes())?; // PCM
    write_all(&channels.to_le_bytes())?;
    write_all(&sample_rate.to_le_bytes())?;
    write_all(&byte_rate.to_le_bytes())?;
    write_all(&block_align.to_le_bytes())?;
    write_all(&bits_per_sample.to_le_bytes())?;
    write_all(b"data")?;
    write_all(&data_bytes.to_le_bytes())?;
    if bits_per_sample == 16 {
        for &s in interleaved_f32 {
            let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            write_all(&v.to_le_bytes())?;
        }
    } else {
        for &s in interleaved_f32 {
            let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
            let bytes = v.to_le_bytes();
            write_all(&bytes[..3])?;
        }
    }
    w.flush().map_err(|e| format!("flush WAV: {e}"))?;
    drop(w);
    Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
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

    #[test]
    fn aud_08_pdc_compensator_discards_leading_and_flushes_trailing_samples() {
        let latency = 5usize;
        let total_samples = 16usize;
        let mut comp = PdcAudioCompensator::new(latency);
        let delayed_sample = |out_idx: usize| -> [f32; 2] {
            if out_idx < latency {
                [0.0, 0.0]
            } else {
                let src = out_idx - latency;
                if src < total_samples {
                    [src as f32 + 1.0, -(src as f32 + 1.0)]
                } else {
                    [0.0, 0.0]
                }
            }
        };
        let mut collected = Vec::new();
        let mut cursor = 0usize;
        for _ in 0..4 {
            let mut chunk = Vec::with_capacity(8);
            for _ in 0..4 {
                chunk.extend_from_slice(&delayed_sample(cursor));
                cursor += 1;
            }
            collected.extend_from_slice(&comp.apply_chunk(chunk, latency));
        }
        let remaining = comp.total_flush;
        assert_eq!(remaining, latency);
        let mut tail_raw = Vec::with_capacity(remaining * 2);
        for _ in 0..remaining {
            tail_raw.extend_from_slice(&delayed_sample(cursor));
            cursor += 1;
        }
        collected.extend_from_slice(&comp.apply_chunk(tail_raw, latency));
        assert_eq!(collected.len(), total_samples * 2);
        for i in 0..total_samples {
            assert_eq!(collected[i * 2], i as f32 + 1.0, "sample {i} L misaligned");
            assert_eq!(
                collected[i * 2 + 1],
                -(i as f32 + 1.0),
                "sample {i} R misaligned"
            );
        }
    }

    #[test]
    fn gpu_02_decode_rgba_readback_widens_rgba16f_and_preserves_rgba32f() {
        let (w, h) = (2u32, 2u32);
        let expected: Vec<f32> = vec![
            0.25, 0.5, 1.0, 1.0, 2.0, 0.0, 0.75, 0.5, 0.125, 0.25, 0.5, 1.0, 4.0, 1.5, 0.0, 1.0,
        ];
        let row16 = 256u32;
        let mut buf16 = vec![0u8; (row16 * h) as usize];
        for y in 0..h as usize {
            for x in 0..(w as usize * 4) {
                let bits = exr::prelude::f16::from_f32(expected[y * w as usize * 4 + x]).to_bits();
                let at = y * row16 as usize + x * 2;
                buf16[at..at + 2].copy_from_slice(&bits.to_le_bytes());
            }
        }
        let dec16 =
            decode_rgba_readback_to_f32(wgpu::TextureFormat::Rgba16Float, &buf16, w, h, row16);
        assert_eq!(dec16, expected);

        let row32 = 256u32;
        let mut buf32 = vec![0u8; (row32 * h) as usize];
        for y in 0..h as usize {
            for x in 0..(w as usize * 4) {
                let at = y * row32 as usize + x * 4;
                buf32[at..at + 4].copy_from_slice(&expected[y * w as usize * 4 + x].to_le_bytes());
            }
        }
        let dec32 =
            decode_rgba_readback_to_f32(wgpu::TextureFormat::Rgba32Float, &buf32, w, h, row32);
        assert_eq!(dec32, expected);
    }
}
