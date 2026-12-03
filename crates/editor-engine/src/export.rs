//! A project's export (M2 base, M10 pipelined multi-codec + muxed audio): draws every frame of a range through
//! the GPU compositor, converts to the target YUV layout (`P010` HEVC Main 10, `NV12` H.264, `P210` ProRes), mixes
//! frame-aligned 48 kHz stereo audio via `AudioMixer`, and feeds a bounded 3-deep overlapped hardware encoder thread.

use crate::audio_mixer::{AUDIO_MIX_RATE, AudioMixer};
use crate::scene::ClipStageProvider;
#[cfg(any(target_os = "macos", windows))]
use crate::scene::{FrameDrawer, VideoKit, place};
#[cfg(any(target_os = "macos", windows))]
use crate::video::Videos;
use editor_core::project::Project;
use editor_gpu::color::ColorSpaceRegistry;
#[cfg(any(target_os = "macos", windows))]
use editor_gpu::compositing::{Compositor, Picture};
use editor_gpu::device::Gpu;
#[cfg(any(target_os = "macos", windows))]
use editor_media::encode::{AudioEncodeCodec, AudioEncodeSettings, EncodeCodec};
#[cfg(any(target_os = "macos", windows))]
use editor_types::{ColorInfo, FrameInfo, Matrix, Primaries, Range, Rational, Transfer};
#[cfg(target_os = "macos")]
use std::any::Any;
use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

/// Maximum frames simultaneously in flight across GPU rendering and hardware encoding.
const PIPELINE_DEPTH: usize = 3;
/// Frames after which an export closes a decoder no frame used: about half a second, so a slow clip whose frames repeat
/// from the frame cache keeps its decoder.
const EXPORT_IDLE_DECODER_FRAMES: usize = 30;

/// Output video codec supported by the export pipeline.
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

/// Output audio codec muxed during export.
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

/// Options controlling an export run.
#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub codec: ExportCodec,
    pub audio_codec: ExportAudioCodec,
    /// Bits per pixel used when `bit_rate` is `None` (0.1.11's presets sit between 0.1 and 0.4).
    pub bits_per_pixel: f64,
    /// Explicit video bitrate in bits/s; overrides `bits_per_pixel` when `Some`. Ignored by ProRes.
    pub bit_rate: Option<i64>,
    /// Target audio bitrate in bits/s for AAC (default 192_000). Ignored by PCM.
    pub audio_bit_rate: i64,
    /// Optional explicit output size `(width, height)` (must be even and >= 2).
    pub size: Option<(u32, u32)>,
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
        }
    }
}

/// Optional vertical hooks attached to export runs (custom color spaces and clip stages such as Gyroflow).
#[derive(Clone)]
pub struct ExportHooks {
    pub color_spaces: Arc<ColorSpaceRegistry>,
    pub stage_provider: Option<Arc<dyn ClipStageProvider>>,
}

impl Default for ExportHooks {
    fn default() -> Self {
        Self {
            color_spaces: Arc::new(ColorSpaceRegistry::with_defaults()),
            stage_provider: None,
        }
    }
}

/// Progress snapshot emitted after each completed frame in [`export_project_with_options`].
#[derive(Clone, Debug)]
pub struct ExportProgress {
    pub done_frames: usize,
    pub total_frames: usize,
    pub fps: f64,
    pub elapsed_ms: u64,
    pub eta_ms: Option<u64>,
}

/// What a finished export wrote.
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
}

/// Legacy M2 summary kept for `export_project` callers.
#[derive(Debug)]
pub struct Exported {
    pub frames: usize,
    pub size: (u32, u32),
    pub bytes: u64,
}

/// Platform export capabilities reported to the UI / CLI.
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

/// The working canvas the frames are drawn in before they are written as codes.
#[cfg(any(target_os = "macos", windows))]
const CANVAS: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The project's frame rate as the fraction it stands for (59.94 as 60000 / 1001).
#[cfg(any(target_os = "macos", windows))]
fn project_rate(fps: f64) -> Rational {
    let r = editor_core::time::to_rate(fps);
    Rational::new(r.num, r.den).expect("a frame rate")
}

/// Scale a dimension and round up to the nearest even number (0.1.11's `scaledResolution` in `export-options.ts`,
/// used for the 1.0, 0.666 and 0.5 export sizes).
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

/// Exports `range` of `project` using the default M2 signature (HEVC Main 10 + AAC if the project has audio).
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

/// Exports `range` of `project` to `out` with bounded 3-deep GPU->encoder overlap, muxed 48 kHz audio, progress
/// telemetry, and cooperative cancellation.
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

/// Same as [`export_project_with_options`] with vertical [`ExportHooks`] (`ColorSpaceRegistry` and [`ClipStageProvider`]).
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
        #[cfg(target_os = "macos")]
        use editor_gpu::interop::corevideo::CoreVideoImporter;
        use editor_media::encode::{EncodeBackend, EncodeSettings, EncoderSurface, VideoEncoder};

        if cancel.load(Ordering::Acquire) {
            return Err("export cancelled".into());
        }
        #[cfg(windows)]
        if matches!(
            options.codec,
            ExportCodec::ProRes422 | ExportCodec::ProRes422Hq
        ) {
            return Err("Apple ProRes hardware export is only available on macOS".into());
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

        let encode_codec = options.codec.encode_codec();
        let pix_fmt = encode_codec.pixel_format();
        let rate = project_rate(project.fps);
        let info = FrameInfo {
            pts: 0,
            time_base: Rational::new(rate.den, rate.num).expect("a time base"),
            width: size.0,
            height: size.1,
            format: pix_fmt,
            color: ColorInfo {
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt709,
                matrix: Matrix::Bt709,
                range: Range::Limited,
            },
        };
        let conv =
            Conversion::display_referred(info.format, info.color).map_err(|e| e.to_string())?;
        let importer = Importer::new(gpu).map_err(|e| e.to_string())?;
        #[cfg(target_os = "macos")]
        let writer = CoreVideoImporter::new_writable(&gpu.device).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let export_slot = importer
            .d3d11()
            .export_slot_for(pix_fmt, size)
            .map_err(|e| e.to_string())?;
        let to_yuv = LinearToYuv::new(&gpu.device);
        let compositor = Compositor::new(&gpu.device, CANVAS);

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
        let videos = Videos::new(&gpu.device, &gpu.queue, &importer, video_files)
            .with_idle_close(EXPORT_IDLE_DECODER_FRAMES);
        let frames =
            |e: &mut wgpu::CommandEncoder, l: &str, m: &str, t: f64| videos.frame(e, l, m, t);
        let frame_from_path = |e: &mut wgpu::CommandEncoder, l: &str, k: &str, p: &Path, t: f64| {
            videos.frame_from_path(e, l, k, p, t)
        };
        let orig_path = |m: &str| videos.original_path(m);
        let retime = crate::retime::RetimePasses::new(CANVAS);
        let kit = VideoKit {
            frames: &frames,
            frame_from_path: Some(&frame_from_path),
            original_path: Some(&orig_path),
            resolved_path: None,
            stages: hooks.stage_provider.as_deref(),
            queue: Some(&gpu.queue),
            retime: Some(&retime),
            source_cache: None,
        };
        let pool = compositor.pool().clone();
        let effects = crate::kits::Effects::with_pool_and_color_spaces(
            &gpu.device,
            CANVAS,
            pool.clone(),
            hooks.color_spaces.clone(),
        )?;
        let effect_kit = effects.kit();
        let texts = crate::kits::Texts::new(&gpu.device, CANVAS);
        let text_kit = texts.kit(&gpu.queue);
        let transitions = crate::kits::Transitions::with_pool(&gpu.device, CANVAS, pool.clone())?;
        let transition_kit = transitions.kit();
        let pin = editor_gpu::compositing::pin::PinWarper::with_pool(&gpu.device, CANVAS, pool);
        let drawer = FrameDrawer {
            device: &gpu.device,
            compositor: &compositor,
            format: CANVAS,
            project,
            pictures: &picture_of,
            place: &place,
            text: Some(&text_kit),
            lottie: None,
            transitions: Some(&transition_kit),
            effects: Some(&effect_kit),
            pin: Some(&pin),
            video: Some(&kit),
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
            format: CANVAS,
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
        #[cfg(target_os = "macos")]
        let backend = EncodeBackend::VideoToolbox;
        #[cfg(windows)]
        let backend = EncodeBackend::Nvenc(crate::source::d3d11_device(&importer));
        let mut encoder = VideoEncoder::create(
            out,
            &EncodeSettings {
                backend,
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
        )
        .map_err(|e| e.to_string())?;

        let total_frames = (range.end - range.start) as usize;
        let initial = total_frames.min(PIPELINE_DEPTH);
        let (recycle_tx, recycle_rx) = mpsc::sync_channel::<EncoderSurface>(PIPELINE_DEPTH);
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
        }
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Option<EncodedPayload>>(PIPELINE_DEPTH);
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

        #[cfg(target_os = "macos")]
        struct InFlightFrame {
            index: i64,
            audio: Vec<f32>,
            fence: mpsc::Receiver<Vec<Box<dyn Any + Send>>>,
        }

        let started = Instant::now();
        #[cfg(target_os = "macos")]
        let mut in_flight: VecDeque<InFlightFrame> = VecDeque::with_capacity(PIPELINE_DEPTH);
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

        #[cfg(target_os = "macos")]
        let flush_completed = |gpu: &Gpu,
                               in_flight: &mut VecDeque<InFlightFrame>,
                               ready_tx: &mpsc::SyncSender<Option<EncodedPayload>>,
                               done_frames: &mut usize,
                               progress: &mut dyn FnMut(ExportProgress),
                               wait_next: bool|
         -> Result<(), String> {
            if wait_next && !in_flight.is_empty() {
                gpu.device
                    .poll(wgpu::PollType::wait_indefinitely())
                    .map_err(|e| e.to_string())?;
            } else {
                let _ = gpu.device.poll(wgpu::PollType::Poll);
            }
            while let Some(front) = in_flight.front() {
                let ready = match front.fence.try_recv() {
                    Ok(kept) => Some(kept),
                    Err(mpsc::TryRecvError::Empty) if wait_next => match front.fence.recv() {
                        Ok(kept) => Some(kept),
                        Err(_) => return Err("the encoder surface was not given back".into()),
                    },
                    Err(mpsc::TryRecvError::Empty) => None,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("the encoder surface was not given back".into());
                    }
                };
                let Some(kept) = ready else {
                    break;
                };
                let item = in_flight.pop_front().unwrap();
                let surface = kept
                    .into_iter()
                    .find_map(|b| b.downcast::<EncoderSurface>().ok())
                    .ok_or("the lease kept no encoder surface")?;
                if ready_tx
                    .send(Some(EncodedPayload {
                        surface: *surface,
                        index: item.index,
                        audio: item.audio,
                    }))
                    .is_err()
                {
                    return Err("encoder thread terminated early".into());
                }
                record_progress(done_frames, progress);
                // Only block on one frame per `wait_next` call so GPU can overlap with encode.
                if wait_next && in_flight.len() < PIPELINE_DEPTH {
                    break;
                }
            }
            Ok(())
        };

        let abort_cleanup = |videos: Videos<'_>,
                             #[cfg(target_os = "macos")] in_flight: VecDeque<InFlightFrame>,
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
            #[cfg(target_os = "macos")]
            for item in in_flight {
                let _ = item.fence.recv();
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
                    #[cfg(target_os = "macos")]
                    in_flight,
                    ready_tx,
                    recycle_rx,
                    &enc_cancel,
                    enc_thread,
                    "export cancelled".into(),
                ));
            }
            #[cfg(target_os = "macos")]
            while in_flight.len() >= PIPELINE_DEPTH {
                if let Err(e) = flush_completed(
                    gpu,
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

            let mut commands = gpu.device.create_command_encoder(&Default::default());
            let placed = match if size == (project.width, project.height) {
                drawer.layers(&mut commands, n)
            } else {
                drawer.layers_at(&mut commands, n, size)
            } {
                Ok(p) => p,
                Err(e) => {
                    drop(commands);
                    return Err(abort_cleanup(
                        videos,
                        #[cfg(target_os = "macos")]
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
                        #[cfg(target_os = "macos")]
                        in_flight,
                        ready_tx,
                        recycle_rx,
                        &enc_cancel,
                        enc_thread,
                        e,
                    ));
                }
            };
            compositor.encode_layers(
                &gpu.device,
                &mut commands,
                &canvas,
                project.background,
                &layers,
            );
            drop(layers);

            let surface = match recycle_rx.recv() {
                Ok(s) => s,
                Err(_) => {
                    drop(commands);
                    return Err(abort_cleanup(
                        videos,
                        #[cfg(target_os = "macos")]
                        in_flight,
                        ready_tx,
                        recycle_rx,
                        &enc_cancel,
                        enc_thread,
                        "encoder stopped receiving frames".into(),
                    ));
                }
            };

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

            #[cfg(target_os = "macos")]
            {
                let lease = match writer.import_surface(&gpu.device, surface, info) {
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
                            e.to_string(),
                        ));
                    }
                };
                to_yuv.encode(
                    &gpu.device,
                    &mut commands,
                    &canvas,
                    &lease.planes,
                    info.format,
                    &conv,
                );
                gpu.queue.submit([commands.finish()]);
                videos.retire(&gpu.queue);

                let (fence_tx, fence_rx) = mpsc::channel();
                lease.retire_with(&gpu.queue, move |kept| {
                    let _ = fence_tx.send(kept);
                });

                in_flight.push_back(InFlightFrame {
                    index: index as i64,
                    audio: audio_chunk,
                    fence: fence_rx,
                });

                if let Err(e) = flush_completed(
                    gpu,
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

            #[cfg(windows)]
            {
                to_yuv.encode(
                    &gpu.device,
                    &mut commands,
                    &canvas,
                    &export_slot.planes,
                    info.format,
                    &conv,
                );
                let rendered = match importer.d3d11().signal_next_submit() {
                    Ok(v) => v,
                    Err(e) => {
                        drop(commands);
                        return Err(abort_cleanup(
                            videos,
                            ready_tx,
                            recycle_rx,
                            &enc_cancel,
                            enc_thread,
                            e.to_string(),
                        ));
                    }
                };
                gpu.queue.submit([commands.finish()]);
                videos.retire(&gpu.queue);
                if let Err(e) = importer
                    .d3d11()
                    .export_frame(&export_slot, rendered, &surface)
                {
                    return Err(abort_cleanup(
                        videos,
                        ready_tx,
                        recycle_rx,
                        &enc_cancel,
                        enc_thread,
                        e.to_string(),
                    ));
                }
                if ready_tx
                    .send(Some(EncodedPayload {
                        surface,
                        index: index as i64,
                        audio: audio_chunk,
                    }))
                    .is_err()
                {
                    return Err(abort_cleanup(
                        videos,
                        ready_tx,
                        recycle_rx,
                        &enc_cancel,
                        enc_thread,
                        "encoder thread terminated early".into(),
                    ));
                }
                record_progress(&mut done_frames, &mut progress);
            }
        }

        #[cfg(target_os = "macos")]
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
                gpu,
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
                #[cfg(target_os = "macos")]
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
        })
    }
}
