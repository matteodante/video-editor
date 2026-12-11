use super::{Backend, DecodeError, HELD_OUTSIDE_THE_DECODER, av_error, plain_error};
use editor_ffmpeg_sys as ff;
use std::ffi::c_void;
use std::ptr;

#[derive(Debug, PartialEq, Eq)]
pub struct D3d11Device(ptr::NonNull<c_void>);

#[repr(C)]
struct ComTable {
    query_interface: unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

impl D3d11Device {
    pub fn try_take(device: impl editor_types::NativeDecoderDevice) -> Result<Self, DecodeError> {
        ptr::NonNull::new(device.into_raw())
            .map(Self)
            .ok_or_else(|| plain_error("D3d11Device::try_take", "null D3D11 device pointer"))
    }

    fn table(&self) -> &ComTable {
        // SAFETY: a COM object starts with the pointer to its table of functions, which outlives every reference
        unsafe { &**(self.0.as_ptr() as *const *const ComTable) }
    }

    /// The device's pointer, with this value's reference, for FFmpeg to take.
    fn into_raw(self) -> *mut c_void {
        let raw = self.0.as_ptr();
        std::mem::forget(self);
        raw
    }
}

impl Clone for D3d11Device {
    fn clone(&self) -> Self {
        // SAFETY: the object is alive while `self` holds its reference
        unsafe { (self.table().add_ref)(self.0.as_ptr()) };
        Self(self.0)
    }
}

impl Drop for D3d11Device {
    fn drop(&mut self) {
        // SAFETY: gives back the reference `self` holds
        unsafe { (self.table().release)(self.0.as_ptr()) };
    }
}

// SAFETY: a COM pointer to a multithread-protected D3D11 device, only handed to FFmpeg.
unsafe impl Send for D3d11Device {}
unsafe impl Sync for D3d11Device {}

/// The head of FFmpeg 9.0.2's `AVD3D11VADeviceContext` (libavutil/hwcontext_d3d11va.h), whose first field is the
/// device: only that field is written, before `av_hwdevice_ctx_init` fills the rest (the immediate context, the video
/// device and context, the default lock).
#[repr(C)]
struct D3d11DeviceContextHead {
    device: *mut c_void,
}

/// An FFmpeg D3D11VA device context on the engine's D3D11 device. FFmpeg takes `shared`'s reference and releases it
/// with the context.
///
/// # Safety
/// `shared` is a D3D11 device.
pub(crate) unsafe fn d3d11_device_context(
    shared: D3d11Device,
) -> Result<*mut ff::AVBufferRef, DecodeError> {
    // SAFETY: a fresh context; its hwctx is FFmpeg 9.0.2's AVD3D11VADeviceContext, whose first field is the device
    unsafe {
        let mut device = ff::av_hwdevice_ctx_alloc(ff::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
        if device.is_null() {
            return Err(plain_error(
                "av_hwdevice_ctx_alloc(d3d11va)",
                "out of memory",
            ));
        }
        let context = (*device).data as *mut ff::AVHWDeviceContext;
        (*((*context).hwctx as *mut D3d11DeviceContextHead)).device = shared.into_raw();
        let r = ff::av_hwdevice_ctx_init(device);
        if r < 0 {
            ff::av_buffer_unref(&mut device);
            return Err(av_error("av_hwdevice_ctx_init(d3d11va)", r));
        }
        Ok(device)
    }
}

unsafe extern "C" fn pick_d3d11(
    _ctx: *mut ff::AVCodecContext,
    formats: *const ff::AVPixelFormat::Type,
) -> ff::AVPixelFormat::Type {
    let mut p = formats;
    // SAFETY: FFmpeg passes a list terminated by AV_PIX_FMT_NONE.
    unsafe {
        while *p != ff::AVPixelFormat::AV_PIX_FMT_NONE {
            if *p == ff::AVPixelFormat::AV_PIX_FMT_D3D11 {
                return *p;
            }
            p = p.add(1);
        }
    }
    ff::AVPixelFormat::AV_PIX_FMT_NONE
}

/// Configures `codec` for D3D11VA hardware decoding on Windows.
///
/// # Safety
/// `codec` must be a freshly allocated, unopened `AVCodecContext`.
pub(super) unsafe fn configure_hw_decoder(
    codec: *mut ff::AVCodecContext,
    backend: Backend,
    max_held_surfaces: usize,
) -> Result<(), DecodeError> {
    match backend {
        Backend::D3d11(shared) => {
            // SAFETY: `codec` is a valid unopened FFmpeg codec context.
            unsafe {
                (*codec).thread_count = 1;
                (*codec).hw_device_ctx = d3d11_device_context(shared)?;
                (*codec).get_format = Some(pick_d3d11);
                // D3D11VA decodes into a pool of surfaces fixed now: room for the frames a caller holds besides
                // the decoder's own references.
                (*codec).extra_hw_frames = max_held_surfaces.min(HELD_OUTSIDE_THE_DECODER) as i32;
            }
            Ok(())
        }
        Backend::VideoToolbox => Err(plain_error(
            "av_hwdevice_ctx_create(videotoolbox)",
            "VideoToolbox hardware decode is only available on macOS",
        )),
    }
}
