use crate::decode::DecodeError as Error;
use editor_ffmpeg_sys as ff;
use editor_types::{AlphaMode, ColorInfo, Matrix, Primaries, Range, Rational, Transfer};
use std::ffi::{CStr, CString, c_void};
use std::path::{Path, PathBuf};
use std::ptr;

#[path = "encode_io.rs"]
mod io;
pub use io::{replace_file_atomically, temp_export_path};

#[cfg(target_os = "macos")]
#[path = "encode_macos.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", windows)))]
#[path = "encode_other.rs"]
mod platform;
#[cfg(windows)]
#[path = "encode_windows.rs"]
mod platform;

type HwEncoderSpec = (
    &'static str,
    Option<ff::AVPixelFormat::Type>,
    ff::AVPixelFormat::Type,
);

pub(super) fn err(op: &'static str, code: i32) -> Error {
    let mut buf = [0 as libc::c_char; 256];
    // SAFETY: av_strerror writes at most buf.len() bytes, NUL-terminated.
    unsafe { ff::av_strerror(code, buf.as_mut_ptr(), buf.len()) };
    let message = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    Error { op, code, message }
}

fn plain(op: &'static str, message: impl Into<String>) -> Error {
    Error {
        op,
        code: 0,
        message: message.into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EncodeCodec {
    #[default]
    HevcMain10,
    H264Nv12,
    ProRes422,
    ProRes422Hq,
    ProRes4444,
    WebmVp9Alpha,
    DnxHrHq,
    DnxHrHqx,
    DnxHr444,
    Av1,
}

impl EncodeCodec {
    pub fn pixel_format(self) -> editor_types::PixelFormat {
        match self {
            Self::HevcMain10 => editor_types::PixelFormat::P010,
            Self::H264Nv12 | Self::WebmVp9Alpha | Self::Av1 => editor_types::PixelFormat::Nv12,
            Self::ProRes422
            | Self::ProRes422Hq
            | Self::ProRes4444
            | Self::DnxHrHq
            | Self::DnxHrHqx
            | Self::DnxHr444 => editor_types::PixelFormat::P210,
        }
    }

    pub fn container_extension(self) -> &'static str {
        match self {
            Self::HevcMain10 | Self::H264Nv12 | Self::Av1 => "mp4",
            Self::ProRes422
            | Self::ProRes422Hq
            | Self::ProRes4444
            | Self::DnxHrHq
            | Self::DnxHrHqx
            | Self::DnxHr444 => "mov",
            Self::WebmVp9Alpha => "webm",
        }
    }

    pub fn supports_alpha(self) -> bool {
        matches!(self, Self::ProRes4444 | Self::WebmVp9Alpha)
    }

    pub fn uses_software_path(self, backend: &EncodeBackend) -> bool {
        matches!(
            (backend, self),
            (EncodeBackend::Software, _)
                | (
                    _,
                    Self::ProRes4444
                        | Self::WebmVp9Alpha
                        | Self::DnxHrHq
                        | Self::DnxHrHqx
                        | Self::DnxHr444,
                )
                | (EncodeBackend::VideoToolbox, Self::Av1)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AudioEncodeCodec {
    #[default]
    Aac,
    PcmS16Le,
    PcmS24Le,
    Opus,
}

#[derive(Clone, Debug)]
pub struct AudioEncodeSettings {
    pub codec: AudioEncodeCodec,
    pub sample_rate: u32,
    pub channels: u16,
    pub bit_rate: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeBackend {
    VideoToolbox,
    #[cfg(windows)]
    Nvenc(crate::decode::D3d11Device),
    Software,
}

/// Static HDR10 metadata (SMPTE ST 2086 mastering display colour volume and CTA-861.3 content light level).
///
/// Chromaticity coordinates use SMPTE ST 2086 units of `1 / 50_000` (0.00002), and luminances use units of
/// `1 / 10_000` cd/m² (0.0001 nits), matching both FFmpeg rationals and the ISO BMFF `mdcv` box without rounding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hdr10Metadata {
    /// CIE 1931 xy chromaticity of mastering display primaries in `(R, G, B)` order (`1 / 50_000` units).
    pub display_primaries_50000: [[u16; 2]; 3],
    /// CIE 1931 xy chromaticity of the mastering display white point (`1 / 50_000` units).
    pub white_point_50000: [u16; 2],
    /// Minimum mastering display luminance in `1 / 10_000` cd/m² units (e.g. `50` = `0.005` cd/m²).
    pub min_luminance_10000: u32,
    /// Maximum mastering display luminance in `1 / 10_000` cd/m² units (e.g. `10_000_000` = `1000` cd/m²).
    pub max_luminance_10000: u32,
    /// Maximum Content Light Level (`MaxCLL`) in cd/m² (0 if unspecified).
    pub max_cll: u32,
    /// Maximum Frame-Average Light Level (`MaxFALL`) in cd/m² (0 if unspecified).
    pub max_fall: u32,
}

impl Hdr10Metadata {
    /// SMPTE ST 2086 Display P3 (D65) mastering display at `0.005..1000` cd/m² with `MaxCLL=1000`, `MaxFALL=400`.
    pub const DISPLAY_P3_D65_1000_NITS: Self = Self {
        display_primaries_50000: [
            [34_000, 16_000], // Red   (0.680, 0.320)
            [13_250, 34_500], // Green (0.265, 0.690)
            [7_500, 3_000],   // Blue  (0.150, 0.060)
        ],
        white_point_50000: [15_635, 16_450], // D65 (0.3127, 0.3290)
        min_luminance_10000: 50,             // 0.0050 cd/m²
        max_luminance_10000: 10_000_000,     // 1000.0 cd/m²
        max_cll: 1000,
        max_fall: 400,
    };

    /// SMPTE ST 2086 BT.2020 (D65) mastering display at `0.005..1000` cd/m² with `MaxCLL=1000`, `MaxFALL=400`.
    pub const BT2020_D65_1000_NITS: Self = Self {
        display_primaries_50000: [
            [35_400, 14_600], // Red   (0.708, 0.292)
            [8_500, 39_850],  // Green (0.170, 0.797)
            [6_550, 2_300],   // Blue  (0.131, 0.046)
        ],
        white_point_50000: [15_635, 16_450], // D65 (0.3127, 0.3290)
        min_luminance_10000: 50,             // 0.0050 cd/m²
        max_luminance_10000: 10_000_000,     // 1000.0 cd/m²
        max_cll: 1000,
        max_fall: 400,
    };

    /// Default HDR10 metadata when encoding BT.2020 + SMPTE ST 2084 PQ; `None` for SDR and HLG.
    pub fn default_for_color(color: ColorInfo) -> Option<Self> {
        if color.primaries == Primaries::Bt2020 && color.transfer == Transfer::Pq {
            Some(Self::DISPLAY_P3_D65_1000_NITS)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct EncodeSettings {
    pub backend: EncodeBackend,
    pub codec: EncodeCodec,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Rational,
    pub bit_rate: i64,
    pub color: ColorInfo,
    pub gop_size: Option<i32>,
    pub max_b_frames: Option<i32>,
    /// Disable MP4 `elst` edit lists (with AAC priming compensation and negative CTS offsets).
    pub no_edit_list: bool,
    pub audio: Option<AudioEncodeSettings>,
}

pub struct EncoderSurface {
    frame: *mut ff::AVFrame,
    sw_format: editor_types::PixelFormat,
}

// SAFETY: the AVFrame is owned by this value alone, and CVPixelBuffers may be used from any thread.
unsafe impl Send for EncoderSurface {}
unsafe impl Sync for EncoderSurface {}

impl EncoderSurface {
    pub fn read_planes(&self, width: u32, height: u32) -> Result<[Vec<u8>; 2], Error> {
        let info = editor_types::FrameInfo {
            pts: 0,
            time_base: Rational { num: 1, den: 1 },
            width,
            height,
            format: self.sw_format,
            color: ColorInfo {
                primaries: Primaries::Bt709,
                transfer: Transfer::Bt709,
                matrix: Matrix::Bt709,
                range: Range::Limited,
            },
        };
        // SAFETY: the frame is this surface's own hardware frame, alive while `self` lives.
        unsafe { crate::decode::transfer_planes(self.frame, &info) }
    }
}

// SAFETY: the pool frame's handle, valid while the AVFrame (owned by self) lives: on macOS data[3], its
// CVPixelBufferRef; on Windows a pointer to data[0], the ID3D11Texture2D, followed by data[1], its array slice (the
// layout a decoded D3D11 frame's `raw` has).
unsafe impl editor_types::NativeSurface for EncoderSurface {
    fn raw(&self) -> *mut c_void {
        // SAFETY: `self.frame` is a live hardware surface owned by `self`.
        unsafe { platform::encoder_surface_raw(self.frame) }
    }
}

impl Drop for EncoderSurface {
    fn drop(&mut self) {
        // SAFETY: allocated by av_frame_alloc, freed once.
        unsafe { ff::av_frame_free(&mut self.frame) };
    }
}

#[derive(Clone, Debug)]
pub struct EncodeSummary {
    pub path: PathBuf,
    pub frames: i64,
    pub packets: i64,
    pub audio_samples: i64,
    pub audio_packets: i64,
    pub bytes: u64,
}

struct AudioEncoderState {
    codec: *mut ff::AVCodecContext,
    stream: *mut ff::AVStream,
    swr: *mut ff::SwrContext,
    frame: *mut ff::AVFrame,
    channels: usize,
    frame_samples: usize,
    pending_f32: Vec<f32>,
    pts: i64,
    priming: io::AudioPrimingState,
}

pub struct VideoEncoder {
    output: *mut ff::AVFormatContext,
    codec: *mut ff::AVCodecContext,
    stream: *mut ff::AVStream,
    frames_ctx: *mut ff::AVBufferRef,
    sw_frame: *mut ff::AVFrame,
    packet: *mut ff::AVPacket,
    audio: Option<AudioEncoderState>,
    hdr10: Option<Hdr10Metadata>,
    sw_format: editor_types::PixelFormat,
    sw_pix_fmt: ff::AVPixelFormat::Type,
    encoder_name: String,
    alpha_mode: AlphaMode,
    path: PathBuf,
    final_path: Option<PathBuf>,
    frames: i64,
    packets: i64,
    video_dts_shift: i64,
    audio_samples: i64,
    audio_packets: i64,
    header_written: bool,
    opened: bool,
    complete: bool,
}

// SAFETY: the FFmpeg contexts are owned by this value and used through &mut self.
unsafe impl Send for VideoEncoder {}

#[allow(
    clippy::unnecessary_cast,
    reason = "bindgen types these C enums as u32 with clang on macOS and as i32 with MSVC"
)]
fn color_fields(color: ColorInfo) -> (u32, u32, u32, u32) {
    use ff::{
        AVColorPrimaries as P, AVColorRange as R, AVColorSpace as M,
        AVColorTransferCharacteristic as T,
    };
    let primaries = match color.primaries {
        Primaries::Bt709 => P::AVCOL_PRI_BT709,
        Primaries::Bt2020 => P::AVCOL_PRI_BT2020,
        Primaries::DisplayP3 => P::AVCOL_PRI_SMPTE432,
        _ => P::AVCOL_PRI_UNSPECIFIED,
    };
    let transfer = match color.transfer {
        Transfer::Bt709 => T::AVCOL_TRC_BT709,
        Transfer::Srgb => T::AVCOL_TRC_IEC61966_2_1,
        Transfer::Pq => T::AVCOL_TRC_SMPTE2084,
        Transfer::Hlg => T::AVCOL_TRC_ARIB_STD_B67,
        Transfer::Linear => T::AVCOL_TRC_LINEAR,
        _ => T::AVCOL_TRC_UNSPECIFIED,
    };
    let matrix = match color.matrix {
        Matrix::Bt709 => M::AVCOL_SPC_BT709,
        Matrix::Bt601 => M::AVCOL_SPC_SMPTE170M,
        Matrix::Bt2020Ncl => M::AVCOL_SPC_BT2020_NCL,
        _ => M::AVCOL_SPC_UNSPECIFIED,
    };
    let range = match color.range {
        Range::Limited => R::AVCOL_RANGE_MPEG,
        Range::Full => R::AVCOL_RANGE_JPEG,
        Range::Unspecified => R::AVCOL_RANGE_UNSPECIFIED,
    };
    (
        primaries as u32,
        transfer as u32,
        matrix as u32,
        range as u32,
    )
}

fn fill_mastering_display(dst: &mut ff::AVMasteringDisplayMetadata, meta: Hdr10Metadata) {
    for (i, [x, y]) in meta.display_primaries_50000.into_iter().enumerate() {
        dst.display_primaries[i][0] = ff::AVRational {
            num: i32::from(x),
            den: 50_000,
        };
        dst.display_primaries[i][1] = ff::AVRational {
            num: i32::from(y),
            den: 50_000,
        };
    }
    dst.white_point[0] = ff::AVRational {
        num: i32::from(meta.white_point_50000[0]),
        den: 50_000,
    };
    dst.white_point[1] = ff::AVRational {
        num: i32::from(meta.white_point_50000[1]),
        den: 50_000,
    };
    dst.min_luminance = ff::AVRational {
        num: meta.min_luminance_10000 as i32,
        den: 10_000,
    };
    dst.max_luminance = ff::AVRational {
        num: meta.max_luminance_10000 as i32,
        den: 10_000,
    };
    dst.has_primaries = 1;
    dst.has_luminance = 1;
}

unsafe fn attach_hdr10_coded_side_data(
    sd: *mut *mut ff::AVPacketSideData,
    nb_sd: *mut std::ffi::c_int,
    meta: Hdr10Metadata,
) -> Result<(), Error> {
    unsafe {
        if ff::av_packet_side_data_get(
            *sd,
            *nb_sd,
            ff::AVPacketSideDataType::AV_PKT_DATA_MASTERING_DISPLAY_METADATA,
        )
        .is_null()
        {
            let mut size = 0usize;
            let mdm = ff::av_mastering_display_metadata_alloc_size(&mut size);
            if mdm.is_null() {
                return Err(plain(
                    "av_mastering_display_metadata_alloc_size",
                    "out of memory",
                ));
            }
            fill_mastering_display(&mut *mdm, meta);
            let added = ff::av_packet_side_data_add(
                sd,
                nb_sd,
                ff::AVPacketSideDataType::AV_PKT_DATA_MASTERING_DISPLAY_METADATA,
                mdm.cast(),
                size,
                0,
            );
            if added.is_null() {
                ff::av_free(mdm.cast());
                return Err(plain(
                    "av_packet_side_data_add(mastering_display)",
                    "out of memory",
                ));
            }
        }
        if (meta.max_cll > 0 || meta.max_fall > 0)
            && ff::av_packet_side_data_get(
                *sd,
                *nb_sd,
                ff::AVPacketSideDataType::AV_PKT_DATA_CONTENT_LIGHT_LEVEL,
            )
            .is_null()
        {
            let mut size = 0usize;
            let cll = ff::av_content_light_metadata_alloc(&mut size);
            if cll.is_null() {
                return Err(plain("av_content_light_metadata_alloc", "out of memory"));
            }
            (*cll).MaxCLL = meta.max_cll;
            (*cll).MaxFALL = meta.max_fall;
            let added = ff::av_packet_side_data_add(
                sd,
                nb_sd,
                ff::AVPacketSideDataType::AV_PKT_DATA_CONTENT_LIGHT_LEVEL,
                cll.cast(),
                size,
                0,
            );
            if added.is_null() {
                ff::av_free(cll.cast());
                return Err(plain(
                    "av_packet_side_data_add(content_light_level)",
                    "out of memory",
                ));
            }
        }
        Ok(())
    }
}

unsafe fn attach_hdr10_frame_side_data(
    frame: *mut ff::AVFrame,
    meta: Hdr10Metadata,
) -> Result<(), Error> {
    unsafe {
        let mdm = ff::av_mastering_display_metadata_create_side_data(frame);
        if mdm.is_null() {
            return Err(plain(
                "av_mastering_display_metadata_create_side_data",
                "out of memory",
            ));
        }
        fill_mastering_display(&mut *mdm, meta);
        if meta.max_cll > 0 || meta.max_fall > 0 {
            let cll = ff::av_content_light_metadata_create_side_data(frame);
            if cll.is_null() {
                return Err(plain(
                    "av_content_light_metadata_create_side_data",
                    "out of memory",
                ));
            }
            (*cll).MaxCLL = meta.max_cll;
            (*cll).MaxFALL = meta.max_fall;
        }
        Ok(())
    }
}

/// Checks whether the vendored FFmpeg build exposes a named encoder.
pub fn has_encoder(name: &str) -> bool {
    if crate::decode::checked_build().is_err() {
        return false;
    }
    let Ok(c_name) = CString::new(name) else {
        return false;
    };
    // SAFETY: static lookup of a NUL-terminated codec name in FFmpeg's registry.
    unsafe { !ff::avcodec_find_encoder_by_name(c_name.as_ptr()).is_null() }
}

use io::{format_name_for, set_priv_opt};

impl VideoEncoder {
    pub fn create(path: &Path, settings: &EncodeSettings) -> Result<Self, Error> {
        let default_alpha = if settings.codec.supports_alpha() {
            AlphaMode::Straight
        } else {
            AlphaMode::None
        };
        Self::create_with_alpha_and_hdr(
            path,
            settings,
            Hdr10Metadata::default_for_color(settings.color),
            default_alpha,
        )
    }

    pub fn create_with_hdr_metadata(
        path: &Path,
        settings: &EncodeSettings,
        hdr10: Option<Hdr10Metadata>,
    ) -> Result<Self, Error> {
        let default_alpha = if settings.codec.supports_alpha() {
            AlphaMode::Straight
        } else {
            AlphaMode::None
        };
        Self::create_with_alpha_and_hdr(path, settings, hdr10, default_alpha)
    }

    pub fn create_transactional(
        final_path: &Path,
        settings: &EncodeSettings,
        hdr10: Option<Hdr10Metadata>,
        alpha_mode: AlphaMode,
        overwrite: bool,
    ) -> Result<Self, Error> {
        let tmp_path = io::prepare_transactional_temp_path(final_path, overwrite)?;
        let mut enc = Self::create_with_alpha_and_hdr(&tmp_path, settings, hdr10, alpha_mode)?;
        enc.final_path = Some(final_path.to_path_buf());
        Ok(enc)
    }

    pub fn create_with_alpha_and_hdr(
        path: &Path,
        settings: &EncodeSettings,
        hdr10: Option<Hdr10Metadata>,
        alpha_mode: AlphaMode,
    ) -> Result<Self, Error> {
        if path.exists() {
            return Err(plain(
                "create",
                format!(
                    "a file already exists at {}: the encoder does not overwrite",
                    path.display()
                ),
            ));
        }
        crate::decode::checked_build()?;
        if platform::should_retry_with_software(settings) {
            match Self::create_inner(path, settings, hdr10, alpha_mode) {
                Ok(enc) => return Ok(enc),
                Err(_) => {
                    let mut sw_settings = settings.clone();
                    sw_settings.backend = EncodeBackend::Software;
                    return Self::create_inner(path, &sw_settings, hdr10, alpha_mode);
                }
            }
        }
        Self::create_inner(path, settings, hdr10, alpha_mode)
    }

    fn create_inner(
        path: &Path,
        settings: &EncodeSettings,
        hdr10: Option<Hdr10Metadata>,
        alpha_mode: AlphaMode,
    ) -> Result<Self, Error> {
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| plain("create", "path has a NUL"))?;
        let sw_format = settings.codec.pixel_format();
        let is_prores = matches!(
            settings.codec,
            EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq | EncodeCodec::ProRes4444
        );
        let is_dnxhr = matches!(
            settings.codec,
            EncodeCodec::DnxHrHq | EncodeCodec::DnxHrHqx | EncodeCodec::DnxHr444
        );
        let mut enc = VideoEncoder {
            output: ptr::null_mut(),
            codec: ptr::null_mut(),
            stream: ptr::null_mut(),
            frames_ctx: ptr::null_mut(),
            sw_frame: ptr::null_mut(),
            packet: ptr::null_mut(),
            audio: None,
            hdr10,
            sw_format,
            sw_pix_fmt: ff::AVPixelFormat::AV_PIX_FMT_NONE,
            encoder_name: String::new(),
            alpha_mode,
            path: path.to_path_buf(),
            final_path: None,
            frames: 0,
            packets: 0,
            video_dts_shift: 0,
            audio_samples: 0,
            audio_packets: 0,
            header_written: false,
            opened: false,
            complete: false,
        };
        let (primaries, transfer, matrix, range) = color_fields(settings.color);
        // SAFETY: the standard FFmpeg encode set-up; every pointer is checked and Drop frees what was made.
        unsafe {
            let fmt_name = format_name_for(settings.codec, path)
                .map(|c| c.as_ptr())
                .unwrap_or(ptr::null());
            let r = ff::avformat_alloc_output_context2(
                &mut enc.output,
                ptr::null(),
                fmt_name,
                c_path.as_ptr(),
            );
            if r < 0 || enc.output.is_null() {
                return Err(err("avformat_alloc_output_context2", r));
            }
            let (encoder_name, hw_format, ff_sw_pix) = match platform::select_hw_encoder(
                &settings.backend,
                settings.codec,
            )? {
                Some(hw) => hw,
                None => match settings.codec {
                    EncodeCodec::ProRes4444 => (
                        "prores_ks",
                        None,
                        ff::AVPixelFormat::AV_PIX_FMT_YUVA444P10LE,
                    ),
                    EncodeCodec::WebmVp9Alpha => {
                        ("libvpx-vp9", None, ff::AVPixelFormat::AV_PIX_FMT_YUVA420P)
                    }
                    EncodeCodec::DnxHrHq => ("dnxhd", None, ff::AVPixelFormat::AV_PIX_FMT_YUV422P),
                    EncodeCodec::DnxHrHqx => {
                        ("dnxhd", None, ff::AVPixelFormat::AV_PIX_FMT_YUV422P10LE)
                    }
                    EncodeCodec::DnxHr444 => {
                        ("dnxhd", None, ff::AVPixelFormat::AV_PIX_FMT_YUV444P10LE)
                    }
                    EncodeCodec::Av1 => ("libsvtav1", None, ff::AVPixelFormat::AV_PIX_FMT_YUV420P),
                    EncodeCodec::HevcMain10
                    | EncodeCodec::H264Nv12
                    | EncodeCodec::ProRes422
                    | EncodeCodec::ProRes422Hq => {
                        return Err(plain(
                            "create",
                            "software backend is only used for ProRes 4444, WebM VP9 alpha, DNxHR, and AV1",
                        ));
                    }
                },
            };
            enc.encoder_name = encoder_name.to_string();
            enc.sw_pix_fmt = ff_sw_pix;
            let name = CString::new(encoder_name)
                .map_err(|_| plain("create", "encoder name contains NUL"))?;
            let codec = ff::avcodec_find_encoder_by_name(name.as_ptr());
            if codec.is_null() {
                return Err(plain(
                    "avcodec_find_encoder_by_name",
                    format!("{encoder_name} is not in this FFmpeg"),
                ));
            }
            enc.stream = ff::avformat_new_stream(enc.output, ptr::null());
            enc.codec = ff::avcodec_alloc_context3(codec);
            if enc.stream.is_null() || enc.codec.is_null() {
                return Err(plain("avcodec_alloc_context3", "out of memory"));
            }
            let c = enc.codec;
            (*c).width = settings.width as i32;
            (*c).height = settings.height as i32;
            if let Some(hw_pix) = hw_format {
                let mut device = platform::create_hw_device_ctx(&settings.backend)?;
                enc.frames_ctx = ff::av_hwframe_ctx_alloc(device);
                ff::av_buffer_unref(&mut device);
                if enc.frames_ctx.is_null() {
                    return Err(plain("av_hwframe_ctx_alloc", "out of memory"));
                }
                let frames = (*enc.frames_ctx).data as *mut ff::AVHWFramesContext;
                // on Windows, with no initial pool size, FFmpeg makes a texture of its own per frame as frames are asked for
                // (no fixed array to run dry, W5)
                (*frames).format = hw_pix;
                (*frames).sw_format = ff_sw_pix;
                (*frames).width = settings.width as i32;
                (*frames).height = settings.height as i32;
                let r = ff::av_hwframe_ctx_init(enc.frames_ctx);
                if r < 0 {
                    return Err(err("av_hwframe_ctx_init", r));
                }
                (*c).pix_fmt = hw_pix;
                (*c).sw_pix_fmt = ff_sw_pix;
                (*c).hw_frames_ctx = ff::av_buffer_ref(enc.frames_ctx);
            } else {
                (*c).pix_fmt = ff_sw_pix;
                (*c).sw_pix_fmt = ff_sw_pix;
            }
            (*c).time_base = ff::AVRational {
                num: settings.frame_rate.den as i32,
                den: settings.frame_rate.num as i32,
            };
            (*c).framerate = ff::AVRational {
                num: settings.frame_rate.num as i32,
                den: settings.frame_rate.den as i32,
            };
            (*c).bit_rate = if is_prores || is_dnxhr {
                0
            } else {
                settings.bit_rate
            };
            if let Some(gop) = settings.gop_size {
                (*c).gop_size = gop;
            }
            if let Some(b_frames) = settings.max_b_frames {
                (*c).max_b_frames = b_frames;
            }
            match settings.codec {
                EncodeCodec::HevcMain10 => {
                    (*c).profile = ff::AV_PROFILE_HEVC_MAIN_10 as i32;
                    (*c).codec_tag = u32::from_le_bytes(*b"hvc1");
                }
                EncodeCodec::H264Nv12 => {
                    (*c).profile = ff::AV_PROFILE_H264_HIGH as i32;
                    (*c).codec_tag = u32::from_le_bytes(*b"avc1");
                }
                EncodeCodec::ProRes422 => {
                    (*c).profile = ff::AV_PROFILE_PRORES_STANDARD as i32;
                    (*c).codec_tag = u32::from_le_bytes(*b"apcn");
                    set_priv_opt(c, c"profile", c"standard");
                }
                EncodeCodec::ProRes422Hq => {
                    (*c).profile = ff::AV_PROFILE_PRORES_HQ as i32;
                    (*c).codec_tag = u32::from_le_bytes(*b"apch");
                    set_priv_opt(c, c"profile", c"hq");
                }
                EncodeCodec::ProRes4444 => {
                    (*c).profile = ff::AV_PROFILE_PRORES_4444 as i32;
                    (*c).codec_tag = u32::from_le_bytes(*b"ap4h");
                    set_priv_opt(c, c"profile", c"4444");
                    if encoder_name == "prores_ks" {
                        let bits = if alpha_mode.preserves_alpha() {
                            c"16"
                        } else {
                            c"0"
                        };
                        set_priv_opt(c, c"alpha_bits", bits);
                        set_priv_opt(c, c"vendor", c"apl0");
                    } else if alpha_mode.preserves_alpha() {
                        set_priv_opt(c, c"alpha_bits", c"16");
                    }
                }
                EncodeCodec::WebmVp9Alpha => {
                    set_priv_opt(c, c"deadline", c"good");
                    set_priv_opt(c, c"cpu-used", c"4");
                    set_priv_opt(c, c"row-mt", c"1");
                    // Keep alpha side-data aligned with every output frame without alt-ref lag.
                    set_priv_opt(c, c"auto-alt-ref", c"0");
                    if settings.bit_rate <= 0 {
                        set_priv_opt(c, c"crf", c"24");
                    }
                    ff::av_dict_set(
                        &mut (*enc.stream).metadata,
                        c"alpha_mode".as_ptr(),
                        c"1".as_ptr(),
                        0,
                    );
                }
                EncodeCodec::DnxHrHq => {
                    (*c).profile = ff::AV_PROFILE_DNXHR_HQ as i32;
                    set_priv_opt(c, c"profile", c"dnxhr_hq");
                }
                EncodeCodec::DnxHrHqx => {
                    (*c).profile = ff::AV_PROFILE_DNXHR_HQX as i32;
                    set_priv_opt(c, c"profile", c"dnxhr_hqx");
                }
                EncodeCodec::DnxHr444 => {
                    (*c).profile = ff::AV_PROFILE_DNXHR_444 as i32;
                    set_priv_opt(c, c"profile", c"dnxhr_444");
                }
                EncodeCodec::Av1 => {
                    if encoder_name == "libsvtav1" {
                        set_priv_opt(c, c"preset", c"8");
                        set_priv_opt(c, c"svtav1-params", c"lp=4");
                    }
                }
            }
            (*c).color_primaries = primaries as _;
            (*c).color_trc = transfer as _;
            (*c).colorspace = matrix as _;
            (*c).color_range = range as _;
            if let Some(meta) = hdr10 {
                attach_hdr10_coded_side_data(
                    &mut (*c).coded_side_data,
                    &mut (*c).nb_coded_side_data,
                    meta,
                )?;
            }
            if (*(*enc.output).oformat).flags & ff::AVFMT_GLOBALHEADER as i32 != 0 {
                (*c).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
            }
            if settings.codec == EncodeCodec::H264Nv12 {
                (*c).level = io::h264_level(
                    settings.width,
                    settings.height,
                    settings.frame_rate,
                    settings.bit_rate,
                );
            }
            let platform_setup = platform::configure_codec_context(c, settings, encoder_name);
            let r = ff::avcodec_open2(c, codec, ptr::null_mut());
            if r < 0 {
                return Err(err("avcodec_open2", r));
            }
            enc.video_dts_shift =
                platform::post_open_video_dts_shift(c, settings, encoder_name, platform_setup);
            let r = ff::avcodec_parameters_from_context((*enc.stream).codecpar, c);
            if r < 0 {
                return Err(err("avcodec_parameters_from_context", r));
            }
            if let Some(meta) = hdr10 {
                attach_hdr10_coded_side_data(
                    &mut (*(*enc.stream).codecpar).coded_side_data,
                    &mut (*(*enc.stream).codecpar).nb_coded_side_data,
                    meta,
                )?;
            }
            (*enc.stream).time_base = (*c).time_base;
            (*enc.stream).avg_frame_rate = (*c).framerate;

            if let Some(ref audio) = settings.audio {
                let no_elst = io::applies_no_edit_list(settings.codec, path, settings.no_edit_list);
                enc.audio = Some(unsafe_open_audio_stream(enc.output, audio, no_elst)?);
            }

            let r = ff::avio_open(
                &mut (*enc.output).pb,
                c_path.as_ptr(),
                ff::AVIO_FLAG_WRITE as i32,
            );
            if r < 0 {
                return Err(err("avio_open", r));
            }
            enc.opened = true;
            let mut mux_opts: *mut ff::AVDictionary = ptr::null_mut();
            io::apply_mux_options(settings, path, &mut mux_opts);
            let r = ff::avformat_write_header(enc.output, &mut mux_opts);
            ff::av_dict_free(&mut mux_opts);
            if r < 0 {
                return Err(err("avformat_write_header", r));
            }
            enc.header_written = true;
            enc.packet = ff::av_packet_alloc();
            if enc.packet.is_null() {
                return Err(plain("av_packet_alloc", "out of memory"));
            }
            if hw_format.is_none() {
                enc.sw_frame = ff::av_frame_alloc();
                if enc.sw_frame.is_null() {
                    return Err(plain("av_frame_alloc(sw)", "out of memory"));
                }
                (*enc.sw_frame).format = ff_sw_pix;
                (*enc.sw_frame).width = settings.width as i32;
                (*enc.sw_frame).height = settings.height as i32;
                let r = ff::av_frame_get_buffer(enc.sw_frame, 32);
                if r < 0 {
                    return Err(err("av_frame_get_buffer(sw)", r));
                }
            }
        }
        Ok(enc)
    }

    pub fn uses_hardware_surfaces(&self) -> bool {
        !self.frames_ctx.is_null()
    }

    pub fn encoder_name(&self) -> &str {
        &self.encoder_name
    }

    pub fn alpha_mode(&self) -> AlphaMode {
        self.alpha_mode
    }

    pub fn surface(&mut self) -> Result<EncoderSurface, Error> {
        if self.frames_ctx.is_null() {
            return Err(plain(
                "surface",
                "software encoder does not allocate hardware surfaces; use send_rgba_f32",
            ));
        }
        // SAFETY: a fresh frame filled by the frames context this encoder owns.
        unsafe {
            let frame = ff::av_frame_alloc();
            if frame.is_null() {
                return Err(plain("av_frame_alloc", "out of memory"));
            }
            let r = ff::av_hwframe_get_buffer(self.frames_ctx, frame, 0);
            if r < 0 {
                let mut f = frame;
                ff::av_frame_free(&mut f);
                return Err(err("av_hwframe_get_buffer", r));
            }
            Ok(EncoderSurface {
                frame,
                sw_format: self.sw_format,
            })
        }
    }

    /// Encodes one straight-alpha float RGBA frame (`width * height * 4` floats in `[0.0, 1.0]`) through a
    /// software or alpha-capable encoder without background matting.
    pub fn send_rgba_f32(
        &mut self,
        rgba: &[f32],
        width: u32,
        height: u32,
        index: i64,
        alpha_mode: AlphaMode,
    ) -> Result<(), Error> {
        if self.sw_frame.is_null() {
            return Err(plain(
                "send_rgba_f32",
                "hardware surface encoder requires surface()/send()",
            ));
        }
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| plain("send_rgba_f32", "frame dimensions overflow"))?;
        if rgba.len() < expected {
            return Err(plain(
                "send_rgba_f32",
                format!("expected at least {expected} floats, got {}", rgba.len()),
            ));
        }
        // SAFETY: `self.sw_frame` is owned by `self` and allocated for `self.sw_pix_fmt` at `width x height`.
        unsafe {
            let f = self.sw_frame;
            if (*f).width != width as i32 || (*f).height != height as i32 {
                return Err(plain(
                    "send_rgba_f32",
                    format!(
                        "frame size {}x{} does not match encoder {}x{}",
                        width,
                        height,
                        (*f).width,
                        (*f).height
                    ),
                ));
            }
            let r = ff::av_frame_make_writable(f);
            if r < 0 {
                return Err(err("av_frame_make_writable(sw)", r));
            }
            pack_rgba_f32_into_frame(
                f,
                self.sw_pix_fmt,
                rgba,
                width as usize,
                height as usize,
                alpha_mode,
            )?;
            (*f).pts = index;
            (*f).color_primaries = (*self.codec).color_primaries;
            (*f).color_trc = (*self.codec).color_trc;
            (*f).colorspace = (*self.codec).colorspace;
            (*f).color_range = (*self.codec).color_range;
            let r = ff::avcodec_send_frame(self.codec, f);
            if r < 0 {
                return Err(err("avcodec_send_frame(sw)", r));
            }
        }
        self.frames += 1;
        self.drain()
    }

    pub fn send(&mut self, surface: EncoderSurface, index: i64) -> Result<(), Error> {
        // SAFETY: the frame came from this encoder's pool; send copies its reference.
        unsafe {
            let f = surface.frame;
            (*f).pts = index;
            (*f).color_primaries = (*self.codec).color_primaries;
            (*f).color_trc = (*self.codec).color_trc;
            (*f).colorspace = (*self.codec).colorspace;
            (*f).color_range = (*self.codec).color_range;
            if let Some(meta) = self.hdr10 {
                attach_hdr10_frame_side_data(f, meta)?;
            }
            platform::prepare_hw_frame(self.codec, f)?;
            let r = ff::avcodec_send_frame(self.codec, f);
            if r < 0 {
                return Err(err("avcodec_send_frame", r));
            }
        }
        self.frames += 1;
        drop(surface);
        self.drain()
    }

    fn drain(&mut self) -> Result<(), Error> {
        let mut count = 0i64;
        // SAFETY: receive/write loop on contexts this value owns.
        unsafe {
            io::drain_stream(
                self.output,
                self.codec,
                self.stream,
                self.packet,
                &mut count,
                0,
                self.video_dts_shift,
            )?
        };
        self.packets += count;
        Ok(())
    }

    pub fn send_audio(&mut self, interleaved_f32: &[f32]) -> Result<(), Error> {
        if interleaved_f32.is_empty() {
            return Ok(());
        }
        let Some(ref mut audio) = self.audio else {
            return Err(plain("send_audio", "encoder has no audio stream"));
        };
        if !interleaved_f32.len().is_multiple_of(audio.channels) {
            return Err(plain(
                "send_audio",
                format!(
                    "interleaved buffer length {} is not divisible by {} channels",
                    interleaved_f32.len(),
                    audio.channels
                ),
            ));
        }
        let trimmed = audio.priming.trim_input(interleaved_f32, audio.channels);
        audio.pending_f32.extend_from_slice(trimmed);
        let chunk_floats = audio.frame_samples * audio.channels;
        let mut packets = 0i64;
        while audio.pending_f32.len() >= chunk_floats {
            let n = audio.frame_samples;
            // SAFETY: `audio` contexts and `self.output` are valid while `self` lives.
            unsafe {
                encode_audio_chunk(
                    self.output,
                    self.packet,
                    audio,
                    n,
                    &mut self.audio_samples,
                    &mut packets,
                )?;
            }
        }
        self.audio_packets += packets;
        Ok(())
    }

    pub fn finish(mut self) -> Result<EncodeSummary, Error> {
        // SAFETY: the flush frame, then the trailer, on contexts this value owns.
        unsafe {
            let r = ff::avcodec_send_frame(self.codec, ptr::null());
            if r < 0 && r != ff::AVERROR_EOF {
                return Err(err("avcodec_send_frame(flush)", r));
            }
        }
        self.drain()?;

        if let Some(mut audio) = self.audio.take() {
            audio
                .priming
                .append_trailing_pad(&mut audio.pending_f32, audio.channels);
            let mut packets = 0i64;
            let res = (|| -> Result<(), Error> {
                let chunk_floats = audio.frame_samples * audio.channels;
                while audio.pending_f32.len() >= chunk_floats {
                    let n = audio.frame_samples;
                    unsafe {
                        encode_audio_chunk(
                            self.output,
                            self.packet,
                            &mut audio,
                            n,
                            &mut self.audio_samples,
                            &mut packets,
                        )?;
                    }
                }
                let rem_frames = audio.pending_f32.len() / audio.channels;
                if rem_frames > 0 {
                    // SAFETY: remaining buffered samples fit within `audio.frame_samples`.
                    unsafe {
                        encode_audio_chunk(
                            self.output,
                            self.packet,
                            &mut audio,
                            rem_frames,
                            &mut self.audio_samples,
                            &mut packets,
                        )?;
                    }
                }
                // SAFETY: flushing the audio encoder and draining remaining packets.
                unsafe {
                    let r = ff::avcodec_send_frame(audio.codec, ptr::null());
                    if r < 0 && r != ff::AVERROR_EOF {
                        return Err(err("avcodec_send_frame(audio flush)", r));
                    }
                    let shift = audio.priming.pts_shift();
                    io::drain_stream(
                        self.output,
                        audio.codec,
                        audio.stream,
                        self.packet,
                        &mut packets,
                        shift,
                        shift,
                    )?;
                }
                Ok(())
            })();
            unsafe { free_audio_state(&mut audio) };
            self.audio_packets += packets;
            res?;
        }

        // SAFETY: header written in create; pb opened there.
        unsafe {
            let r = ff::av_write_trailer(self.output);
            if r < 0 {
                return Err(err("av_write_trailer", r));
            }
            ff::avio_closep(&mut (*self.output).pb);
        }
        self.header_written = false;
        self.complete = true;
        let out_path = if let Some(final_path) = self.final_path.take() {
            io::replace_file_atomically(&self.path, &final_path)?;
            final_path
        } else {
            self.path.clone()
        };
        let bytes = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
        Ok(EncodeSummary {
            path: out_path,
            frames: self.frames,
            packets: self.packets,
            audio_samples: self.audio_samples,
            audio_packets: self.audio_packets,
            bytes,
        })
    }

    pub fn cancel(self) {
        drop(self);
    }
}

unsafe fn unsafe_open_audio_stream(
    output: *mut ff::AVFormatContext,
    audio: &AudioEncodeSettings,
    no_edit_list: bool,
) -> Result<AudioEncoderState, Error> {
    if audio.sample_rate == 0 || audio.channels == 0 {
        return Err(plain(
            "create",
            "audio sample_rate and channels must be > 0",
        ));
    }
    let (enc_name, target_fmt, bit_rate) = match audio.codec {
        AudioEncodeCodec::Aac => (
            "aac",
            ff::AVSampleFormat::AV_SAMPLE_FMT_FLTP,
            audio.bit_rate.max(64_000),
        ),
        AudioEncodeCodec::PcmS16Le => ("pcm_s16le", ff::AVSampleFormat::AV_SAMPLE_FMT_S16, 0),
        AudioEncodeCodec::PcmS24Le => ("pcm_s24le", ff::AVSampleFormat::AV_SAMPLE_FMT_S32, 0),
        AudioEncodeCodec::Opus => (
            "libopus",
            ff::AVSampleFormat::AV_SAMPLE_FMT_FLT,
            audio.bit_rate.max(32_000),
        ),
    };
    let c_name =
        CString::new(enc_name).map_err(|_| plain("create", "audio encoder name contains NUL"))?;
    unsafe {
        let a_codec = ff::avcodec_find_encoder_by_name(c_name.as_ptr());
        if a_codec.is_null() {
            return Err(plain(
                "avcodec_find_encoder_by_name",
                format!("{enc_name} is not in this FFmpeg"),
            ));
        }
        let stream = ff::avformat_new_stream(output, ptr::null());
        let mut codec = ff::avcodec_alloc_context3(a_codec);
        if stream.is_null() || codec.is_null() {
            if !codec.is_null() {
                ff::avcodec_free_context(&mut codec);
            }
            return Err(plain("avcodec_alloc_context3(audio)", "out of memory"));
        }
        (*codec).sample_fmt = target_fmt;
        (*codec).sample_rate = audio.sample_rate as i32;
        ff::av_channel_layout_default(&mut (*codec).ch_layout, audio.channels as i32);
        (*codec).bit_rate = bit_rate;
        (*codec).time_base = ff::AVRational {
            num: 1,
            den: audio.sample_rate as i32,
        };
        if (*(*output).oformat).flags & ff::AVFMT_GLOBALHEADER as i32 != 0 {
            (*codec).flags |= ff::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        }
        let r = ff::avcodec_open2(codec, a_codec, ptr::null_mut());
        if r < 0 {
            ff::avcodec_free_context(&mut codec);
            return Err(err("avcodec_open2(audio)", r));
        }
        let r = ff::avcodec_parameters_from_context((*stream).codecpar, codec);
        if r < 0 {
            ff::avcodec_free_context(&mut codec);
            return Err(err("avcodec_parameters_from_context(audio)", r));
        }
        (*stream).time_base = (*codec).time_base;

        let mut swr: *mut ff::SwrContext = ptr::null_mut();
        let r = ff::swr_alloc_set_opts2(
            &mut swr,
            &(*codec).ch_layout,
            (*codec).sample_fmt,
            (*codec).sample_rate,
            &(*codec).ch_layout,
            ff::AVSampleFormat::AV_SAMPLE_FMT_FLT,
            (*codec).sample_rate,
            0,
            ptr::null_mut(),
        );
        if r < 0 || swr.is_null() {
            if !swr.is_null() {
                ff::swr_free(&mut swr);
            }
            ff::avcodec_free_context(&mut codec);
            return Err(err("swr_alloc_set_opts2(audio)", r));
        }
        let r = ff::swr_init(swr);
        if r < 0 {
            ff::swr_free(&mut swr);
            ff::avcodec_free_context(&mut codec);
            return Err(err("swr_init(audio)", r));
        }

        let frame_samples = if (*codec).frame_size > 0 {
            (*codec).frame_size as usize
        } else {
            1024
        };
        let mut frame = ff::av_frame_alloc();
        if frame.is_null() {
            ff::swr_free(&mut swr);
            ff::avcodec_free_context(&mut codec);
            return Err(plain("av_frame_alloc(audio)", "out of memory"));
        }
        (*frame).format = (*codec).sample_fmt;
        (*frame).sample_rate = (*codec).sample_rate;
        (*frame).nb_samples = frame_samples as i32;
        ff::av_channel_layout_copy(&mut (*frame).ch_layout, &(*codec).ch_layout);
        let r = ff::av_frame_get_buffer(frame, 0);
        if r < 0 {
            ff::av_frame_free(&mut frame);
            ff::swr_free(&mut swr);
            ff::avcodec_free_context(&mut codec);
            return Err(err("av_frame_get_buffer(audio)", r));
        }
        let priming =
            io::AudioPrimingState::new(no_edit_list, audio.codec, (*codec).initial_padding);
        Ok(AudioEncoderState {
            codec,
            stream,
            swr,
            frame,
            channels: audio.channels as usize,
            frame_samples,
            pending_f32: Vec::with_capacity(frame_samples * audio.channels as usize * 2),
            pts: 0,
            priming,
        })
    }
}

unsafe fn encode_audio_chunk(
    output: *mut ff::AVFormatContext,
    packet: *mut ff::AVPacket,
    audio: &mut AudioEncoderState,
    nb_samples: usize,
    total_samples: &mut i64,
    packets: &mut i64,
) -> Result<(), Error> {
    unsafe {
        let r = ff::av_frame_make_writable(audio.frame);
        if r < 0 {
            return Err(err("av_frame_make_writable(audio)", r));
        }
        (*audio.frame).nb_samples = nb_samples as i32;
        let in_ptr = audio.pending_f32.as_ptr() as *const u8;
        let converted = ff::swr_convert(
            audio.swr,
            (*audio.frame).extended_data,
            nb_samples as i32,
            &in_ptr,
            nb_samples as i32,
        );
        if converted < 0 {
            return Err(err("swr_convert(audio)", converted));
        }
        (*audio.frame).pts = audio.pts;
        audio.pts += nb_samples as i64;
        *total_samples += nb_samples as i64;
        let r = ff::avcodec_send_frame(audio.codec, audio.frame);
        if r < 0 {
            return Err(err("avcodec_send_frame(audio)", r));
        }
        let shift = audio.priming.pts_shift();
        io::drain_stream(
            output,
            audio.codec,
            audio.stream,
            packet,
            packets,
            shift,
            shift,
        )?;
        audio.pending_f32.drain(..nb_samples * audio.channels);
        Ok(())
    }
}

unsafe fn free_audio_state(audio: &mut AudioEncoderState) {
    unsafe {
        ff::av_frame_free(&mut audio.frame);
        ff::swr_free(&mut audio.swr);
        ff::avcodec_free_context(&mut audio.codec);
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        // SAFETY: each free accepts null and nulls its pointer; the file is closed if still open.
        unsafe {
            if let Some(mut audio) = self.audio.take() {
                free_audio_state(&mut audio);
            }
            if !self.output.is_null() && !(*self.output).pb.is_null() {
                ff::avio_closep(&mut (*self.output).pb);
            }
            ff::av_packet_free(&mut self.packet);
            ff::av_frame_free(&mut self.sw_frame);
            ff::avcodec_free_context(&mut self.codec);
            ff::av_buffer_unref(&mut self.frames_ctx);
            if !self.output.is_null() {
                ff::avformat_free_context(self.output);
                self.output = ptr::null_mut();
            }
        }
        if self.opened && !self.complete {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[inline]
fn rgba_at(rgba: &[f32], width: usize, x: usize, y: usize, alpha_mode: AlphaMode) -> [f32; 4] {
    let idx = (y * width + x) * 4;
    let r = rgba[idx].clamp(0.0, 1.0);
    let g = rgba[idx + 1].clamp(0.0, 1.0);
    let b = rgba[idx + 2].clamp(0.0, 1.0);
    let a = rgba[idx + 3].clamp(0.0, 1.0);
    match alpha_mode {
        AlphaMode::None => [r, g, b, 1.0],
        AlphaMode::Straight => [r, g, b, a],
        AlphaMode::Premultiplied => [r * a, g * a, b * a, a],
    }
}

#[inline]
fn rgb_to_ycbcr_bt709(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    const KR: f32 = 0.2126;
    const KG: f32 = 0.7152;
    const KB: f32 = 0.0722;
    let y = KR * r + KG * g + KB * b;
    let cb = (b - y) / (2.0 * (1.0 - KB));
    let cr = (r - y) / (2.0 * (1.0 - KR));
    (y, cb, cr)
}

#[inline]
fn ycbcr_bt709_to_rgb(y: f32, cb: f32, cr: f32) -> [f32; 3] {
    const KR: f32 = 0.2126;
    const KG: f32 = 0.7152;
    const KB: f32 = 0.0722;
    let r = y + 2.0 * (1.0 - KR) * cr;
    let b = y + 2.0 * (1.0 - KB) * cb;
    let g = (y - KR * r - KB * b) / KG;
    [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
}

#[inline]
fn ycbcr_bt601_to_rgb(y: f32, cb: f32, cr: f32) -> [f32; 3] {
    const KR: f32 = 0.299;
    const KG: f32 = 0.587;
    const KB: f32 = 0.114;
    let r = y + 2.0 * (1.0 - KR) * cr;
    let b = y + 2.0 * (1.0 - KB) * cb;
    let g = (y - KR * r - KB * b) / KG;
    [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
}

#[inline]
fn y8_limited(y: f32) -> u8 {
    (16.0 + 219.0 * y).round().clamp(16.0, 235.0) as u8
}

#[inline]
fn c8_limited(c: f32) -> u8 {
    (128.0 + 224.0 * c).round().clamp(16.0, 240.0) as u8
}

#[inline]
fn y10_limited(y: f32) -> u16 {
    (64.0 + 876.0 * y).round().clamp(64.0, 940.0) as u16
}

#[inline]
fn c10_limited(c: f32) -> u16 {
    (512.0 + 896.0 * c).round().clamp(64.0, 960.0) as u16
}

/// Packs straight-alpha float RGBA into an allocated software `AVFrame` with BT.709 limited-range YCbCr.
/// For subsampled alpha formats (`YUVA420P`), chroma averaging weights samples by alpha so transparent pixels
/// never bleed black chroma into semi-transparent edges.
unsafe fn pack_rgba_f32_into_frame(
    frame: *mut ff::AVFrame,
    pix_fmt: ff::AVPixelFormat::Type,
    rgba: &[f32],
    width: usize,
    height: usize,
    alpha_mode: AlphaMode,
) -> Result<(), Error> {
    use ff::AVPixelFormat as F;
    // SAFETY: caller verified `frame` has allocated planes matching `pix_fmt` and `width x height`.
    unsafe {
        match pix_fmt {
            F::AV_PIX_FMT_YUVA444P10LE | F::AV_PIX_FMT_YUV444P10LE => {
                let has_alpha = pix_fmt == F::AV_PIX_FMT_YUVA444P10LE;
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let a_stride = (*frame).linesize[3] as usize;
                for row in 0..height {
                    let y_row = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * y_stride) as *mut u16,
                        width,
                    );
                    let u_row = std::slice::from_raw_parts_mut(
                        (*frame).data[1].add(row * u_stride) as *mut u16,
                        width,
                    );
                    let v_row = std::slice::from_raw_parts_mut(
                        (*frame).data[2].add(row * v_stride) as *mut u16,
                        width,
                    );
                    for col in 0..width {
                        let [r, g, b, a] = rgba_at(rgba, width, col, row, alpha_mode);
                        let (y, cb, cr) = rgb_to_ycbcr_bt709(r, g, b);
                        y_row[col] = y10_limited(y);
                        u_row[col] = c10_limited(cb);
                        v_row[col] = c10_limited(cr);
                        if has_alpha && !(*frame).data[3].is_null() {
                            let a_ptr = (*frame).data[3].add(row * a_stride) as *mut u16;
                            *a_ptr.add(col) = (a * 1023.0).round().clamp(0.0, 1023.0) as u16;
                        }
                    }
                }
            }
            F::AV_PIX_FMT_YUVA420P | F::AV_PIX_FMT_YUV420P => {
                let has_alpha = pix_fmt == F::AV_PIX_FMT_YUVA420P;
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let a_stride = (*frame).linesize[3] as usize;
                for row in 0..height {
                    let y_row =
                        std::slice::from_raw_parts_mut((*frame).data[0].add(row * y_stride), width);
                    for (col, y_out) in y_row.iter_mut().enumerate() {
                        let [r, g, b, a] = rgba_at(rgba, width, col, row, alpha_mode);
                        let (y, _, _) = rgb_to_ycbcr_bt709(r, g, b);
                        *y_out = y8_limited(y);
                        if has_alpha && !(*frame).data[3].is_null() {
                            let a_ptr = (*frame).data[3].add(row * a_stride);
                            *a_ptr.add(col) = (a * 255.0).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
                let cw = width.div_ceil(2);
                let ch = height.div_ceil(2);
                for cy in 0..ch {
                    let u_row =
                        std::slice::from_raw_parts_mut((*frame).data[1].add(cy * u_stride), cw);
                    let v_row =
                        std::slice::from_raw_parts_mut((*frame).data[2].add(cy * v_stride), cw);
                    for cx in 0..cw {
                        let mut sum_cb = 0.0f32;
                        let mut sum_cr = 0.0f32;
                        let mut sum_w = 0.0f32;
                        let mut plain_cb = 0.0f32;
                        let mut plain_cr = 0.0f32;
                        let mut count = 0.0f32;
                        for dy in 0..2 {
                            let py = (cy * 2 + dy).min(height - 1);
                            for dx in 0..2 {
                                let px = (cx * 2 + dx).min(width - 1);
                                let [r, g, b, a] = rgba_at(rgba, width, px, py, alpha_mode);
                                let (_, cb, cr) = rgb_to_ycbcr_bt709(r, g, b);
                                plain_cb += cb;
                                plain_cr += cr;
                                count += 1.0;
                                if has_alpha && a > 1.0e-5 {
                                    sum_cb += cb * a;
                                    sum_cr += cr * a;
                                    sum_w += a;
                                }
                            }
                        }
                        let (cb, cr) = if has_alpha {
                            if sum_w > 1.0e-5 {
                                (sum_cb / sum_w, sum_cr / sum_w)
                            } else {
                                (0.0, 0.0)
                            }
                        } else {
                            (plain_cb / count.max(1.0), plain_cr / count.max(1.0))
                        };
                        u_row[cx] = c8_limited(cb);
                        v_row[cx] = c8_limited(cr);
                    }
                }
            }
            F::AV_PIX_FMT_YUV422P => {
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let cw = width.div_ceil(2);
                for row in 0..height {
                    let y_row =
                        std::slice::from_raw_parts_mut((*frame).data[0].add(row * y_stride), width);
                    let u_row =
                        std::slice::from_raw_parts_mut((*frame).data[1].add(row * u_stride), cw);
                    let v_row =
                        std::slice::from_raw_parts_mut((*frame).data[2].add(row * v_stride), cw);
                    for (col, y_out) in y_row.iter_mut().enumerate() {
                        let [r, g, b, _] = rgba_at(rgba, width, col, row, alpha_mode);
                        let (y, _, _) = rgb_to_ycbcr_bt709(r, g, b);
                        *y_out = y8_limited(y);
                    }
                    for cx in 0..cw {
                        let x0 = cx * 2;
                        let x1 = (x0 + 1).min(width - 1);
                        let [r0, g0, b0, _] = rgba_at(rgba, width, x0, row, alpha_mode);
                        let [r1, g1, b1, _] = rgba_at(rgba, width, x1, row, alpha_mode);
                        let (_, cb0, cr0) = rgb_to_ycbcr_bt709(r0, g0, b0);
                        let (_, cb1, cr1) = rgb_to_ycbcr_bt709(r1, g1, b1);
                        u_row[cx] = c8_limited(0.5 * (cb0 + cb1));
                        v_row[cx] = c8_limited(0.5 * (cr0 + cr1));
                    }
                }
            }
            F::AV_PIX_FMT_YUV422P10LE => {
                let y_stride = (*frame).linesize[0] as usize;
                let u_stride = (*frame).linesize[1] as usize;
                let v_stride = (*frame).linesize[2] as usize;
                let cw = width.div_ceil(2);
                for row in 0..height {
                    let y_row = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * y_stride) as *mut u16,
                        width,
                    );
                    let u_row = std::slice::from_raw_parts_mut(
                        (*frame).data[1].add(row * u_stride) as *mut u16,
                        cw,
                    );
                    let v_row = std::slice::from_raw_parts_mut(
                        (*frame).data[2].add(row * v_stride) as *mut u16,
                        cw,
                    );
                    for (col, y_out) in y_row.iter_mut().enumerate() {
                        let [r, g, b, _] = rgba_at(rgba, width, col, row, alpha_mode);
                        let (y, _, _) = rgb_to_ycbcr_bt709(r, g, b);
                        *y_out = y10_limited(y);
                    }
                    for cx in 0..cw {
                        let x0 = cx * 2;
                        let x1 = (x0 + 1).min(width - 1);
                        let [r0, g0, b0, _] = rgba_at(rgba, width, x0, row, alpha_mode);
                        let [r1, g1, b1, _] = rgba_at(rgba, width, x1, row, alpha_mode);
                        let (_, cb0, cr0) = rgb_to_ycbcr_bt709(r0, g0, b0);
                        let (_, cb1, cr1) = rgb_to_ycbcr_bt709(r1, g1, b1);
                        u_row[cx] = c10_limited(0.5 * (cb0 + cb1));
                        v_row[cx] = c10_limited(0.5 * (cr0 + cr1));
                    }
                }
            }
            F::AV_PIX_FMT_BGRA => {
                let stride = (*frame).linesize[0] as usize;
                for row in 0..height {
                    let dst = std::slice::from_raw_parts_mut(
                        (*frame).data[0].add(row * stride),
                        width * 4,
                    );
                    for col in 0..width {
                        let [r, g, b, a] = rgba_at(rgba, width, col, row, alpha_mode);
                        dst[col * 4] = (b * 255.0).round().clamp(0.0, 255.0) as u8;
                        dst[col * 4 + 1] = (g * 255.0).round().clamp(0.0, 255.0) as u8;
                        dst[col * 4 + 2] = (r * 255.0).round().clamp(0.0, 255.0) as u8;
                        dst[col * 4 + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
            other => {
                return Err(plain(
                    "pack_rgba_f32_into_frame",
                    format!("unsupported software pixel format {other}"),
                ));
            }
        }
    }
    Ok(())
}

/// Decoded RGBA float frame returned by [`decode_video_frame_rgba`] for round-trip verification.
#[derive(Clone, Debug)]
pub struct DecodedRgbaFrame {
    pub width: u32,
    pub height: u32,
    pub pix_fmt_name: String,
    pub has_alpha: bool,
    pub rgba: Vec<f32>,
}

/// Decodes frame `frame_index` from a media file into float32 RGBA, preserving alpha channels
/// (`YUVA444P10LE`/`YUVA444P12LE` for ProRes 4444, `YUVA420P` via `libvpx-vp9` for WebM VP9 alpha)
/// as well as opaque mastering/delivery streams (`DNxHR`, `AV1`, `HEVC`, `H.264`).
pub fn decode_video_frame_rgba(path: &Path, frame_index: usize) -> Result<DecodedRgbaFrame, Error> {
    crate::decode::checked_build()?;
    let c_path = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| plain("decode_video_frame_rgba", "path has a NUL"))?;
    // SAFETY: every FFmpeg allocation is freed on exit via explicit cleanup before returning.
    unsafe {
        let mut fmt: *mut ff::AVFormatContext = ptr::null_mut();
        let r = ff::avformat_open_input(&mut fmt, c_path.as_ptr(), ptr::null(), ptr::null_mut());
        if r < 0 {
            return Err(err("avformat_open_input", r));
        }
        let res = (|| -> Result<DecodedRgbaFrame, Error> {
            let r = ff::avformat_find_stream_info(fmt, ptr::null_mut());
            if r < 0 {
                return Err(err("avformat_find_stream_info", r));
            }
            let stream_idx = (0..(*fmt).nb_streams as usize)
                .find(|&i| {
                    let s = *(*fmt).streams.add(i);
                    (*(*s).codecpar).codec_type == ff::AVMediaType::AVMEDIA_TYPE_VIDEO
                        && (*s).disposition & ff::AV_DISPOSITION_ATTACHED_PIC as i32 == 0
                })
                .ok_or_else(|| plain("decode_video_frame_rgba", "no video stream"))?;
            let stream = *(*fmt).streams.add(stream_idx);
            let par = (*stream).codecpar;
            // Use libvpx-vp9 explicitly for VP9 so WebM Matroska alpha side-data decodes into YUVA420P.
            let decoder = match (*par).codec_id {
                ff::AVCodecID::AV_CODEC_ID_VP9 => {
                    let d = ff::avcodec_find_decoder_by_name(c"libvpx-vp9".as_ptr());
                    if d.is_null() {
                        ff::avcodec_find_decoder((*par).codec_id)
                    } else {
                        d
                    }
                }
                ff::AVCodecID::AV_CODEC_ID_AV1 => {
                    let d = ff::avcodec_find_decoder_by_name(c"libdav1d".as_ptr());
                    if d.is_null() {
                        ff::avcodec_find_decoder((*par).codec_id)
                    } else {
                        d
                    }
                }
                other => ff::avcodec_find_decoder(other),
            };
            if decoder.is_null() {
                return Err(plain("avcodec_find_decoder", "decoder not found"));
            }
            let mut ctx = ff::avcodec_alloc_context3(decoder);
            if ctx.is_null() {
                return Err(plain("avcodec_alloc_context3", "out of memory"));
            }
            let mut pkt = ff::av_packet_alloc();
            let mut frame = ff::av_frame_alloc();
            if pkt.is_null() || frame.is_null() {
                ff::av_frame_free(&mut frame);
                ff::av_packet_free(&mut pkt);
                ff::avcodec_free_context(&mut ctx);
                return Err(plain("av_packet_alloc", "out of memory"));
            }
            let inner = (|| -> Result<DecodedRgbaFrame, Error> {
                let r = ff::avcodec_parameters_to_context(ctx, par);
                if r < 0 {
                    return Err(err("avcodec_parameters_to_context", r));
                }
                let r = ff::avcodec_open2(ctx, decoder, ptr::null_mut());
                if r < 0 {
                    return Err(err("avcodec_open2(decode)", r));
                }
                let mut seen = 0usize;
                loop {
                    let r = ff::av_read_frame(fmt, pkt);
                    let eof = r == ff::AVERROR_EOF;
                    if r < 0 && !eof {
                        return Err(err("av_read_frame", r));
                    }
                    if eof {
                        let _ = ff::avcodec_send_packet(ctx, ptr::null());
                    } else {
                        if (*pkt).stream_index != stream_idx as i32 {
                            ff::av_packet_unref(pkt);
                            continue;
                        }
                        let sr = ff::avcodec_send_packet(ctx, pkt);
                        ff::av_packet_unref(pkt);
                        if sr < 0 && sr != ff::AVERROR_EAGAIN {
                            return Err(err("avcodec_send_packet", sr));
                        }
                    }
                    loop {
                        let rr = ff::avcodec_receive_frame(ctx, frame);
                        if rr == ff::AVERROR_EAGAIN || rr == ff::AVERROR_EOF {
                            break;
                        }
                        if rr < 0 {
                            return Err(err("avcodec_receive_frame", rr));
                        }
                        if seen == frame_index {
                            return unpack_frame_to_rgba_f32(frame);
                        }
                        seen += 1;
                    }
                    if eof {
                        return Err(plain(
                            "decode_video_frame_rgba",
                            format!("frame {frame_index} not found (decoded {seen} frames)"),
                        ));
                    }
                }
            })();
            ff::av_frame_free(&mut frame);
            ff::av_packet_free(&mut pkt);
            ff::avcodec_free_context(&mut ctx);
            inner
        })();
        ff::avformat_close_input(&mut fmt);
        res
    }
}

unsafe fn unpack_frame_to_rgba_f32(frame: *const ff::AVFrame) -> Result<DecodedRgbaFrame, Error> {
    use ff::AVPixelFormat as F;
    // SAFETY: `frame` is a freshly decoded software AVFrame from avcodec_receive_frame.
    unsafe {
        let width = (*frame).width.max(0) as usize;
        let height = (*frame).height.max(0) as usize;
        if width == 0 || height == 0 || (*frame).data[0].is_null() {
            return Err(plain(
                "unpack_frame_to_rgba_f32",
                format!("empty decoded frame ({width}x{height})"),
            ));
        }
        let fmt = (*frame).format;
        let name_ptr = ff::av_get_pix_fmt_name(fmt);
        let pix_fmt_name = if name_ptr.is_null() {
            format!("fmt_{fmt}")
        } else {
            CStr::from_ptr(name_ptr).to_string_lossy().into_owned()
        };
        let mut rgba = vec![0.0f32; width * height * 4];
        let mut has_alpha = false;
        let y_stride = (*frame).linesize[0] as isize;
        let u_stride = (*frame).linesize[1] as isize;
        let v_stride = (*frame).linesize[2] as isize;
        let a_stride = (*frame).linesize[3] as isize;
        let check_plane = |plane: *const u8, stride: isize, min_bytes: usize, label: &str| {
            if plane.is_null() {
                return Err(plain(
                    "unpack_frame_to_rgba_f32",
                    format!("{pix_fmt_name} frame missing {label} plane"),
                ));
            }
            if stride.unsigned_abs() < min_bytes {
                return Err(plain(
                    "unpack_frame_to_rgba_f32",
                    format!(
                        "{pix_fmt_name} {label} stride {} is smaller than row width {min_bytes}",
                        stride.unsigned_abs()
                    ),
                ));
            }
            Ok(())
        };
        let row_bytes = |plane: *const u8, stride: isize, row: usize, len: usize| -> &[u8] {
            std::slice::from_raw_parts(plane.offset(row as isize * stride), len)
        };
        let read_u16_le = |row: &[u8], idx: usize| -> u16 {
            u16::from_le_bytes([row[idx * 2], row[idx * 2 + 1]])
        };
        let read_u16_be = |row: &[u8], idx: usize| -> u16 {
            u16::from_be_bytes([row[idx * 2], row[idx * 2 + 1]])
        };
        let is_yuvj = matches!(
            fmt,
            F::AV_PIX_FMT_YUVJ420P
                | F::AV_PIX_FMT_YUVJ422P
                | F::AV_PIX_FMT_YUVJ444P
                | F::AV_PIX_FMT_YUVJ440P
        );
        let full_range = is_yuvj || (*frame).color_range == ff::AVColorRange::AVCOL_RANGE_JPEG;
        let use_bt601 = matches!(
            (*frame).colorspace,
            ff::AVColorSpace::AVCOL_SPC_BT470BG | ff::AVColorSpace::AVCOL_SPC_SMPTE170M
        ) || (is_yuvj
            && (*frame).colorspace == ff::AVColorSpace::AVCOL_SPC_UNSPECIFIED);
        let yuv_to_rgb = if use_bt601 {
            ycbcr_bt601_to_rgb
        } else {
            ycbcr_bt709_to_rgb
        };

        match fmt {
            F::AV_PIX_FMT_YUVA444P10LE | F::AV_PIX_FMT_YUVA444P12LE | F::AV_PIX_FMT_YUV444P10LE => {
                check_plane((*frame).data[0], y_stride, width * 2, "Y")?;
                check_plane((*frame).data[1], u_stride, width * 2, "U")?;
                check_plane((*frame).data[2], v_stride, width * 2, "V")?;
                let bits = if fmt == F::AV_PIX_FMT_YUVA444P12LE {
                    12
                } else {
                    10
                };
                let scale_y = if bits == 12 { 3504.0f32 } else { 876.0f32 };
                let off_y = if bits == 12 { 256.0f32 } else { 64.0f32 };
                let scale_c = if bits == 12 { 3584.0f32 } else { 896.0f32 };
                let off_c = if bits == 12 { 2048.0f32 } else { 512.0f32 };
                let max_a = if bits == 12 { 4095.0f32 } else { 1023.0f32 };
                has_alpha = fmt != F::AV_PIX_FMT_YUV444P10LE && !(*frame).data[3].is_null();
                if has_alpha {
                    check_plane((*frame).data[3], a_stride, width * 2, "A")?;
                }
                for row in 0..height {
                    let y_row = row_bytes((*frame).data[0], y_stride, row, width * 2);
                    let u_row = row_bytes((*frame).data[1], u_stride, row, width * 2);
                    let v_row = row_bytes((*frame).data[2], v_stride, row, width * 2);
                    let a_row =
                        has_alpha.then(|| row_bytes((*frame).data[3], a_stride, row, width * 2));
                    for col in 0..width {
                        let y = (f32::from(read_u16_le(y_row, col)) - off_y) / scale_y;
                        let cb = (f32::from(read_u16_le(u_row, col)) - off_c) / scale_c;
                        let cr = (f32::from(read_u16_le(v_row, col)) - off_c) / scale_c;
                        let [r, g, b] = yuv_to_rgb(y, cb, cr);
                        let a = match a_row {
                            Some(ar) => (f32::from(read_u16_le(ar, col)) / max_a).clamp(0.0, 1.0),
                            None => 1.0,
                        };
                        let dst = (row * width + col) * 4;
                        rgba[dst] = r;
                        rgba[dst + 1] = g;
                        rgba[dst + 2] = b;
                        rgba[dst + 3] = a;
                    }
                }
            }
            F::AV_PIX_FMT_YUVA420P | F::AV_PIX_FMT_YUV420P | F::AV_PIX_FMT_YUVJ420P => {
                let cw = width.div_ceil(2);
                check_plane((*frame).data[0], y_stride, width, "Y")?;
                check_plane((*frame).data[1], u_stride, cw, "U")?;
                check_plane((*frame).data[2], v_stride, cw, "V")?;
                has_alpha = fmt == F::AV_PIX_FMT_YUVA420P && !(*frame).data[3].is_null();
                if has_alpha {
                    check_plane((*frame).data[3], a_stride, width, "A")?;
                }
                for row in 0..height {
                    let y_row = row_bytes((*frame).data[0], y_stride, row, width);
                    let cy = row / 2;
                    let u_row = row_bytes((*frame).data[1], u_stride, cy, cw);
                    let v_row = row_bytes((*frame).data[2], v_stride, cy, cw);
                    let a_row =
                        has_alpha.then(|| row_bytes((*frame).data[3], a_stride, row, width));
                    for (col, &y_raw) in y_row.iter().enumerate() {
                        let cx = col / 2;
                        let (y, cb, cr) = if full_range {
                            (
                                f32::from(y_raw) / 255.0,
                                (f32::from(u_row[cx]) - 128.0) / 255.0,
                                (f32::from(v_row[cx]) - 128.0) / 255.0,
                            )
                        } else {
                            (
                                (f32::from(y_raw) - 16.0) / 219.0,
                                (f32::from(u_row[cx]) - 128.0) / 224.0,
                                (f32::from(v_row[cx]) - 128.0) / 224.0,
                            )
                        };
                        let [r, g, b] = yuv_to_rgb(y, cb, cr);
                        let a = match a_row {
                            Some(ar) => f32::from(ar[col]) / 255.0,
                            None => 1.0,
                        };
                        let dst = (row * width + col) * 4;
                        rgba[dst] = r;
                        rgba[dst + 1] = g;
                        rgba[dst + 2] = b;
                        rgba[dst + 3] = a;
                    }
                }
            }
            F::AV_PIX_FMT_YUV420P10LE => {
                let cw = width.div_ceil(2);
                check_plane((*frame).data[0], y_stride, width * 2, "Y")?;
                check_plane((*frame).data[1], u_stride, cw * 2, "U")?;
                check_plane((*frame).data[2], v_stride, cw * 2, "V")?;
                for row in 0..height {
                    let y_row = row_bytes((*frame).data[0], y_stride, row, width * 2);
                    let cy = row / 2;
                    let u_row = row_bytes((*frame).data[1], u_stride, cy, cw * 2);
                    let v_row = row_bytes((*frame).data[2], v_stride, cy, cw * 2);
                    for col in 0..width {
                        let cx = col / 2;
                        let y = (f32::from(read_u16_le(y_row, col)) - 64.0) / 876.0;
                        let cb = (f32::from(read_u16_le(u_row, cx)) - 512.0) / 896.0;
                        let cr = (f32::from(read_u16_le(v_row, cx)) - 512.0) / 896.0;
                        let [r, g, b] = yuv_to_rgb(y, cb, cr);
                        let dst = (row * width + col) * 4;
                        rgba[dst] = r;
                        rgba[dst + 1] = g;
                        rgba[dst + 2] = b;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_YUV422P | F::AV_PIX_FMT_YUVJ422P => {
                let cw = width.div_ceil(2);
                check_plane((*frame).data[0], y_stride, width, "Y")?;
                check_plane((*frame).data[1], u_stride, cw, "U")?;
                check_plane((*frame).data[2], v_stride, cw, "V")?;
                for row in 0..height {
                    let y_row = row_bytes((*frame).data[0], y_stride, row, width);
                    let u_row = row_bytes((*frame).data[1], u_stride, row, cw);
                    let v_row = row_bytes((*frame).data[2], v_stride, row, cw);
                    for (col, &y_raw) in y_row.iter().enumerate() {
                        let cx = col / 2;
                        let (y, cb, cr) = if full_range {
                            (
                                f32::from(y_raw) / 255.0,
                                (f32::from(u_row[cx]) - 128.0) / 255.0,
                                (f32::from(v_row[cx]) - 128.0) / 255.0,
                            )
                        } else {
                            (
                                (f32::from(y_raw) - 16.0) / 219.0,
                                (f32::from(u_row[cx]) - 128.0) / 224.0,
                                (f32::from(v_row[cx]) - 128.0) / 224.0,
                            )
                        };
                        let [r, g, b] = yuv_to_rgb(y, cb, cr);
                        let dst = (row * width + col) * 4;
                        rgba[dst] = r;
                        rgba[dst + 1] = g;
                        rgba[dst + 2] = b;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_YUV440P | F::AV_PIX_FMT_YUVJ440P => {
                check_plane((*frame).data[0], y_stride, width, "Y")?;
                check_plane((*frame).data[1], u_stride, width, "U")?;
                check_plane((*frame).data[2], v_stride, width, "V")?;
                for row in 0..height {
                    let y_row = row_bytes((*frame).data[0], y_stride, row, width);
                    let cy = row / 2;
                    let u_row = row_bytes((*frame).data[1], u_stride, cy, width);
                    let v_row = row_bytes((*frame).data[2], v_stride, cy, width);
                    for col in 0..width {
                        let (y, cb, cr) = if full_range {
                            (
                                f32::from(y_row[col]) / 255.0,
                                (f32::from(u_row[col]) - 128.0) / 255.0,
                                (f32::from(v_row[col]) - 128.0) / 255.0,
                            )
                        } else {
                            (
                                (f32::from(y_row[col]) - 16.0) / 219.0,
                                (f32::from(u_row[col]) - 128.0) / 224.0,
                                (f32::from(v_row[col]) - 128.0) / 224.0,
                            )
                        };
                        let [r, g, b] = yuv_to_rgb(y, cb, cr);
                        let dst = (row * width + col) * 4;
                        rgba[dst] = r;
                        rgba[dst + 1] = g;
                        rgba[dst + 2] = b;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_YUV444P | F::AV_PIX_FMT_YUVJ444P => {
                check_plane((*frame).data[0], y_stride, width, "Y")?;
                check_plane((*frame).data[1], u_stride, width, "U")?;
                check_plane((*frame).data[2], v_stride, width, "V")?;
                for row in 0..height {
                    let y_row = row_bytes((*frame).data[0], y_stride, row, width);
                    let u_row = row_bytes((*frame).data[1], u_stride, row, width);
                    let v_row = row_bytes((*frame).data[2], v_stride, row, width);
                    for col in 0..width {
                        let (y, cb, cr) = if full_range {
                            (
                                f32::from(y_row[col]) / 255.0,
                                (f32::from(u_row[col]) - 128.0) / 255.0,
                                (f32::from(v_row[col]) - 128.0) / 255.0,
                            )
                        } else {
                            (
                                (f32::from(y_row[col]) - 16.0) / 219.0,
                                (f32::from(u_row[col]) - 128.0) / 224.0,
                                (f32::from(v_row[col]) - 128.0) / 224.0,
                            )
                        };
                        let [r, g, b] = yuv_to_rgb(y, cb, cr);
                        let dst = (row * width + col) * 4;
                        rgba[dst] = r;
                        rgba[dst + 1] = g;
                        rgba[dst + 2] = b;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_YUV422P10LE => {
                let cw = width.div_ceil(2);
                check_plane((*frame).data[0], y_stride, width * 2, "Y")?;
                check_plane((*frame).data[1], u_stride, cw * 2, "U")?;
                check_plane((*frame).data[2], v_stride, cw * 2, "V")?;
                for row in 0..height {
                    let y_row = row_bytes((*frame).data[0], y_stride, row, width * 2);
                    let u_row = row_bytes((*frame).data[1], u_stride, row, cw * 2);
                    let v_row = row_bytes((*frame).data[2], v_stride, row, cw * 2);
                    for col in 0..width {
                        let cx = col / 2;
                        let y = (f32::from(read_u16_le(y_row, col)) - 64.0) / 876.0;
                        let cb = (f32::from(read_u16_le(u_row, cx)) - 512.0) / 896.0;
                        let cr = (f32::from(read_u16_le(v_row, cx)) - 512.0) / 896.0;
                        let [r, g, b] = yuv_to_rgb(y, cb, cr);
                        let dst = (row * width + col) * 4;
                        rgba[dst] = r;
                        rgba[dst + 1] = g;
                        rgba[dst + 2] = b;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_GBRP => {
                check_plane((*frame).data[0], y_stride, width, "G")?;
                check_plane((*frame).data[1], u_stride, width, "B")?;
                check_plane((*frame).data[2], v_stride, width, "R")?;
                for row in 0..height {
                    let g_row = row_bytes((*frame).data[0], y_stride, row, width);
                    let b_row = row_bytes((*frame).data[1], u_stride, row, width);
                    let r_row = row_bytes((*frame).data[2], v_stride, row, width);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(r_row[col]) / 255.0;
                        rgba[dst + 1] = f32::from(g_row[col]) / 255.0;
                        rgba[dst + 2] = f32::from(b_row[col]) / 255.0;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_GBRP10LE => {
                check_plane((*frame).data[0], y_stride, width * 2, "G")?;
                check_plane((*frame).data[1], u_stride, width * 2, "B")?;
                check_plane((*frame).data[2], v_stride, width * 2, "R")?;
                for row in 0..height {
                    let g_row = row_bytes((*frame).data[0], y_stride, row, width * 2);
                    let b_row = row_bytes((*frame).data[1], u_stride, row, width * 2);
                    let r_row = row_bytes((*frame).data[2], v_stride, row, width * 2);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = (f32::from(read_u16_le(r_row, col)) / 1023.0).clamp(0.0, 1.0);
                        rgba[dst + 1] =
                            (f32::from(read_u16_le(g_row, col)) / 1023.0).clamp(0.0, 1.0);
                        rgba[dst + 2] =
                            (f32::from(read_u16_le(b_row, col)) / 1023.0).clamp(0.0, 1.0);
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_NV12 => {
                let uv_bytes = width.div_ceil(2) * 2;
                check_plane((*frame).data[0], y_stride, width, "Y")?;
                check_plane((*frame).data[1], u_stride, uv_bytes, "UV")?;
                for row in 0..height {
                    let y_row = row_bytes((*frame).data[0], y_stride, row, width);
                    let uv_row = row_bytes((*frame).data[1], u_stride, row / 2, uv_bytes);
                    for (col, &y_raw) in y_row.iter().enumerate() {
                        let cx = (col / 2) * 2;
                        let (y, cb, cr) = if full_range {
                            (
                                f32::from(y_raw) / 255.0,
                                (f32::from(uv_row[cx]) - 128.0) / 255.0,
                                (f32::from(uv_row[cx + 1]) - 128.0) / 255.0,
                            )
                        } else {
                            (
                                (f32::from(y_raw) - 16.0) / 219.0,
                                (f32::from(uv_row[cx]) - 128.0) / 224.0,
                                (f32::from(uv_row[cx + 1]) - 128.0) / 224.0,
                            )
                        };
                        let [r, g, b] = yuv_to_rgb(y, cb, cr);
                        let dst = (row * width + col) * 4;
                        rgba[dst] = r;
                        rgba[dst + 1] = g;
                        rgba[dst + 2] = b;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_RGB24 => {
                check_plane((*frame).data[0], y_stride, width * 3, "RGB")?;
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 3);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(src[col * 3]) / 255.0;
                        rgba[dst + 1] = f32::from(src[col * 3 + 1]) / 255.0;
                        rgba[dst + 2] = f32::from(src[col * 3 + 2]) / 255.0;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_BGR24 => {
                check_plane((*frame).data[0], y_stride, width * 3, "BGR")?;
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 3);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(src[col * 3 + 2]) / 255.0;
                        rgba[dst + 1] = f32::from(src[col * 3 + 1]) / 255.0;
                        rgba[dst + 2] = f32::from(src[col * 3]) / 255.0;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_BGRA | F::AV_PIX_FMT_BGR0 => {
                check_plane((*frame).data[0], y_stride, width * 4, "BGRA")?;
                has_alpha = fmt == F::AV_PIX_FMT_BGRA;
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 4);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(src[col * 4 + 2]) / 255.0;
                        rgba[dst + 1] = f32::from(src[col * 4 + 1]) / 255.0;
                        rgba[dst + 2] = f32::from(src[col * 4]) / 255.0;
                        rgba[dst + 3] = if has_alpha {
                            f32::from(src[col * 4 + 3]) / 255.0
                        } else {
                            1.0
                        };
                    }
                }
            }
            F::AV_PIX_FMT_RGBA | F::AV_PIX_FMT_RGB0 => {
                check_plane((*frame).data[0], y_stride, width * 4, "RGBA")?;
                has_alpha = fmt == F::AV_PIX_FMT_RGBA;
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 4);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(src[col * 4]) / 255.0;
                        rgba[dst + 1] = f32::from(src[col * 4 + 1]) / 255.0;
                        rgba[dst + 2] = f32::from(src[col * 4 + 2]) / 255.0;
                        rgba[dst + 3] = if has_alpha {
                            f32::from(src[col * 4 + 3]) / 255.0
                        } else {
                            1.0
                        };
                    }
                }
            }
            F::AV_PIX_FMT_ARGB | F::AV_PIX_FMT_0RGB => {
                check_plane((*frame).data[0], y_stride, width * 4, "ARGB")?;
                has_alpha = fmt == F::AV_PIX_FMT_ARGB;
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 4);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(src[col * 4 + 1]) / 255.0;
                        rgba[dst + 1] = f32::from(src[col * 4 + 2]) / 255.0;
                        rgba[dst + 2] = f32::from(src[col * 4 + 3]) / 255.0;
                        rgba[dst + 3] = if has_alpha {
                            f32::from(src[col * 4]) / 255.0
                        } else {
                            1.0
                        };
                    }
                }
            }
            F::AV_PIX_FMT_ABGR | F::AV_PIX_FMT_0BGR => {
                check_plane((*frame).data[0], y_stride, width * 4, "ABGR")?;
                has_alpha = fmt == F::AV_PIX_FMT_ABGR;
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 4);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(src[col * 4 + 3]) / 255.0;
                        rgba[dst + 1] = f32::from(src[col * 4 + 2]) / 255.0;
                        rgba[dst + 2] = f32::from(src[col * 4 + 1]) / 255.0;
                        rgba[dst + 3] = if has_alpha {
                            f32::from(src[col * 4]) / 255.0
                        } else {
                            1.0
                        };
                    }
                }
            }
            F::AV_PIX_FMT_GRAY8 => {
                check_plane((*frame).data[0], y_stride, width, "GRAY8")?;
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width);
                    for (col, &g) in src.iter().enumerate() {
                        let v = f32::from(g) / 255.0;
                        let dst = (row * width + col) * 4;
                        rgba[dst] = v;
                        rgba[dst + 1] = v;
                        rgba[dst + 2] = v;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_GRAY16LE | F::AV_PIX_FMT_GRAY16BE => {
                check_plane((*frame).data[0], y_stride, width * 2, "GRAY16")?;
                let read = if fmt == F::AV_PIX_FMT_GRAY16LE {
                    read_u16_le
                } else {
                    read_u16_be
                };
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 2);
                    for col in 0..width {
                        let v = f32::from(read(src, col)) / 65535.0;
                        let dst = (row * width + col) * 4;
                        rgba[dst] = v;
                        rgba[dst + 1] = v;
                        rgba[dst + 2] = v;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_YA8 => {
                check_plane((*frame).data[0], y_stride, width * 2, "YA8")?;
                has_alpha = true;
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 2);
                    for col in 0..width {
                        let v = f32::from(src[col * 2]) / 255.0;
                        let dst = (row * width + col) * 4;
                        rgba[dst] = v;
                        rgba[dst + 1] = v;
                        rgba[dst + 2] = v;
                        rgba[dst + 3] = f32::from(src[col * 2 + 1]) / 255.0;
                    }
                }
            }
            F::AV_PIX_FMT_PAL8 => {
                check_plane((*frame).data[0], y_stride, width, "PAL8")?;
                if (*frame).data[1].is_null() {
                    return Err(plain(
                        "unpack_frame_to_rgba_f32",
                        "PAL8 frame missing palette",
                    ));
                }
                let palette_bytes = std::slice::from_raw_parts((*frame).data[1], 256 * 4);
                let mut palette = [0u32; 256];
                for (i, &chunk) in palette_bytes.as_chunks::<4>().0.iter().enumerate() {
                    palette[i] = u32::from_ne_bytes(chunk);
                }
                has_alpha = palette.iter().any(|&c| (c >> 24) != 0xFF);
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width);
                    for (col, &idx) in src.iter().enumerate() {
                        let c = palette[usize::from(idx)];
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(((c >> 16) & 0xFF) as u8) / 255.0;
                        rgba[dst + 1] = f32::from(((c >> 8) & 0xFF) as u8) / 255.0;
                        rgba[dst + 2] = f32::from((c & 0xFF) as u8) / 255.0;
                        rgba[dst + 3] = f32::from(((c >> 24) & 0xFF) as u8) / 255.0;
                    }
                }
            }
            F::AV_PIX_FMT_RGB48LE | F::AV_PIX_FMT_RGB48BE => {
                check_plane((*frame).data[0], y_stride, width * 6, "RGB48")?;
                let read = if fmt == F::AV_PIX_FMT_RGB48LE {
                    read_u16_le
                } else {
                    read_u16_be
                };
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 6);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(read(src, col * 3)) / 65535.0;
                        rgba[dst + 1] = f32::from(read(src, col * 3 + 1)) / 65535.0;
                        rgba[dst + 2] = f32::from(read(src, col * 3 + 2)) / 65535.0;
                        rgba[dst + 3] = 1.0;
                    }
                }
            }
            F::AV_PIX_FMT_RGBA64LE | F::AV_PIX_FMT_RGBA64BE => {
                check_plane((*frame).data[0], y_stride, width * 8, "RGBA64")?;
                let read = if fmt == F::AV_PIX_FMT_RGBA64LE {
                    read_u16_le
                } else {
                    read_u16_be
                };
                has_alpha = true;
                for row in 0..height {
                    let src = row_bytes((*frame).data[0], y_stride, row, width * 8);
                    for col in 0..width {
                        let dst = (row * width + col) * 4;
                        rgba[dst] = f32::from(read(src, col * 4)) / 65535.0;
                        rgba[dst + 1] = f32::from(read(src, col * 4 + 1)) / 65535.0;
                        rgba[dst + 2] = f32::from(read(src, col * 4 + 2)) / 65535.0;
                        rgba[dst + 3] = f32::from(read(src, col * 4 + 3)) / 65535.0;
                    }
                }
            }
            other => {
                return Err(plain(
                    "unpack_frame_to_rgba_f32",
                    format!("unsupported decoded pixel format {pix_fmt_name} ({other})"),
                ));
            }
        }
        Ok(DecodedRgbaFrame {
            width: width as u32,
            height: height as u32,
            pix_fmt_name,
            has_alpha,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_types::{Matrix, Primaries, Range, Transfer};

    fn settings() -> EncodeSettings {
        EncodeSettings {
            backend: EncodeBackend::VideoToolbox,
            codec: EncodeCodec::HevcMain10,
            width: 640,
            height: 360,
            frame_rate: Rational { num: 30, den: 1 },
            bit_rate: 2_000_000,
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
        }
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let path =
            std::env::temp_dir().join(format!("editor-media-existing-{}.mp4", std::process::id()));
        std::fs::write(&path, b"keep me").unwrap();
        let refused = VideoEncoder::create(&path, &settings());
        assert!(refused.is_err(), "an existing file must be refused");
        assert_eq!(std::fs::read(&path).unwrap(), b"keep me");
        std::fs::remove_file(&path).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_unfinished_file_is_removed_when_the_encoder_goes() {
        let path = std::env::temp_dir().join(format!(
            "editor-media-unfinished-{}.mp4",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let encoder =
            VideoEncoder::create(&path, &settings()).expect("hevc_videotoolbox on this Mac");
        assert!(path.exists(), "the header is written at create");
        drop(encoder);
        assert!(
            !path.exists(),
            "a dropped, unfinished encoder leaves no file"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn encodes_hevc_h264_and_prores_with_muxed_audio() {
        let cases = [
            (
                "hevc",
                EncodeCodec::HevcMain10,
                AudioEncodeCodec::Aac,
                "mp4",
                "hevc",
            ),
            (
                "h264",
                EncodeCodec::H264Nv12,
                AudioEncodeCodec::Aac,
                "mp4",
                "avc",
            ),
            (
                "prores422",
                EncodeCodec::ProRes422,
                AudioEncodeCodec::PcmS16Le,
                "mov",
                "prores",
            ),
            (
                "prores422hq",
                EncodeCodec::ProRes422Hq,
                AudioEncodeCodec::PcmS24Le,
                "mov",
                "prores",
            ),
        ];
        for (tag, vcodec, acodec, ext, expected_probe_codec) in cases {
            let path = std::env::temp_dir().join(format!(
                "editor-media-multicodec-{tag}-{}.{ext}",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&path);
            let mut s = settings();
            s.width = 320;
            s.height = 180;
            s.codec = vcodec;
            s.audio = Some(AudioEncodeSettings {
                codec: acodec,
                sample_rate: 48_000,
                channels: 2,
                bit_rate: 192_000,
            });
            let mut enc =
                VideoEncoder::create(&path, &s).unwrap_or_else(|e| panic!("create {tag}: {e:?}"));
            let total_frames = 15i64;
            let samples_per_frame = 48_000usize / 30;
            let mut audio_buf = vec![0.0f32; samples_per_frame * 2];
            for frame_idx in 0..total_frames {
                let surface = enc.surface().unwrap();
                enc.send(surface, frame_idx).unwrap();
                for i in 0..samples_per_frame {
                    let t = (frame_idx as usize * samples_per_frame + i) as f32 / 48_000.0;
                    let sample = (t * 440.0 * std::f32::consts::TAU).sin() * 0.25;
                    audio_buf[i * 2] = sample;
                    audio_buf[i * 2 + 1] = sample;
                }
                enc.send_audio(&audio_buf).unwrap();
            }
            let summary = enc.finish().unwrap();
            assert_eq!(summary.frames, total_frames);
            assert!(summary.bytes > 0, "{tag} produced empty file");

            let probed = crate::probe::probe_media(&path).unwrap();
            assert_eq!(probed.width, 320);
            assert_eq!(probed.height, 180);
            assert_eq!(
                probed.codec.as_deref(),
                Some(expected_probe_codec),
                "{tag} probe codec mismatch: {:?}",
                probed.codec
            );
            assert_eq!(probed.audio_channels, Some(2), "{tag} missing audio track");

            let mut vdec =
                crate::decode::VideoDecoder::open(&path, crate::decode::Backend::VideoToolbox)
                    .unwrap();
            let first = vdec.next_frame().unwrap().expect("decoded video frame");
            assert_eq!(first.info.width, 320);
            assert_eq!(first.info.format, vcodec.pixel_format(), "{tag} decode fmt");

            let mut adec = crate::audio::AudioDecoder::open(&path).unwrap();
            let mut pcm = vec![0.0f32; 4096 * 2];
            let got = adec.read_stereo_into(&mut pcm).unwrap();
            assert!(got > 0, "{tag} decoded zero audio samples");
            let max_abs = pcm[..got * 2]
                .iter()
                .copied()
                .map(f32::abs)
                .fold(0.0f32, f32::max);
            assert!(max_abs > 0.05, "{tag} audio is silent: max_abs={max_abs}");

            let _ = std::fs::remove_file(&path);
        }
    }

    /// A 10-bit HEVC stream tagged PQ or HLG carries BT.2020 primaries, its transfer and the BT.2020 non-constant
    /// luminance matrix in the bitstream, which the decoder reads back.
    #[cfg(target_os = "macos")]
    #[test]
    fn tags_10_bit_hevc_as_bt2020_pq_or_hlg() {
        for transfer in [Transfer::Pq, Transfer::Hlg] {
            let path = std::env::temp_dir().join(format!(
                "editor-media-hdr-{transfer:?}-{}.mp4",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&path);
            let color = ColorInfo {
                primaries: Primaries::Bt2020,
                transfer,
                matrix: Matrix::Bt2020Ncl,
                range: Range::Limited,
            };
            let mut s = settings();
            s.color = color;
            let mut enc = VideoEncoder::create(&path, &s).expect("hevc_videotoolbox on this Mac");
            for i in 0..5 {
                let surface = enc.surface().unwrap();
                enc.send(surface, i).unwrap();
            }
            enc.finish().unwrap();
            let mut dec =
                crate::decode::VideoDecoder::open(&path, crate::decode::Backend::VideoToolbox)
                    .unwrap();
            let first = dec.next_frame().unwrap().expect("a decoded frame");
            assert_eq!(first.info.format, editor_types::PixelFormat::P010);
            assert_eq!(first.info.color, color, "{transfer:?}");
            drop(first);
            drop(dec);
            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn default_hdr10_metadata_only_applies_to_bt2020_pq() {
        let pq = ColorInfo {
            primaries: Primaries::Bt2020,
            transfer: Transfer::Pq,
            matrix: Matrix::Bt2020Ncl,
            range: Range::Limited,
        };
        assert_eq!(
            Hdr10Metadata::default_for_color(pq),
            Some(Hdr10Metadata::DISPLAY_P3_D65_1000_NITS)
        );
        let hlg = ColorInfo {
            transfer: Transfer::Hlg,
            ..pq
        };
        assert_eq!(Hdr10Metadata::default_for_color(hlg), None);
        let sdr = ColorInfo {
            primaries: Primaries::Bt709,
            transfer: Transfer::Bt709,
            matrix: Matrix::Bt709,
            range: Range::Limited,
        };
        assert_eq!(Hdr10Metadata::default_for_color(sdr), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pq_writes_mastering_display_and_cll_side_data_while_sdr_writes_none() {
        let pq_path = std::env::temp_dir().join(format!(
            "editor-media-hdr10-meta-{}.mp4",
            std::process::id()
        ));
        let sdr_path = std::env::temp_dir().join(format!(
            "editor-media-sdr-no-hdr10-meta-{}.mp4",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&pq_path);
        let _ = std::fs::remove_file(&sdr_path);

        let custom = Hdr10Metadata {
            max_cll: 1200,
            max_fall: 350,
            ..Hdr10Metadata::BT2020_D65_1000_NITS
        };
        let mut s = settings();
        s.color = ColorInfo {
            primaries: Primaries::Bt2020,
            transfer: Transfer::Pq,
            matrix: Matrix::Bt2020Ncl,
            range: Range::Limited,
        };
        let mut enc = VideoEncoder::create_with_hdr_metadata(&pq_path, &s, Some(custom))
            .expect("hevc_videotoolbox HDR10");
        for i in 0..4 {
            let surface = enc.surface().unwrap();
            enc.send(surface, i).unwrap();
        }
        enc.finish().unwrap();

        let probed = crate::probe::probe_video_color_metadata(&pq_path).unwrap();
        let mdm = probed
            .mastering_display
            .expect("PQ stream must carry mastering display metadata");
        assert!(mdm.has_primaries && mdm.has_luminance);
        assert_eq!(
            mdm.display_primaries[0],
            [(35_400, 50_000), (14_600, 50_000)]
        );
        assert_eq!(
            mdm.display_primaries[1],
            [(8_500, 50_000), (39_850, 50_000)]
        );
        assert_eq!(mdm.display_primaries[2], [(6_550, 50_000), (2_300, 50_000)]);
        assert_eq!(mdm.white_point, [(15_635, 50_000), (16_450, 50_000)]);
        assert_eq!(mdm.min_luminance, (50, 10_000));
        assert_eq!(mdm.max_luminance, (10_000_000, 10_000));
        let cll = probed
            .content_light_level
            .expect("PQ stream must carry content light level metadata");
        assert_eq!((cll.max_cll, cll.max_fall), (1200, 350));

        let sdr = settings();
        let mut enc = VideoEncoder::create(&sdr_path, &sdr).expect("hevc_videotoolbox SDR");
        for i in 0..4 {
            let surface = enc.surface().unwrap();
            enc.send(surface, i).unwrap();
        }
        enc.finish().unwrap();

        let probed_sdr = crate::probe::probe_video_color_metadata(&sdr_path).unwrap();
        assert_eq!(probed_sdr.mastering_display, None);
        assert_eq!(probed_sdr.content_light_level, None);

        let _ = std::fs::remove_file(&pq_path);
        let _ = std::fs::remove_file(&sdr_path);
    }

    fn semi_transparent_square_rgba(w: u32, h: u32) -> Vec<f32> {
        let mut rgba = vec![0.0f32; (w * h * 4) as usize];
        // Colored square (orange-coral RGB = [0.90, 0.35, 0.20]) at 50% straight alpha in the center
        // over a completely transparent background (0, 0, 0, 0).
        let x0 = w / 4;
        let x1 = 3 * w / 4;
        let y0 = h / 4;
        let y1 = 3 * h / 4;
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = 0.90;
                rgba[idx + 1] = 0.35;
                rgba[idx + 2] = 0.20;
                rgba[idx + 3] = 0.50;
            }
        }
        rgba
    }

    fn opaque_color_bars_rgba(w: u32, h: u32) -> Vec<f32> {
        let colors = [
            [0.85f32, 0.15, 0.15],
            [0.15, 0.80, 0.20],
            [0.15, 0.30, 0.90],
            [0.85, 0.80, 0.20],
        ];
        let mut rgba = vec![0.0f32; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let band = ((x as usize * colors.len()) / w as usize).min(colors.len() - 1);
                let c = colors[band];
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = c[0];
                rgba[idx + 1] = c[1];
                rgba[idx + 2] = c[2];
                rgba[idx + 3] = 1.0;
            }
        }
        rgba
    }

    fn sample_rgba(frame: &DecodedRgbaFrame, x: u32, y: u32) -> [f32; 4] {
        let idx = ((y * frame.width + x) * 4) as usize;
        [
            frame.rgba[idx],
            frame.rgba[idx + 1],
            frame.rgba[idx + 2],
            frame.rgba[idx + 3],
        ]
    }

    #[test]
    fn prores4444_and_webm_vp9_alpha_preserve_straight_alpha_without_dark_halo() {
        let w = 256u32;
        let h = 144u32;
        let rgba = semi_transparent_square_rgba(w, h);
        let cases = [
            (
                "prores4444",
                EncodeCodec::ProRes4444,
                AudioEncodeCodec::PcmS24Le,
                "mov",
            ),
            (
                "vp9_alpha",
                EncodeCodec::WebmVp9Alpha,
                AudioEncodeCodec::Opus,
                "webm",
            ),
        ];
        for (tag, vcodec, acodec, ext) in cases {
            let path = std::env::temp_dir().join(format!(
                "editor-media-alpha-{tag}-{}.{ext}",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&path);
            let mut s = settings();
            s.backend = EncodeBackend::Software;
            s.codec = vcodec;
            s.width = w;
            s.height = h;
            s.bit_rate = 4_000_000;
            s.audio = Some(AudioEncodeSettings {
                codec: acodec,
                sample_rate: 48_000,
                channels: 2,
                bit_rate: 128_000,
            });
            let mut enc =
                VideoEncoder::create_with_alpha_and_hdr(&path, &s, None, AlphaMode::Straight)
                    .unwrap_or_else(|e| panic!("create {tag}: {e:?}"));
            assert!(!enc.uses_hardware_surfaces());
            let samples_per_frame = 48_000usize / 30;
            let mut audio_buf = vec![0.0f32; samples_per_frame * 2];
            for frame_idx in 0..6i64 {
                enc.send_rgba_f32(&rgba, w, h, frame_idx, AlphaMode::Straight)
                    .unwrap_or_else(|e| panic!("send {tag} frame {frame_idx}: {e:?}"));
                for i in 0..samples_per_frame {
                    let t = (frame_idx as usize * samples_per_frame + i) as f32 / 48_000.0;
                    let sample = (t * 440.0 * std::f32::consts::TAU).sin() * 0.25;
                    audio_buf[i * 2] = sample;
                    audio_buf[i * 2 + 1] = sample;
                }
                enc.send_audio(&audio_buf).unwrap();
            }
            let summary = enc.finish().unwrap();
            assert_eq!(summary.frames, 6);
            assert!(summary.bytes > 0);

            let decoded =
                decode_video_frame_rgba(&path, 2).unwrap_or_else(|e| panic!("decode {tag}: {e:?}"));
            assert!(
                decoded.has_alpha,
                "{tag} decoded without alpha ({})",
                decoded.pix_fmt_name
            );
            assert_eq!((decoded.width, decoded.height), (w, h));

            // Center of 50%-alpha colored square: RGB must stay near [0.90, 0.35, 0.20] (NOT halved to 0.45!)
            let center = sample_rgba(&decoded, w / 2, h / 2);
            assert!(
                (center[0] - 0.90).abs() < 0.08
                    && (center[1] - 0.35).abs() < 0.08
                    && (center[2] - 0.20).abs() < 0.08
                    && (center[3] - 0.50).abs() < 0.05,
                "{tag} center pixel drifted (dark halo or alpha error): {center:?}"
            );
            // Edge pixel just inside the square boundary (no dark matte halo!)
            let edge = sample_rgba(&decoded, w / 4 + 2, h / 2);
            assert!(
                (edge[0] - 0.90).abs() < 0.10 && (edge[3] - 0.50).abs() < 0.08,
                "{tag} edge pixel has halo: {edge:?}"
            );
            // Transparent background corner must have alpha near 0
            let bg = sample_rgba(&decoded, 4, 4);
            assert!(bg[3] < 0.03, "{tag} background not transparent: {bg:?}");

            // Audio round-trip check
            let mut adec = crate::audio::AudioDecoder::open(&path).unwrap();
            let mut pcm = vec![0.0f32; 4096 * 2];
            let got = adec.read_stereo_into(&mut pcm).unwrap();
            assert!(got > 0, "{tag} decoded zero audio samples");
            let max_abs = pcm[..got * 2]
                .iter()
                .copied()
                .map(f32::abs)
                .fold(0.0f32, f32::max);
            assert!(max_abs > 0.05, "{tag} audio is silent: max_abs={max_abs}");

            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn dnxhr_profiles_and_av1_roundtrip_encode_and_decode() {
        let w = 256u32;
        let h = 144u32;
        let rgba = opaque_color_bars_rgba(w, h);
        let cases = [
            ("dnxhr_hq", EncodeCodec::DnxHrHq, "mov"),
            ("dnxhr_hqx", EncodeCodec::DnxHrHqx, "mov"),
            ("dnxhr_444", EncodeCodec::DnxHr444, "mov"),
            ("av1_sw", EncodeCodec::Av1, "mp4"),
        ];
        for (tag, vcodec, ext) in cases {
            let path = std::env::temp_dir().join(format!(
                "editor-media-master-{tag}-{}.{ext}",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&path);
            let mut s = settings();
            s.backend = EncodeBackend::Software;
            s.codec = vcodec;
            s.width = w;
            s.height = h;
            s.bit_rate = 3_000_000;
            let mut enc =
                VideoEncoder::create(&path, &s).unwrap_or_else(|e| panic!("create {tag}: {e:?}"));
            for i in 0..4i64 {
                enc.send_rgba_f32(&rgba, w, h, i, AlphaMode::None)
                    .unwrap_or_else(|e| panic!("send {tag} frame {i}: {e:?}"));
            }
            let summary = enc.finish().unwrap();
            assert_eq!(summary.frames, 4);
            assert!(summary.bytes > 0);

            let probed = crate::probe::probe_media(&path).unwrap();
            assert_eq!((probed.width, probed.height), (w, h));
            let decoded =
                decode_video_frame_rgba(&path, 1).unwrap_or_else(|e| panic!("decode {tag}: {e:?}"));
            assert_eq!((decoded.width, decoded.height), (w, h));

            // Check first (red) and third (blue) vertical bars survive accurately
            let red_bar = sample_rgba(&decoded, w / 8, h / 2);
            assert!(
                red_bar[0] > 0.72 && red_bar[1] < 0.28 && red_bar[2] < 0.28,
                "{tag} red bar color mismatch: {red_bar:?}"
            );
            let blue_bar = sample_rgba(&decoded, (5 * w) / 8, h / 2);
            assert!(
                blue_bar[2] > 0.75 && blue_bar[0] < 0.28,
                "{tag} blue bar color mismatch: {blue_bar:?}"
            );
            let _ = std::fs::remove_file(&path);
        }
    }
}
