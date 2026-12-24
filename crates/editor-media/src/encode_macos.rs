use super::{
    EncodeBackend, EncodeCodec, EncodeSettings, EncoderSurface, Error, HwEncoderSpec, err, plain,
};
use editor_ffmpeg_sys as ff;
use std::ffi::c_void;
use std::ptr;

unsafe extern "C" {
    // libavutil/hwcontext_videotoolbox.h: tags a CVPixelBuffer with the frame's primaries, transfer and matrix.
    fn av_vt_pixbuf_set_attachments(
        log_ctx: *mut c_void,
        pixbuf: *mut c_void,
        src: *const ff::AVFrame,
    ) -> std::ffi::c_int;
}

impl EncoderSurface {
    pub fn cv_pixel_buffer(&self) -> *mut c_void {
        // SAFETY: a VIDEOTOOLBOX frame from av_hwframe_get_buffer keeps its buffer in data[3].
        unsafe { (*self.frame).data[3] as *mut c_void }
    }
}

/// Returns the `CVPixelBufferRef` stored in a VideoToolbox `AVFrame`.
///
/// # Safety
/// `frame` must be a valid VideoToolbox `AVFrame`.
pub(super) unsafe fn encoder_surface_raw(frame: *mut ff::AVFrame) -> *mut c_void {
    // SAFETY: VideoToolbox frames store their CVPixelBufferRef in data[3].
    unsafe { (*frame).data[3] as *mut c_void }
}

/// For ProRes 4444 on macOS with VideoToolbox, try hardware `prores_videotoolbox` first and fall back to `prores_ks`.
pub(super) fn should_retry_with_software(settings: &EncodeSettings) -> bool {
    matches!(settings.backend, EncodeBackend::VideoToolbox)
        && settings.codec == EncodeCodec::ProRes4444
}

/// Selects a macOS VideoToolbox encoder for `(backend, codec)`, or returns `Ok(None)` for software codecs.
pub(super) fn select_hw_encoder(
    backend: &EncodeBackend,
    codec: EncodeCodec,
) -> Result<Option<HwEncoderSpec>, Error> {
    match (backend, codec) {
        (EncodeBackend::VideoToolbox, EncodeCodec::HevcMain10) => Ok(Some((
            "hevc_videotoolbox",
            Some(ff::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX),
            ff::AVPixelFormat::AV_PIX_FMT_P010LE,
        ))),
        (EncodeBackend::VideoToolbox, EncodeCodec::H264Nv12) => Ok(Some((
            "h264_videotoolbox",
            Some(ff::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX),
            ff::AVPixelFormat::AV_PIX_FMT_NV12,
        ))),
        (EncodeBackend::VideoToolbox, EncodeCodec::ProRes422 | EncodeCodec::ProRes422Hq) => {
            Ok(Some((
                "prores_videotoolbox",
                Some(ff::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX),
                ff::AVPixelFormat::AV_PIX_FMT_P210LE,
            )))
        }
        (EncodeBackend::VideoToolbox, EncodeCodec::ProRes4444) => Ok(Some((
            "prores_videotoolbox",
            None,
            ff::AVPixelFormat::AV_PIX_FMT_BGRA,
        ))),
        _ => Ok(None),
    }
}

/// Allocates a VideoToolbox hardware device context for `backend`.
///
/// # Safety
/// Caller owns the returned `AVBufferRef` and must release it with `av_buffer_unref`.
pub(super) unsafe fn create_hw_device_ctx(
    backend: &EncodeBackend,
) -> Result<*mut ff::AVBufferRef, Error> {
    match backend {
        EncodeBackend::VideoToolbox => {
            let mut device: *mut ff::AVBufferRef = ptr::null_mut();
            // SAFETY: allocates a fresh VideoToolbox hardware device context.
            let r = unsafe {
                ff::av_hwdevice_ctx_create(
                    &mut device,
                    ff::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                    ptr::null(),
                    ptr::null_mut(),
                    0,
                )
            };
            if r < 0 {
                return Err(err("av_hwdevice_ctx_create(videotoolbox)", r));
            }
            Ok(device)
        }
        EncodeBackend::Software => Err(plain(
            "create",
            "hardware pixel format requires a hardware backend",
        )),
    }
}

/// Applies macOS encoder-specific parameters before `avcodec_open2` (e.g. explicit H.264 level on
/// `AVCodecContext` for VideoToolbox).
///
/// # Safety
/// `codec` must be a freshly allocated, unopened `AVCodecContext`.
pub(super) unsafe fn configure_codec_context(
    codec: *mut ff::AVCodecContext,
    settings: &EncodeSettings,
    encoder_name: &str,
) {
    if settings.codec == EncodeCodec::H264Nv12 {
        let level = super::io::h264_level(
            settings.width,
            settings.height,
            settings.frame_rate,
            settings.bit_rate,
        );
        // SAFETY: `codec` is an unopened `AVCodecContext` owned by the caller.
        unsafe {
            (*codec).level = level;
            if encoder_name == "h264_videotoolbox" && !(*codec).priv_data.is_null() && level <= 52 {
                ff::av_opt_set(
                    (*codec).priv_data,
                    c"level".as_ptr(),
                    super::io::h264_level_cstr(level).as_ptr(),
                    0,
                );
            }
        }
    }
}

/// Tags HDR PQ/HLG VideoToolbox pixel buffers with their colour attachments before encoding.
///
/// # Safety
/// `codec` and `frame` must be live FFmpeg VideoToolbox objects.
pub(super) unsafe fn prepare_hw_frame(
    codec: *mut ff::AVCodecContext,
    frame: *mut ff::AVFrame,
) -> Result<(), Error> {
    // VideoToolbox fails every HLG frame (-12902) whose pixel buffer does not carry its colour, PQ or
    // not; SDR buffers stay untagged, as they always were.
    // SAFETY: `frame` is a live VideoToolbox hardware frame with `data[3]` holding its CVPixelBufferRef.
    unsafe {
        if matches!(
            (*frame).color_trc,
            ff::AVColorTransferCharacteristic::AVCOL_TRC_SMPTE2084
                | ff::AVColorTransferCharacteristic::AVCOL_TRC_ARIB_STD_B67
        ) {
            let r = av_vt_pixbuf_set_attachments(codec.cast(), (*frame).data[3].cast(), frame);
            if r < 0 {
                return Err(err("av_vt_pixbuf_set_attachments", r));
            }
        }
    }
    Ok(())
}
