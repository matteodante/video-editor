use super::{EncodeBackend, EncodeCodec, EncodeSettings, Error, HwEncoderSpec, plain};
use editor_ffmpeg_sys as ff;
use std::ffi::c_void;

/// Returns the generic hardware surface pointer stored in `data[3]`.
///
/// # Safety
/// `frame` must be a valid `AVFrame`.
pub(super) unsafe fn encoder_surface_raw(frame: *mut ff::AVFrame) -> *mut c_void {
    // SAFETY: caller ensures `frame` is valid.
    unsafe { (*frame).data[3] as *mut c_void }
}

pub(super) fn should_retry_with_software(_settings: &EncodeSettings) -> bool {
    false
}

pub(super) fn select_hw_encoder(
    backend: &EncodeBackend,
    codec: EncodeCodec,
) -> Result<Option<HwEncoderSpec>, Error> {
    match (backend, codec) {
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

/// # Safety
/// Hardware surface encoding is unsupported on this target.
pub(super) unsafe fn create_hw_device_ctx(
    _backend: &EncodeBackend,
) -> Result<*mut ff::AVBufferRef, Error> {
    Err(plain(
        "create",
        "hardware pixel format requires a hardware backend",
    ))
}

/// Platform-specific codec configuration outcome captured before `avcodec_open2`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PlatformCodecSetup;

/// Applies platform-specific private options before `avcodec_open2` (none on generic targets).
///
/// # Safety
/// `codec` must be a freshly allocated, unopened `AVCodecContext`.
pub(super) unsafe fn configure_codec_context(
    _codec: *mut ff::AVCodecContext,
    _settings: &EncodeSettings,
    _encoder_name: &str,
) -> PlatformCodecSetup {
    PlatformCodecSetup
}

/// No post-open DTS compensation is needed on generic targets.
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

/// # Safety
/// `codec` and `frame` must be live FFmpeg objects.
pub(super) unsafe fn prepare_hw_frame(
    _codec: *mut ff::AVCodecContext,
    _frame: *mut ff::AVFrame,
) -> Result<(), Error> {
    Ok(())
}
