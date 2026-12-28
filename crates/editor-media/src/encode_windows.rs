use super::plan::{CandidateMode, EncoderCandidate, GpuVendor, windows_encoder_candidates};
use super::{EncodeBackend, EncodeCodec, EncodeSettings, Error, plain};
use editor_ffmpeg_sys as ff;
use editor_types::Transfer;
use std::ffi::c_void;

/// Returns a pointer to `data[0]` (`ID3D11Texture2D`) followed by `data[1]` (array slice).
///
/// # Safety
/// `frame` must be a valid D3D11 `AVFrame`.
pub(super) unsafe fn encoder_surface_raw(frame: *mut ff::AVFrame) -> *mut c_void {
    // SAFETY: D3D11 frames store ID3D11Texture2D in data[0] and the slice index in data[1].
    unsafe { (*frame).data.as_ptr() as *mut c_void }
}

/// Plans the ordered Windows encoder fallback chain (NVENC / AMF D3D11 zero-copy, MediaFoundation
/// hardware/software MFT, and compiled software codecs).
pub(super) fn encoder_candidates(
    settings: &EncodeSettings,
) -> Result<Vec<EncoderCandidate>, Error> {
    let is_hdr = matches!(settings.color.transfer, Transfer::Pq | Transfer::Hlg);
    match &settings.backend {
        EncodeBackend::WindowsAuto { vendor, .. } => {
            windows_encoder_candidates(*vendor, settings.codec, is_hdr, true, true)
        }
        EncodeBackend::Nvenc(_) => {
            let allow_cpu = settings.codec == EncodeCodec::Av1;
            windows_encoder_candidates(GpuVendor::Nvidia, settings.codec, is_hdr, true, allow_cpu)
        }
        EncodeBackend::Software => {
            windows_encoder_candidates(GpuVendor::Unknown, settings.codec, is_hdr, false, true)
        }
        EncodeBackend::VideoToolbox => Err(plain(
            "create",
            "VideoToolbox hardware encode is only available on macOS",
        )),
    }
}

/// Allocates a D3D11VA hardware device context on the shared engine device for NVENC/AMF.
///
/// # Safety
/// Caller owns the returned `AVBufferRef` and must release it with `av_buffer_unref`.
pub(super) unsafe fn create_hw_device_ctx(
    backend: &EncodeBackend,
) -> Result<*mut ff::AVBufferRef, Error> {
    match backend {
        EncodeBackend::Nvenc(shared) | EncodeBackend::WindowsAuto { device: shared, .. } => {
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

/// Applies Windows encoder-specific options before `avcodec_open2`:
/// - `h264_nvenc`: private `level` option matching `(*codec).level`.
/// - `h264_amf` / `hevc_amf`: disables B-frames (`max_b_frames = 0`) for broad Radeon GPU
///   compatibility and sets `profile=main10` for 10-bit `hevc_amf`.
/// - `h264_mf` / `hevc_mf`: configures `hw_encoding=1|0`, disables B-frames (many MFTs reject
///   `AVEncMPVDefaultBPictureCount`), and selects 8-bit `AV_PROFILE_HEVC_MAIN` for `hevc_mf`.
///
/// # Safety
/// `codec` must be a freshly allocated, unopened `AVCodecContext`.
pub(super) unsafe fn configure_codec_context(
    codec: *mut ff::AVCodecContext,
    settings: &EncodeSettings,
    candidate: EncoderCandidate,
) -> PlatformCodecSetup {
    // SAFETY: `codec` is an unopened `AVCodecContext` owned by the caller.
    unsafe {
        match candidate.name {
            "h264_nvenc" if settings.codec == EncodeCodec::H264Nv12 => {
                let _ = super::io::set_priv_opt(
                    codec,
                    c"level",
                    super::io::h264_level_cstr((*codec).level),
                );
            }
            "h264_amf" => {
                (*codec).max_b_frames = 0;
            }
            "hevc_amf" => {
                (*codec).max_b_frames = 0;
                let _ = super::io::set_priv_opt(codec, c"profile", c"main10");
            }
            "h264_mf" => {
                (*codec).max_b_frames = 0;
                let hw = match candidate.mode {
                    CandidateMode::MediaFoundationHw => c"1",
                    CandidateMode::MediaFoundationSw | CandidateMode::Default => c"0",
                };
                let _ = super::io::set_priv_opt(codec, c"hw_encoding", hw);
            }
            "hevc_mf" => {
                (*codec).profile = ff::AV_PROFILE_HEVC_MAIN as i32;
                (*codec).max_b_frames = 0;
                let hw = match candidate.mode {
                    CandidateMode::MediaFoundationHw => c"1",
                    CandidateMode::MediaFoundationSw | CandidateMode::Default => c"0",
                };
                let _ = super::io::set_priv_opt(codec, c"hw_encoding", hw);
            }
            _ => {}
        }
    }
    PlatformCodecSetup
}

/// No post-open DTS compensation is needed on Windows encoders.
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

/// No per-frame platform attachment hook is needed on Windows encoders.
///
/// # Safety
/// `codec` and `frame` must be live FFmpeg objects.
pub(super) unsafe fn prepare_hw_frame(
    _codec: *mut ff::AVCodecContext,
    _frame: *mut ff::AVFrame,
) -> Result<(), Error> {
    Ok(())
}
