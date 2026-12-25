use super::{EncodeBackend, EncodeCodec, EncodeSettings, Error, HwEncoderSpec, plain};
use editor_ffmpeg_sys as ff;
use std::ffi::c_void;

/// Returns a pointer to `data[0]` (`ID3D11Texture2D`) followed by `data[1]` (array slice).
///
/// # Safety
/// `frame` must be a valid D3D11 `AVFrame`.
pub(super) unsafe fn encoder_surface_raw(frame: *mut ff::AVFrame) -> *mut c_void {
    // SAFETY: D3D11 frames store ID3D11Texture2D in data[0] and the slice index in data[1].
    unsafe { (*frame).data.as_ptr() as *mut c_void }
}

/// For AV1 on Windows with NVENC, try hardware `av1_nvenc` first and fall back cleanly to `libsvtav1` software.
pub(super) fn should_retry_with_software(settings: &EncodeSettings) -> bool {
    matches!(settings.backend, EncodeBackend::Nvenc(_)) && settings.codec == EncodeCodec::Av1
}

/// Selects a Windows NVENC hardware encoder for `(backend, codec)`, or returns `Ok(None)` for software codecs.
pub(super) fn select_hw_encoder(
    backend: &EncodeBackend,
    codec: EncodeCodec,
) -> Result<Option<HwEncoderSpec>, Error> {
    match (backend, codec) {
        (EncodeBackend::Nvenc(_), EncodeCodec::HevcMain10) => Ok(Some((
            "hevc_nvenc",
            Some(ff::AVPixelFormat::AV_PIX_FMT_D3D11),
            ff::AVPixelFormat::AV_PIX_FMT_P010LE,
        ))),
        (EncodeBackend::Nvenc(_), EncodeCodec::H264Nv12) => Ok(Some((
            "h264_nvenc",
            Some(ff::AVPixelFormat::AV_PIX_FMT_D3D11),
            ff::AVPixelFormat::AV_PIX_FMT_NV12,
        ))),
        (EncodeBackend::Nvenc(_), EncodeCodec::Av1) => Ok(Some((
            "av1_nvenc",
            Some(ff::AVPixelFormat::AV_PIX_FMT_D3D11),
            ff::AVPixelFormat::AV_PIX_FMT_NV12,
        ))),
        (EncodeBackend::Nvenc(_), EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq) => Err(plain(
            "create",
            "Apple ProRes hardware encode is only available on macOS",
        )),
        (
            EncodeBackend::VideoToolbox,
            EncodeCodec::HevcMain10
            | EncodeCodec::H264Nv12
            | EncodeCodec::ProRes422
            | EncodeCodec::ProRes422Hq
            | EncodeCodec::ProRes4444,
        ) => Err(plain(
            "create",
            "VideoToolbox hardware encode is only available on macOS",
        )),
        _ => Ok(None),
    }
}

/// Allocates a D3D11VA hardware device context on the shared engine device for NVENC.
///
/// # Safety
/// Caller owns the returned `AVBufferRef` and must release it with `av_buffer_unref`.
pub(super) unsafe fn create_hw_device_ctx(
    backend: &EncodeBackend,
) -> Result<*mut ff::AVBufferRef, Error> {
    match backend {
        EncodeBackend::Nvenc(shared) => {
            // SAFETY: `shared` holds a valid COM reference to the multithread-protected D3D11 device.
            unsafe { crate::decode::d3d11_device_context(shared.clone()) }
        }
        EncodeBackend::VideoToolbox => Err(plain(
            "create",
            "VideoToolbox hardware encode is only available on macOS",
        )),
        EncodeBackend::Software => Err(plain(
            "create",
            "hardware pixel format requires a hardware backend",
        )),
    }
}

/// Platform-specific codec configuration outcome captured before `avcodec_open2`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PlatformCodecSetup;

/// Applies Windows encoder-specific private options before `avcodec_open2` (explicit `h264_nvenc`
/// private `level` option matching `(*codec).level`).
///
/// # Safety
/// `codec` must be a freshly allocated, unopened `AVCodecContext`.
pub(super) unsafe fn configure_codec_context(
    codec: *mut ff::AVCodecContext,
    settings: &EncodeSettings,
    encoder_name: &str,
) -> PlatformCodecSetup {
    if settings.codec == EncodeCodec::H264Nv12 && encoder_name == "h264_nvenc" {
        // SAFETY: `codec` is an unopened `AVCodecContext` owned by the caller.
        unsafe {
            let _ = super::io::set_priv_opt(
                codec,
                c"level",
                super::io::h264_level_cstr((*codec).level),
            );
        }
    }
    PlatformCodecSetup
}

/// No post-open DTS compensation is needed on Windows NVENC.
///
/// # Safety
/// `codec` must be an opened `AVCodecContext`.
pub(super) unsafe fn post_open_video_dts_shift(
    _codec: *mut ff::AVCodecContext,
    _settings: &EncodeSettings,
    _encoder_name: &str,
    _setup: PlatformCodecSetup,
) -> i64 {
    0
}

/// No per-frame platform attachment hook is needed on Windows NVENC.
///
/// # Safety
/// `codec` and `frame` must be live FFmpeg objects.
pub(super) unsafe fn prepare_hw_frame(
    _codec: *mut ff::AVCodecContext,
    _frame: *mut ff::AVFrame,
) -> Result<(), Error> {
    Ok(())
}
