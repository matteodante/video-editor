use super::{Backend, DecodeError, plain_error};
use editor_ffmpeg_sys as ff;

/// Configures `codec` for hardware decoding on platforms without VideoToolbox or D3D11VA.
///
/// # Safety
/// `codec` must be a freshly allocated, unopened `AVCodecContext`.
pub(super) unsafe fn configure_hw_decoder(
    _codec: *mut ff::AVCodecContext,
    backend: Backend,
    _max_held_surfaces: usize,
) -> Result<(), DecodeError> {
    let Backend::VideoToolbox = backend;
    Err(plain_error(
        "av_hwdevice_ctx_create(videotoolbox)",
        "VideoToolbox hardware decode is only available on macOS",
    ))
}
