use super::{Backend, DecodeError, HwSurface, VideoDecoder, av_error, plain_error};
use editor_ffmpeg_sys as ff;
use std::ffi::c_void;
use std::ptr;

/// Two 64x64 frames of the testsrc2 test clip in HEVC Main 10, as the editor's own exporter writes them (1.8 KB).
const WARMUP_CLIP: &[u8] = include_bytes!("../assets/decode-warmup.mp4");

/// Decodes one frame of a tiny clip with VideoToolbox, once per process, so the first clip a user opens does not pay
/// for starting the hardware decoder: in the app on an M4, a 4K HEVC first frame took 147 ms in a process that had not
/// decoded yet and 73 ms after one decode had run. The clip goes through a temporary file, removed at once.
pub fn prewarm_hardware_decoder() -> Result<(), DecodeError> {
    static RAN: std::sync::Once = std::sync::Once::new();
    let mut result = Ok(());
    RAN.call_once(|| {
        let path =
            std::env::temp_dir().join(format!("editor-decode-warmup-{}.mp4", std::process::id()));
        result = std::fs::write(&path, WARMUP_CLIP)
            .map_err(|e| plain_error("prewarm", e.to_string()))
            .and_then(|()| VideoDecoder::open(&path, Backend::VideoToolbox))
            .and_then(|mut decoder| decoder.next_frame().map(drop));
        let _ = std::fs::remove_file(&path);
    });
    result
}

impl HwSurface {
    pub fn cv_pixel_buffer(&self) -> *mut c_void {
        // SAFETY: self.frame is a valid VIDEOTOOLBOX frame for as long as self lives.
        unsafe { (*self.frame).data[3] as *mut c_void }
    }
}

unsafe extern "C" fn pick_videotoolbox(
    _ctx: *mut ff::AVCodecContext,
    formats: *const ff::AVPixelFormat::Type,
) -> ff::AVPixelFormat::Type {
    let mut p = formats;
    // SAFETY: FFmpeg passes a list terminated by AV_PIX_FMT_NONE.
    unsafe {
        while *p != ff::AVPixelFormat::AV_PIX_FMT_NONE {
            if *p == ff::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX {
                return *p;
            }
            p = p.add(1);
        }
    }
    ff::AVPixelFormat::AV_PIX_FMT_NONE
}

/// Configures `codec` for VideoToolbox hardware decoding.
///
/// # Safety
/// `codec` must be a freshly allocated, unopened `AVCodecContext`.
pub(super) unsafe fn configure_hw_decoder(
    codec: *mut ff::AVCodecContext,
    backend: Backend,
    _max_held_surfaces: usize,
) -> Result<(), DecodeError> {
    let Backend::VideoToolbox = backend;
    // SAFETY: `codec` is a valid unopened FFmpeg codec context.
    unsafe {
        (*codec).thread_count = 1;
        let mut device: *mut ff::AVBufferRef = ptr::null_mut();
        let r = ff::av_hwdevice_ctx_create(
            &mut device,
            ff::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
            ptr::null(),
            ptr::null_mut(),
            0,
        );
        if r < 0 {
            return Err(av_error("av_hwdevice_ctx_create(videotoolbox)", r));
        }
        (*codec).hw_device_ctx = device;
        (*codec).get_format = Some(pick_videotoolbox);
    }
    Ok(())
}
