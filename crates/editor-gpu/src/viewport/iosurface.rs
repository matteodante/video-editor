//! macOS: the shared-texture presenter's slots are IOSurfaces wrapped as Metal textures on the engine's own
//! `MTLDevice` (Gate A3's `native/src/metal.rs`, made product code). Electron receives a slot's `IOSurfaceRef` and
//! retains it on import (`sharedTexture.importSharedTexture`, `handle: { ioSurface }`).

use super::{FramePresenter, PresentError, Ring, SharedFrame, Target};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType, kCFBooleanTrue};
#[allow(deprecated)]
use objc2_io_surface::{
    IOSurfaceRef, kIOSurfaceBytesPerElement, kIOSurfaceHeight, kIOSurfaceIsGlobal,
    kIOSurfacePixelFormat, kIOSurfaceWidth,
};
use objc2_metal::{
    MTLDevice, MTLPixelFormat, MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureType,
    MTLTextureUsage,
};
use std::ptr::NonNull;
use wgpu_hal::api::Metal;

#[link(name = "IOSurface", kind = "framework")]
unsafe extern "C" {
    fn IOSurfaceGetID(buffer: *const IOSurfaceRef) -> u32;
    fn IOSurfaceLookup(csid: u32) -> *mut IOSurfaceRef;
}

struct Slot {
    texture: wgpu::Texture,
    surface: CFRetained<IOSurfaceRef>,
    surface_id: u32,
    // The Metal view of the surface; wgpu holds its own reference too.
    _metal: Retained<ProtocolObject<dyn MTLTexture>>,
}

// SAFETY: an IOSurface and a Metal texture may be used from any thread (IOSurface is a thread-safe CF type; Metal
// resources are thread-safe); the presenter only hands out the surface's address and drops its references.
unsafe impl Send for Slot {}
unsafe impl Sync for Slot {}

/// A ring of IOSurface-backed textures the shell opens with `sharedTexture` (plan section 5.1).
pub struct SharedTexturePresenter {
    slots: Vec<Slot>,
    ring: Ring,
    format: wgpu::TextureFormat,
    size: (u32, u32),
}

impl SharedTexturePresenter {
    /// `slots` textures of `size` in `format` (`bgra8unorm`, which Electron imports as `bgra`, or `rgba16float`,
    /// `rgbaf16`).
    pub fn new(
        device: &wgpu::Device,
        size: (u32, u32),
        format: wgpu::TextureFormat,
        slots: usize,
    ) -> Result<Self, PresentError> {
        if slots == 0 || size.0 == 0 || size.1 == 0 {
            return Err(PresentError(
                "a presenter needs at least one slot of at least 1x1".into(),
            ));
        }
        let made = (0..slots)
            .map(|_| slot(device, size, format))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            slots: made,
            ring: Ring::new(slots),
            format,
            size,
        })
    }

    /// The name Electron gives the format in `importSharedTexture`'s `pixelFormat`.
    pub fn electron_pixel_format(&self) -> &'static str {
        match self.format {
            wgpu::TextureFormat::Rgba16Float => "rgbaf16",
            _ => "bgra",
        }
    }

    /// Global `IOSurfaceID` of each slot in ring order, for cross-process lookup via [`SurfaceTable`] (D23, Gate A3b).
    pub fn surface_ids(&self) -> Vec<u32> {
        self.slots.iter().map(|s| s.surface_id).collect()
    }

    /// Reads slot `slot`'s texel at (x, y) from the IOSurface's own memory, as the shell would see it (tests).
    #[cfg(test)]
    fn texel(&self, slot: usize, x: u32, y: u32) -> Vec<u8> {
        use objc2_io_surface::IOSurfaceLockOptions;
        let bpp = bytes_per_pixel(self.format).unwrap() as usize;
        let surface = &self.slots[slot].surface;
        // SAFETY: lock and unlock are paired; the read stays inside the surface's rows.
        unsafe {
            assert_eq!(
                surface.lock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut()),
                0
            );
            let base = surface.base_address().as_ptr() as *const u8;
            let at = base.add(y as usize * surface.bytes_per_row() + x as usize * bpp);
            let texel = std::slice::from_raw_parts(at, bpp).to_vec();
            surface.unlock(IOSurfaceLockOptions::ReadOnly, std::ptr::null_mut());
            texel
        }
    }
}

impl FramePresenter for SharedTexturePresenter {
    type Delivery = SharedFrame;

    fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn acquire(&mut self) -> Option<Target> {
        let (slot, generation) = self.ring.acquire()?;
        Some(Target {
            slot,
            generation,
            texture: self.slots[slot].texture.clone(),
        })
    }

    fn deliver(
        &mut self,
        device: &wgpu::Device,
        slot: usize,
        after: wgpu::SubmissionIndex,
    ) -> Result<SharedFrame, PresentError> {
        device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(after),
                timeout: None,
            })
            .map_err(|e| PresentError(format!("waiting for the frame's GPU work: {e}")))?;
        self.ring.deliver(slot)?;
        let surface: *const IOSurfaceRef = &*self.slots[slot].surface;
        Ok(SharedFrame {
            slot,
            generation: self.ring.generation(slot),
            handle: (surface as usize).to_ne_bytes(),
        })
    }

    fn release(&mut self, slot: usize, generation: u64) -> Result<(), PresentError> {
        self.ring.release(slot, generation)
    }

    fn cancel(&mut self, slot: usize) -> Result<(), PresentError> {
        self.ring.cancel(slot)
    }

    fn held(&self) -> usize {
        self.ring.held()
    }
}

fn bytes_per_pixel(format: wgpu::TextureFormat) -> Result<u32, PresentError> {
    match format {
        wgpu::TextureFormat::Bgra8Unorm => Ok(4),
        wgpu::TextureFormat::Rgba16Float => Ok(8),
        other => Err(PresentError(format!(
            "the shared-texture presenter draws bgra8unorm or rgba16float, not {other:?}"
        ))),
    }
}

fn slot(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
) -> Result<Slot, PresentError> {
    let bpp = bytes_per_pixel(format)?;
    let (fourcc, metal_format) = match format {
        // kCVPixelFormatType_64RGBAHalf
        wgpu::TextureFormat::Rgba16Float => {
            (u32::from_be_bytes(*b"RGhA"), MTLPixelFormat::RGBA16Float)
        }
        // kCVPixelFormatType_32BGRA
        _ => (u32::from_be_bytes(*b"BGRA"), MTLPixelFormat::BGRA8Unorm),
    };
    let w = CFNumber::new_i32(width as i32);
    let h = CFNumber::new_i32(height as i32);
    let bpp_num = CFNumber::new_i32(bpp as i32);
    let pf = CFNumber::new_i32(fourcc as i32);
    // SAFETY: documented IOSurface property keys; kCFBooleanTrue enables cross-process IOSurfaceLookup in our
    // un-sandboxed Electron desktop app (D23, Gate A3b).
    #[allow(deprecated)]
    let (keys, values): ([&CFString; 5], [&CFType; 5]) = unsafe {
        let global_true =
            kCFBooleanTrue.ok_or_else(|| PresentError("kCFBooleanTrue is null".into()))?;
        (
            [
                kIOSurfaceWidth,
                kIOSurfaceHeight,
                kIOSurfaceBytesPerElement,
                kIOSurfacePixelFormat,
                kIOSurfaceIsGlobal,
            ],
            [
                w.as_ref(),
                h.as_ref(),
                bpp_num.as_ref(),
                pf.as_ref(),
                global_true.as_ref(),
            ],
        )
    };
    let properties = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    // SAFETY: a dictionary of valid IOSurface properties.
    let surface = unsafe { IOSurfaceRef::new(properties.as_opaque()) }
        .ok_or_else(|| PresentError("IOSurfaceCreate failed".into()))?;
    // SAFETY: `surface` is a valid IOSurfaceRef.
    let surface_id = unsafe { IOSurfaceGetID(&*surface) };
    if surface_id == 0 {
        return Err(PresentError("IOSurfaceGetID returned 0".into()));
    }
    // SAFETY: the raw device only makes a texture that goes back to the same wgpu device.
    let hal_device = unsafe { device.as_hal::<Metal>() }
        .ok_or_else(|| PresentError("the wgpu device is not Metal".into()))?;
    // SAFETY: standard Metal object creation with a valid descriptor and surface.
    let metal = unsafe {
        let desc = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            metal_format,
            width as usize,
            height as usize,
            false,
        );
        desc.setStorageMode(MTLStorageMode::Shared);
        desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        hal_device
            .raw_device()
            .newTextureWithDescriptor_iosurface_plane(&desc, &surface, 0)
    }
    .ok_or_else(|| PresentError("newTextureWithDescriptor:iosurface:plane: returned nil".into()))?;
    // SAFETY: the texture was made on this device with exactly this format and size.
    let texture = unsafe {
        let hal_texture = wgpu_hal::metal::Device::texture_from_raw(
            metal.clone(),
            format,
            MTLTextureType::Type2D,
            1,
            1,
            wgpu_hal::CopyExtent {
                width,
                height,
                depth: 1,
            },
            None,
        );
        device.create_texture_from_hal::<Metal>(
            hal_texture,
            &wgpu::TextureDescriptor {
                label: Some("shared presentation slot"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            },
            wgpu::TextureUses::UNINITIALIZED,
        )
    };
    Ok(Slot {
        texture,
        surface,
        surface_id,
        _metal: metal,
    })
}

/// Main-process receiver table for cross-process IOSurface handles (D23, Gate A3b): opens each `IOSurfaceID` once via
/// `IOSurfaceLookup` and hands its process-local `IOSurfaceRef` bytes to Electron's `sharedTexture.importSharedTexture`,
/// without touching `wgpu`, Metal or FFmpeg in Electron's main process.
pub struct SurfaceTable {
    surfaces: Vec<CFRetained<IOSurfaceRef>>,
}

// SAFETY: IOSurfaceRef is a thread-safe CoreFoundation object; SurfaceTable only hands out its address and drops it.
unsafe impl Send for SurfaceTable {}
unsafe impl Sync for SurfaceTable {}

impl SurfaceTable {
    pub fn lookup(surface_ids: &[u32]) -> Result<Self, PresentError> {
        let mut surfaces = Vec::with_capacity(surface_ids.len());
        for &id in surface_ids {
            // SAFETY: IOSurfaceLookup returns a +1 retained IOSurfaceRef (Create Rule) or NULL.
            let raw = unsafe { IOSurfaceLookup(id) };
            let ptr = NonNull::new(raw)
                .ok_or_else(|| PresentError(format!("IOSurfaceLookup({id}) returned NULL")))?;
            let retained = unsafe { CFRetained::from_raw(ptr) };
            surfaces.push(retained);
        }
        Ok(Self { surfaces })
    }

    pub fn lookup_from_pid(
        surface_ids: &[u32],
        _owner_pid: Option<u32>,
    ) -> Result<Self, PresentError> {
        Self::lookup(surface_ids)
    }

    pub fn handle_for(&self, slot: usize) -> Result<[u8; size_of::<usize>()], PresentError> {
        let s = self
            .surfaces
            .get(slot)
            .ok_or_else(|| PresentError(format!("no surface for slot {slot}")))?;
        let ptr: *const IOSurfaceRef = &**s;
        Ok((ptr as usize).to_ne_bytes())
    }

    pub fn clear(&mut self) {
        self.surfaces.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;
    use crate::viewport::Blit;

    /// A picture drawn through the blit into a slot reaches the IOSurface's memory, rounded to 8 bits, and the ring
    /// refuses to give a held slot out again.
    #[test]
    fn a_frame_reaches_the_shared_surface_and_its_slot_comes_back_only_when_released() {
        let gpu = Gpu::new(true).expect("the GPU");
        let mut presenter =
            SharedTexturePresenter::new(&gpu.device, (64, 32), wgpu::TextureFormat::Bgra8Unorm, 2)
                .expect("the presenter");
        assert_eq!(presenter.electron_pixel_format(), "bgra");
        let picture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: wgpu::Extent3d {
                width: 64,
                height: 32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // (0.25, 0.5, 1.5) in half floats: 1.5 is clamped to 1
        let texel: Vec<u8> = [0.25f32, 0.5, 1.5, 1.0]
            .iter()
            .flat_map(|v| f16_bits(*v).to_le_bytes())
            .collect();
        let pixels: Vec<u8> = texel.iter().copied().cycle().take(64 * 32 * 8).collect();
        gpu.queue.write_texture(
            picture.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(64 * 8),
                rows_per_image: Some(32),
            },
            picture.size(),
        );
        let blit = Blit::new(&gpu.device, presenter.format());
        let target = presenter.acquire().expect("a free slot");
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        blit.encode(&gpu.device, &mut encoder, &picture, &target.texture)
            .unwrap();
        let submission = gpu.queue.submit([encoder.finish()]);
        let frame = presenter
            .deliver(&gpu.device, target.slot, submission)
            .expect("delivered");
        assert_eq!(frame.slot, target.slot);
        assert_ne!(frame.handle, [0; size_of::<usize>()]);
        // BGRA: blue 1.0 (clamped), green 0.5, red 0.25, alpha 1
        assert_eq!(presenter.texel(target.slot, 10, 7), vec![255, 128, 64, 255]);
        let other = presenter.acquire().expect("the second slot");
        assert!(
            presenter.acquire().is_none(),
            "one slot drawing, one held: none free"
        );
        assert!(
            presenter.release(frame.slot, frame.generation + 1).is_err(),
            "a release naming another round is refused"
        );
        presenter.release(frame.slot, frame.generation).unwrap();
        assert_eq!(presenter.acquire().map(|t| t.slot), Some(frame.slot));
        assert_ne!(other.slot, frame.slot);
    }

    fn f16_bits(v: f32) -> u16 {
        // exact for the values above (powers of two and 1.5)
        let bits = v.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xff) as i32 - 127 + 15;
        let mant = ((bits >> 13) & 0x3ff) as u16;
        sign | ((exp as u16) << 10) | mant
    }
}
