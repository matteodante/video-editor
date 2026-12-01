//! macOS: VideoToolbox's `CVPixelBuffer`s as Metal textures on the engine's own `MTLDevice`, through a
//! `CVMetalTextureCache` (Master Plan v8, section 4.3). The textures alias the IOSurface the decoder wrote: no copy.

use super::{FrameLease, ImportError, ImportPath, Plane, Planes};
use editor_types::{FrameInfo, PixelFormat};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString};
use objc2_core_video::{
    CVMetalTexture, CVMetalTextureCache, CVMetalTextureGetTexture, CVPixelBuffer,
    CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
    CVPixelBufferGetHeightOfPlane, CVPixelBufferGetIOSurface, CVPixelBufferGetPixelFormatType,
    CVPixelBufferGetPlaneCount, CVPixelBufferGetWidthOfPlane, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVMetalTextureUsage, kCVReturnSuccess,
};
use objc2_metal::{MTLDevice, MTLPixelFormat, MTLTextureType};
use std::any::Any;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use wgpu_hal::api::Metal;

/// A CoreVideo object held for the GPU: CoreVideo's types may be retained and released from any thread.
struct Held<T: ?Sized>(#[allow(dead_code)] CFRetained<T>);
// SAFETY: CVMetalTexture and CVMetalTextureCache are documented thread-safe CF types; we only release them.
unsafe impl<T: ?Sized> Send for Held<T> {}
unsafe impl<T: ?Sized> Sync for Held<T> {}

const fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}
/// `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange` / `...FullRange`.
pub const NV12_VIDEO: u32 = fourcc(b"420v");
pub const NV12_FULL: u32 = fourcc(b"420f");
/// `kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange` / `...FullRange`.
pub const P010_VIDEO: u32 = fourcc(b"x420");
pub const P010_FULL: u32 = fourcc(b"xf20");
/// `kCVPixelFormatType_422YpCbCr10BiPlanarVideoRange` / `...FullRange`.
pub const P210_VIDEO: u32 = fourcc(b"x422");
pub const P210_FULL: u32 = fourcc(b"xf22");

/// What a pixel buffer really is, read from CoreVideo (not from what the decoder said).
#[derive(Clone, Debug)]
pub struct PixelBufferInfo {
    pub fourcc: String,
    pub iosurface_backed: bool,
    /// Width, height and bytes per row of each plane.
    pub planes: Vec<(usize, usize, usize)>,
}

/// Reads a pixel buffer's real layout.
///
/// # Safety
/// `pixel_buffer` is a valid `CVPixelBufferRef` for the duration of the call.
pub unsafe fn describe(pixel_buffer: *mut c_void) -> PixelBufferInfo {
    let pb = unsafe { &*(pixel_buffer as *const CVPixelBuffer) };
    let code = CVPixelBufferGetPixelFormatType(pb);
    let planes = (0..CVPixelBufferGetPlaneCount(pb))
        .map(|p| {
            (
                CVPixelBufferGetWidthOfPlane(pb, p),
                CVPixelBufferGetHeightOfPlane(pb, p),
                CVPixelBufferGetBytesPerRowOfPlane(pb, p),
            )
        })
        .collect();
    PixelBufferInfo {
        fourcc: String::from_utf8_lossy(&code.to_be_bytes()).into_owned(),
        iosurface_backed: CVPixelBufferGetIOSurface(Some(pb)).is_some(),
        planes,
    }
}

/// The two planes as the CPU sees them in the locked buffer, rows packed tight (`width * bytes per texel`): what the
/// GPU textures must hold byte for byte. For checks, not for the render path.
///
/// # Safety
/// `pixel_buffer` is a valid `CVPixelBufferRef` for the duration of the call.
pub unsafe fn read_planes(
    pixel_buffer: *mut c_void,
    format: PixelFormat,
) -> Result<[Vec<u8>; 2], ImportError> {
    let pb = unsafe { &*(pixel_buffer as *const CVPixelBuffer) };
    let lock = unsafe { CVPixelBufferLockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly) };
    if lock != kCVReturnSuccess {
        return Err(ImportError(format!(
            "CVPixelBufferLockBaseAddress returned {lock}"
        )));
    }
    let sample = format.bytes_per_sample() as usize;
    let mut out: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
    for (plane, dst) in out.iter_mut().enumerate() {
        let width = CVPixelBufferGetWidthOfPlane(pb, plane);
        let height = CVPixelBufferGetHeightOfPlane(pb, plane);
        let stride = CVPixelBufferGetBytesPerRowOfPlane(pb, plane);
        let base = CVPixelBufferGetBaseAddressOfPlane(pb, plane) as *const u8;
        // Luma has one sample per texel, the CbCr plane two.
        let row = width * sample * (plane + 1);
        dst.reserve(row * height);
        for y in 0..height {
            // SAFETY: the buffer is locked, and each row lies inside the plane (row <= stride).
            dst.extend_from_slice(unsafe { std::slice::from_raw_parts(base.add(y * stride), row) });
        }
    }
    unsafe { CVPixelBufferUnlockBaseAddress(pb, CVPixelBufferLockFlags::ReadOnly) };
    Ok(out)
}

/// The memory the engine's Metal device has allocated now (`MTLDevice.currentAllocatedSize`: its textures and
/// buffers), the nearest macOS gives to a process's video memory on unified memory; `None` off Metal.
pub fn device_allocated_bytes(device: &wgpu::Device) -> Option<u64> {
    // SAFETY: the raw device is only read.
    let hal = unsafe { device.as_hal::<Metal>() }?;
    Some(hal.raw_device().currentAllocatedSize() as u64)
}

/// Imports `CVPixelBuffer`s into the engine's device. One per device; it keeps CoreVideo's texture cache.
pub struct CoreVideoImporter {
    cache: Held<CVMetalTextureCache>,
    /// Textures the GPU may render into (an encoder's buffers), not only read (a decoder's).
    writable: bool,
}

impl CoreVideoImporter {
    /// For decoded frames: read-only textures.
    pub fn new(device: &wgpu::Device) -> Result<Self, ImportError> {
        Self::with_usage(device, false)
    }

    /// For an encoder's empty buffers: textures the GPU renders the frame into (Gate A4).
    pub fn new_writable(device: &wgpu::Device) -> Result<Self, ImportError> {
        Self::with_usage(device, true)
    }

    fn with_usage(device: &wgpu::Device, writable: bool) -> Result<Self, ImportError> {
        // SAFETY: the raw device is only used to make textures that come back to this same wgpu device.
        let hal = unsafe { device.as_hal::<Metal>() }
            .ok_or_else(|| ImportError("the wgpu device is not Metal".into()))?;
        // MTLTextureUsage: ShaderRead (1), plus RenderTarget (4) for an encoder's buffers.
        let usage = CFNumber::new_i32(if writable { 1 | 4 } else { 1 });
        // SAFETY: a documented CoreVideo key valued with a CFNumber of MTLTextureUsage bits.
        let key = unsafe { kCVMetalTextureUsage };
        let attributes = CFDictionary::<CFString, CFNumber>::from_slices(&[key], &[&usage]);
        let mut out: *mut CVMetalTextureCache = ptr::null_mut();
        let r = unsafe {
            CVMetalTextureCache::create(
                None,
                None,
                hal.raw_device(),
                Some(attributes.as_opaque()),
                NonNull::from(&mut out),
            )
        };
        let out = NonNull::new(out).filter(|_| r == kCVReturnSuccess);
        let cache =
            out.ok_or_else(|| ImportError(format!("CVMetalTextureCacheCreate returned {r}")))?;
        // SAFETY: Create returns a +1 reference.
        Ok(Self {
            cache: Held(unsafe { CFRetained::from_raw(cache) }),
            writable,
        })
    }

    /// Lets CoreVideo recycle textures whose buffers are gone; called now and then (each few dozen frames).
    pub fn flush(&self) {
        self.cache.0.flush(0);
    }

    /// [`Self::import`] for a surface that owns its buffer: the safe form, which every caller outside the gates uses.
    pub fn import_surface<S: editor_types::NativeSurface>(
        &self,
        device: &wgpu::Device,
        surface: S,
        info: FrameInfo,
    ) -> Result<FrameLease, ImportError> {
        let raw = surface.raw();
        // SAFETY: NativeSurface promises `raw` is valid while `surface` lives, and the lease keeps `surface`.
        unsafe { self.import(device, raw, info, Box::new(surface)) }
    }

    /// Wraps the buffer's planes as textures. `keep_alive` is what owns the buffer (the decoder's frame); the
    /// returned lease holds it until the GPU work submitted after this is complete (see [`FrameLease::retire`]).
    ///
    /// # Safety
    /// `pixel_buffer` is the `CVPixelBufferRef` that `keep_alive` keeps valid.
    pub unsafe fn import(
        &self,
        device: &wgpu::Device,
        pixel_buffer: *mut c_void,
        info: FrameInfo,
        keep_alive: Box<dyn Any + Send>,
    ) -> Result<FrameLease, ImportError> {
        let pb = unsafe { &*(pixel_buffer as *const CVPixelBuffer) };
        let code = CVPixelBufferGetPixelFormatType(pb);
        // Read: normalized views, sampled. Written (an encoder's buffer): unsigned-integer views of the same planes,
        // which every backend can render into (wgpu 30 does not render into R16Unorm on Metal), carrying the codes as
        // stored (P010: the 10-bit code << 6) with no normalization.
        let (luma, chroma) = match (info.format, code, self.writable) {
            (PixelFormat::Nv12, NV12_VIDEO | NV12_FULL, false) => (
                (MTLPixelFormat::R8Unorm, wgpu::TextureFormat::R8Unorm),
                (MTLPixelFormat::RG8Unorm, wgpu::TextureFormat::Rg8Unorm),
            ),
            (PixelFormat::P010, P010_VIDEO | P010_FULL, false)
            | (PixelFormat::P210, P210_VIDEO | P210_FULL, false) => (
                (MTLPixelFormat::R16Unorm, wgpu::TextureFormat::R16Unorm),
                (MTLPixelFormat::RG16Unorm, wgpu::TextureFormat::Rg16Unorm),
            ),
            (PixelFormat::Nv12, NV12_VIDEO | NV12_FULL, true) => (
                (MTLPixelFormat::R8Uint, wgpu::TextureFormat::R8Uint),
                (MTLPixelFormat::RG8Uint, wgpu::TextureFormat::Rg8Uint),
            ),
            (PixelFormat::P010, P010_VIDEO | P010_FULL, true)
            | (PixelFormat::P210, P210_VIDEO | P210_FULL, true) => (
                (MTLPixelFormat::R16Uint, wgpu::TextureFormat::R16Uint),
                (MTLPixelFormat::RG16Uint, wgpu::TextureFormat::Rg16Uint),
            ),
            (format, _, _) => {
                return Err(ImportError(format!(
                    "the decoder said {format:?} but the buffer is '{}'",
                    String::from_utf8_lossy(&code.to_be_bytes())
                )));
            }
        };
        if CVPixelBufferGetPlaneCount(pb) != 2 {
            return Err(ImportError(format!(
                "{} planes, 2 expected",
                CVPixelBufferGetPlaneCount(pb)
            )));
        }
        let (luma_tex, luma_cv) = unsafe { self.plane(device, pb, 0, luma) }?;
        let (chroma_tex, chroma_cv) = unsafe { self.plane(device, pb, 1, chroma) }?;
        // Dropped in this order after the textures: CoreVideo's wrappers, then the decoder's frame, then a reference to
        // the texture cache they came from. A wrapper's release reports to its cache, and a lease can be retired after
        // the importer is gone (its work-done callback fired by a later poll on another thread, at a playback's close):
        // without the reference that report reached a freed cache (a SIGSEGV in `CVMetalTextureCache::
        // bufferBackingNotInUse` on the delivery thread, plan Appendix C 61).
        let keep: Vec<Box<dyn Any + Send>> = vec![
            Box::new(luma_cv),
            Box::new(chroma_cv),
            keep_alive,
            Box::new(Held(self.cache.0.clone())),
        ];
        Ok(FrameLease::new(
            info,
            Planes {
                luma: Plane::whole(luma_tex),
                chroma: Plane::whole(chroma_tex),
            },
            ImportPath::ZeroCopy,
            keep,
        ))
    }

    unsafe fn plane(
        &self,
        device: &wgpu::Device,
        pb: &CVPixelBuffer,
        plane: usize,
        (mtl_format, format): (MTLPixelFormat, wgpu::TextureFormat),
    ) -> Result<(wgpu::Texture, Held<CVMetalTexture>), ImportError> {
        let width = CVPixelBufferGetWidthOfPlane(pb, plane);
        let height = CVPixelBufferGetHeightOfPlane(pb, plane);
        let mut out: *mut CVMetalTexture = ptr::null_mut();
        // SAFETY: valid cache and buffer; the plane index and size come from the buffer itself.
        let r = unsafe {
            CVMetalTextureCache::create_texture_from_image(
                None,
                &self.cache.0,
                pb,
                None,
                mtl_format,
                width,
                height,
                plane,
                NonNull::from(&mut out),
            )
        };
        let out = NonNull::new(out).filter(|_| r == kCVReturnSuccess);
        let cv = out.ok_or_else(|| {
            ImportError(format!(
                "CVMetalTextureCacheCreateTextureFromImage(plane {plane}) returned {r}"
            ))
        })?;
        // SAFETY: a +1 reference from Create.
        let cv = unsafe { CFRetained::from_raw(cv) };
        let mtl = CVMetalTextureGetTexture(&cv)
            .ok_or_else(|| ImportError(format!("plane {plane} has no MTLTexture")))?;
        let size = wgpu::Extent3d {
            width: width as u32,
            height: height as u32,
            depth_or_array_layers: 1,
        };
        // SAFETY: the MTLTexture was made on this device's MTLDevice (the cache's) with exactly this format and size,
        // and its contents are the decoded frame (so it is used as an initialized, read-only resource).
        let texture = unsafe {
            let hal = wgpu_hal::metal::Device::texture_from_raw(
                mtl,
                format,
                MTLTextureType::Type2D,
                1,
                1,
                wgpu_hal::CopyExtent {
                    width: size.width,
                    height: size.height,
                    depth: 1,
                },
                None,
            );
            device.create_texture_from_hal::<Metal>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some(if plane == 0 {
                        "decoded luma"
                    } else {
                        "decoded chroma"
                    }),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: if self.writable {
                        wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::COPY_SRC
                            | wgpu::TextureUsages::RENDER_ATTACHMENT
                    } else {
                        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC
                    },
                    view_formats: &[],
                },
                wgpu::TextureUses::RESOURCE,
            )
        };
        Ok((texture, Held(cv)))
    }
}
