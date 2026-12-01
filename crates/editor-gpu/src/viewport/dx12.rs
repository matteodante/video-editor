//! Windows: the shared-texture presenter's slots are D3D12 committed resources on a shared heap, each opened by Electron
//! through its NT handle (Gate A3's `native/src/dx12.rs`, made product code; Chromium opens it on its own D3D11 device,
//! `sharedTexture.importSharedTexture` with `handle: { ntHandle }`).

use super::{FramePresenter, PresentError, Ring, SharedFrame, Target};
use wgpu_hal::api::Dx12;
use windows::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, GENERIC_ALL, HANDLE,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_FLAG_SHARED, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS, D3D12_RESOURCE_STATE_COMMON,
    D3D12_TEXTURE_LAYOUT_UNKNOWN, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};

struct Slot {
    // Release the raw D3D12 COM reference before dropping the wgpu handle wrapper.
    _resource: ID3D12Resource,
    texture: wgpu::Texture,
    handle: HANDLE,
}

// SAFETY: a D3D12 resource is free-threaded, and the handle is only read (its value handed to the shell) and closed once.
unsafe impl Send for Slot {}
unsafe impl Sync for Slot {}

impl Drop for Slot {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateSharedHandle and is closed once, here (Electron duplicates it on import).
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

/// A ring of shared D3D12 textures the shell opens with `sharedTexture` (plan section 5.1).
pub struct SharedTexturePresenter {
    slots: Vec<Slot>,
    ring: Ring,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    // Keep the wgpu/DX12 device alive until every Slot and its raw D3D12 resource have dropped.
    _device: wgpu::Device,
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
            _device: device.clone(),
        })
    }

    /// The name Electron gives the format in `importSharedTexture`'s `pixelFormat`.
    pub fn electron_pixel_format(&self) -> &'static str {
        match self.format {
            wgpu::TextureFormat::Rgba16Float => "rgbaf16",
            _ => "bgra",
        }
    }

    /// Raw NT handle values in ring order (`u32` truncated only within a 32-bit handle index; NT kernel handles on
    /// Windows always fit in 32 bits), duplicated across processes via [`SurfaceTable::lookup_from_pid`].
    pub fn surface_ids(&self) -> Vec<u32> {
        self.slots
            .iter()
            .map(|s| s.handle.0 as usize as u32)
            .collect()
    }
}

/// Main-process receiver table for cross-process DX12 NT handles (D18/D23): duplicates each handle from the engine
/// `utilityProcess` via Win32 `DuplicateHandle` once per ring, hands its process-local NT handle bytes to Electron's
/// `sharedTexture.importSharedTexture`, and closes all duplicated handles on `clear`/`Drop`.
pub struct SurfaceTable {
    handles: Vec<HANDLE>,
}

// SAFETY: duplicated Win32 NT handles belong to this process until closed once in `clear`/`Drop`.
unsafe impl Send for SurfaceTable {}
unsafe impl Sync for SurfaceTable {}

impl SurfaceTable {
    pub fn lookup(surface_ids: &[u32]) -> Result<Self, PresentError> {
        Self::lookup_from_pid(surface_ids, None)
    }

    pub fn lookup_from_pid(
        surface_ids: &[u32],
        owner_pid: Option<u32>,
    ) -> Result<Self, PresentError> {
        let mut table = Self {
            handles: Vec::with_capacity(surface_ids.len()),
        };
        if surface_ids.is_empty() {
            return Ok(table);
        }
        // SAFETY: Win32 process/handle calls; owned handles (`source_proc` when opened, and duplicated targets) are
        // closed cleanly on error or drop.
        unsafe {
            let current_proc = GetCurrentProcess();
            let opened_source = match owner_pid {
                Some(pid) if pid != 0 && pid != std::process::id() => {
                    Some(OpenProcess(PROCESS_DUP_HANDLE, false, pid).map_err(|e| {
                        PresentError(format!("OpenProcess({pid}, PROCESS_DUP_HANDLE): {e}"))
                    })?)
                }
                _ => None,
            };
            let source_proc = opened_source.unwrap_or(current_proc);
            for &id in surface_ids {
                let mut dup = HANDLE::default();
                let res = DuplicateHandle(
                    source_proc,
                    HANDLE(id as usize as *mut std::ffi::c_void),
                    current_proc,
                    &mut dup,
                    0,
                    false,
                    DUPLICATE_SAME_ACCESS,
                );
                if let Err(e) = res {
                    if let Some(proc_handle) = opened_source {
                        let _ = CloseHandle(proc_handle);
                    }
                    return Err(PresentError(format!("DuplicateHandle(0x{id:x}): {e}")));
                }
                table.handles.push(dup);
            }
            if let Some(proc_handle) = opened_source {
                let _ = CloseHandle(proc_handle);
            }
        }
        Ok(table)
    }

    pub fn handle_for(&self, slot: usize) -> Result<[u8; size_of::<usize>()], PresentError> {
        let h = self
            .handles
            .get(slot)
            .ok_or_else(|| PresentError(format!("no handle for slot {slot}")))?;
        Ok((h.0 as usize).to_ne_bytes())
    }

    pub fn clear(&mut self) {
        for h in self.handles.drain(..) {
            if !h.is_invalid() && !h.0.is_null() {
                // SAFETY: each handle in `self.handles` came from `DuplicateHandle` into this process and is closed once.
                unsafe {
                    let _ = CloseHandle(h);
                }
            }
        }
    }
}

impl Drop for SurfaceTable {
    fn drop(&mut self) {
        self.clear();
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
        Ok(SharedFrame {
            slot,
            generation: self.ring.generation(slot),
            handle: (self.slots[slot].handle.0 as usize).to_ne_bytes(),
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

fn slot(
    device: &wgpu::Device,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
) -> Result<Slot, PresentError> {
    let dxgi = match format {
        wgpu::TextureFormat::Bgra8Unorm => DXGI_FORMAT_B8G8R8A8_UNORM,
        wgpu::TextureFormat::Rgba16Float => DXGI_FORMAT_R16G16B16A16_FLOAT,
        other => {
            return Err(PresentError(format!(
                "the shared-texture presenter draws bgra8unorm or rgba16float, not {other:?}"
            )));
        }
    };
    // SAFETY: the raw device only makes a resource and its shared handle; the resource goes back to the same device.
    let hal_device = unsafe { device.as_hal::<Dx12>() }
        .ok_or_else(|| PresentError("the wgpu device is not DX12".into()))?;
    let raw = hal_device.raw_device();
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: width as u64,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: dxgi,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
            | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
    };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: plain D3D12 calls with valid descriptors; failures are returned.
    let handle = unsafe {
        raw.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_SHARED,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut resource,
        )
        .map_err(|e| PresentError(format!("CreateCommittedResource: {e}")))?;
        let made = resource
            .as_ref()
            .ok_or_else(|| PresentError("CreateCommittedResource gave no resource".into()))?;
        raw.CreateSharedHandle(made, None, GENERIC_ALL.0, None)
            .map_err(|e| PresentError(format!("CreateSharedHandle: {e}")))?
    };
    let resource = resource.ok_or_else(|| PresentError("no resource".into()))?;
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    // SAFETY: the resource was made on this device with exactly this format and size, one mip, one sample, in COMMON,
    // which UNINITIALIZED maps to.
    let texture = unsafe {
        let hal_texture = wgpu_hal::dx12::Device::texture_from_raw(
            resource.clone(),
            format,
            wgpu::TextureDimension::D2,
            size,
            1,
            1,
        );
        device.create_texture_from_hal::<Dx12>(
            hal_texture,
            &wgpu::TextureDescriptor {
                label: Some("shared presentation slot"),
                size,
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
        _resource: resource,
        texture,
        handle,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;

    #[test]
    fn dx12_surface_table_duplicates_handles_for_same_process() {
        let gpu = Gpu::new(false).expect("DX12 GPU");
        let presenter =
            SharedTexturePresenter::new(&gpu.device, (64, 32), wgpu::TextureFormat::Bgra8Unorm, 2)
                .expect("DX12 presenter");
        let ids = presenter.surface_ids();
        assert_eq!(ids.len(), 2);
        let mut table =
            SurfaceTable::lookup_from_pid(&ids, Some(std::process::id())).expect("SurfaceTable");
        let h0 = table.handle_for(0).expect("slot 0 handle");
        let h1 = table.handle_for(1).expect("slot 1 handle");
        assert_ne!(h0, [0; size_of::<usize>()]);
        assert_ne!(h1, [0; size_of::<usize>()]);
        assert!(table.handle_for(2).is_err());
        table.clear();
        assert!(table.handle_for(0).is_err());
    }
}
