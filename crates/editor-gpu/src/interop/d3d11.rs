//! Windows' primary decode path (plan §15.5; slice W3b of `docs/v2/SLICES.md`): FFmpeg's D3D11VA decodes on a D3D11
//! device of the engine's own adapter ([`D3d11Bridge::decoder_device`]), and each frame is copied on the GPU, by that
//! device, from the decoder's array slice into a texture shared with wgpu's D3D12 device; a fence shared by both devices
//! orders the copy before wgpu's reading. It is Windows' one decode path: D3D12VA on the RTX lost every D3D12 device of
//! the adapter on a bitstream it refused (measured and removed on 26 Nov 2026, `v2/gates/a2-windows/README.md`), while
//! D3D11VA decodes those bitstreams and leaves the engine's device alive.
//!
//! One copy a frame, GPU to GPU (`ImportPath::GpuCopy`, plan 4.1's second tier). The shared textures are kept in a pool
//! and come back when the lease that reads one is dropped, after the GPU has finished with it.

use super::{FrameLease, ImportError, ImportPath, Plane, Planes};
use editor_types::{FrameInfo, NativeSurface, PixelFormat};
use std::any::Any;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex};
use wgpu_hal::api::Dx12;
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_RESOURCE_MISC_SHARED, D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11CreateDevice, ID3D11Device, ID3D11Device5,
    ID3D11DeviceContext, ID3D11DeviceContext4, ID3D11Fence, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_COPY, D3D12_COMMAND_QUEUE_DESC, D3D12_FENCE_FLAG_NONE,
    D3D12_FENCE_FLAG_SHARED, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT,
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
    D3D12_RESOURCE_STATE_COMMON, D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_LAYOUT_UNKNOWN,
    ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue, ID3D12Device, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R8_UINT, DXGI_FORMAT_R8G8_UINT,
    DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R16G16_UINT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIAdapter, IDXGIDevice3,
    IDXGIResource1,
};
use windows::core::Interface;

fn err(what: impl std::fmt::Display) -> ImportError {
    ImportError(what.to_string())
}

/// Why wgpu's D3D12 device was removed (`GetDeviceRemovedReason`), or `None` while it works: a fault of a decoder on
/// the same adapter can remove it (plan §15.5: D3D12VA refusing an NVENC bitstream on the RTX did).
pub fn device_removed_reason(device: &wgpu::Device) -> Option<String> {
    // SAFETY: only queries the device's state.
    let hal = unsafe { device.as_hal::<Dx12>() }?;
    match unsafe { hal.raw_device().GetDeviceRemovedReason() } {
        Ok(()) => None,
        Err(e) => Some(format!("{e}")),
    }
}

/// A texture both devices see: the D3D12 resource wgpu reads (as a wgpu texture) and the D3D11 view the copy writes.
struct SharedSlot {
    format: PixelFormat,
    size: (u32, u32),
    d3d11: ID3D11Texture2D,
    texture: wgpu::Texture,
}

// SAFETY: COM pointers to free-threaded D3D11 and D3D12 objects; the D3D11 device is multithread-protected.
unsafe impl Send for SharedSlot {}
unsafe impl Sync for SharedSlot {}

const MAX_IDLE_SLOTS_PER_KEY: usize = 8;
const MAX_IDLE_SLOTS: usize = 32;
const MAX_IDLE_POOL_BYTES: u64 = 256 * 1024 * 1024;

fn slot_bytes(format: PixelFormat, size: (u32, u32)) -> u64 {
    let pixels = u64::from(size.0.max(1)).saturating_mul(u64::from(size.1.max(1)));
    match format {
        PixelFormat::Nv12 => pixels * 3 / 2,
        PixelFormat::P010 => pixels * 3,
        PixelFormat::P210 => pixels * 4,
    }
}

struct PooledEntry<T> {
    format: PixelFormat,
    size: (u32, u32),
    bytes: u64,
    value: T,
}

struct SlotPool<T> {
    slots: VecDeque<PooledEntry<T>>,
    bytes: u64,
    max_per_key: usize,
    max_slots: usize,
    max_bytes: u64,
}

impl<T> Default for SlotPool<T> {
    fn default() -> Self {
        Self::with_limits(MAX_IDLE_SLOTS_PER_KEY, MAX_IDLE_SLOTS, MAX_IDLE_POOL_BYTES)
    }
}

impl<T> SlotPool<T> {
    fn with_limits(max_per_key: usize, max_slots: usize, max_bytes: u64) -> Self {
        Self {
            slots: VecDeque::new(),
            bytes: 0,
            max_per_key,
            max_slots,
            max_bytes,
        }
    }

    fn take(&mut self, format: PixelFormat, size: (u32, u32)) -> Option<T> {
        let idx = self
            .slots
            .iter()
            .rposition(|s| s.format == format && s.size == size)?;
        let entry = self.slots.remove(idx)?;
        self.bytes = self.bytes.saturating_sub(entry.bytes);
        Some(entry.value)
    }

    fn put(&mut self, format: PixelFormat, size: (u32, u32), value: T) {
        let bytes = slot_bytes(format, size);
        if self.max_per_key == 0 || self.max_slots == 0 || bytes > self.max_bytes {
            return;
        }
        let mut same_key = self
            .slots
            .iter()
            .filter(|s| s.format == format && s.size == size)
            .count();
        while same_key >= self.max_per_key {
            let Some(idx) = self
                .slots
                .iter()
                .position(|s| s.format == format && s.size == size)
            else {
                break;
            };
            if let Some(evicted) = self.slots.remove(idx) {
                self.bytes = self.bytes.saturating_sub(evicted.bytes);
            }
            same_key -= 1;
        }
        self.slots.push_back(PooledEntry {
            format,
            size,
            bytes,
            value,
        });
        self.bytes = self.bytes.saturating_add(bytes);
        while self.slots.len() > self.max_slots || self.bytes > self.max_bytes {
            let Some(evicted) = self.slots.pop_front() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(evicted.bytes);
        }
    }
}

type Pool = Arc<Mutex<SlotPool<SharedSlot>>>;

/// A slot lent to a lease: back in the pool when the lease is dropped (after the GPU finished reading it).
struct Lent {
    slot: Option<SharedSlot>,
    pool: Pool,
}

impl Drop for Lent {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take()
            && let Ok(mut pool) = self.pool.lock()
        {
            let format = slot.format;
            let size = slot.size;
            pool.put(format, size, slot);
        }
    }
}

/// A fence of wgpu's D3D12 device that the D3D11 device opened too. Each such fence has one queue that signals it, so
/// its value only grows; `last` hands the values out in the order the signals are issued.
struct SharedFence {
    fence11: ID3D11Fence,
    fence12: ID3D12Fence,
    last: Mutex<u64>,
}

// SAFETY: free-threaded COM fences; `last` orders the signals.
unsafe impl Send for SharedFence {}
unsafe impl Sync for SharedFence {}

impl SharedFence {
    /// # Safety
    /// As [`shared_fence`].
    unsafe fn new(d3d12: &ID3D12Device, d3d11: &ID3D11Device) -> Result<Self, ImportError> {
        // SAFETY: the caller's.
        let (fence11, fence12) = unsafe { shared_fence(d3d12, d3d11)? };
        Ok(Self {
            fence11,
            fence12,
            last: Mutex::new(0),
        })
    }

    /// Signals the next value on the D3D11 immediate `context`, after the work recorded on it so far, flushes the
    /// context so the signal reaches the GPU, and answers the value.
    fn signal_on(&self, context: &ID3D11DeviceContext4) -> Result<u64, ImportError> {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let value = *last + 1;
        // SAFETY: the immediate context of the multithread-protected device that opened the fence.
        unsafe {
            context
                .Signal(&self.fence11, value)
                .map_err(|e| err(format!("Signal: {e}")))?;
            context.Flush();
        }
        *last = value;
        Ok(value)
    }

    /// Where the CPU waits for `value`.
    fn at(&self, value: u64) -> FenceWait {
        FenceWait {
            fence: self.fence12.clone(),
            value,
        }
    }
}

/// A value of a fence that some queue has been asked to signal, for the CPU to wait on from any thread.
pub struct FenceWait {
    fence: ID3D12Fence,
    value: u64,
}

// SAFETY: a free-threaded COM fence.
unsafe impl Send for FenceWait {}

impl FenceWait {
    /// Returns once the fence has reached the value; an error if its device was removed.
    pub fn wait(&self) -> Result<(), ImportError> {
        wait_fence(&self.fence, self.value)
    }
}

/// The value `fence` has reached. A removed device's fences all read `u64::MAX` (`GetCompletedValue`), a value no queue
/// here signals: that is the removal, not a completion, and answers an error.
fn completed(fence: &ID3D12Fence) -> Result<u64, ImportError> {
    // SAFETY: a live fence.
    let value = unsafe { fence.GetCompletedValue() };
    if value == u64::MAX {
        let why = removed_reason(fence).unwrap_or_else(|| "its fence reads u64::MAX".into());
        return Err(err(format!("the GPU device was removed: {why}")));
    }
    Ok(value)
}

/// Why `fence`'s device was removed (`GetDeviceRemovedReason`), or `None` while it works.
fn removed_reason(fence: &ID3D12Fence) -> Option<String> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: only queries the fence's device and its state.
    unsafe {
        fence.GetDevice(&mut device).ok()?;
        device?
            .GetDeviceRemovedReason()
            .err()
            .map(|e| e.to_string())
    }
}

fn wait_fence(fence: &ID3D12Fence, value: u64) -> Result<(), ImportError> {
    if completed(fence)? >= value {
        return Ok(());
    }
    // SAFETY: a live fence; a null event makes SetEventOnCompletion return once the value is reached, which a removal
    // also does (every fence passes), so the value is read again.
    unsafe { fence.SetEventOnCompletion(value, HANDLE::default()) }
        .map_err(|e| err(format!("SetEventOnCompletion: {e}")))?;
    completed(fence).map(|_| ())
}

fn fence_passed(fence: &ID3D12Fence, value: u64) -> Result<bool, ImportError> {
    Ok(completed(fence)? >= value)
}

/// The D3D11 side of Windows' decode: the decoder's device on the engine's adapter, the fence its immediate context
/// signals for wgpu's device, and the pool of shared textures.
pub struct D3d11Bridge {
    device: wgpu::Device,
    queue: wgpu::Queue,
    d3d12: ID3D12Device,
    d3d11: ID3D11Device,
    context: ID3D11DeviceContext4,
    /// Signalled only by the D3D11 immediate context: after each import's copy (wgpu's queue waits for it) and after
    /// each export frame's copy into the encoder's frame ([`ExportRing::to_encoder`]).
    d3d11_done: Arc<SharedFence>,
    pool: Pool,
}

/// The process's D3D11 decoding device for `d3d12` ([`DecoderDevice`]), made on `dxgi` the first time.
///
/// # Safety
/// `dxgi` must be the adapter `d3d12` was made on.
unsafe fn decoder_device(
    dxgi: &IDXGIAdapter,
    d3d12: &ID3D12Device,
) -> Result<(ID3D11Device, ID3D11DeviceContext4), ImportError> {
    let mut cached = DECODER_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(made) = cached.as_mut()
        && made.d3d12 == *d3d12
    {
        made.bridges += 1;
        return Ok((made.d3d11.clone(), made.context.clone()));
    }
    // SAFETY: COM calls with valid arguments; every failure is returned.
    unsafe {
        let mut d3d11: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            dxgi,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_1]),
            D3D11_SDK_VERSION,
            Some(&mut d3d11),
            None,
            Some(&mut context),
        )
        .map_err(|e| err(format!("D3D11CreateDevice: {e}")))?;
        let d3d11 = d3d11.ok_or_else(|| err("D3D11CreateDevice gave no device"))?;
        let context: ID3D11DeviceContext4 = context
            .ok_or_else(|| err("D3D11CreateDevice gave no context"))?
            .cast()
            .map_err(|e| err(format!("ID3D11DeviceContext4: {e}")))?;
        let _ = d3d11
            .cast::<ID3D11Multithread>()
            .map_err(|e| err(format!("ID3D11Multithread: {e}")))?
            .SetMultithreadProtected(true);
        *cached = Some(DecoderDevice {
            d3d12: d3d12.clone(),
            d3d11: d3d11.clone(),
            context: context.clone(),
            bridges: 1,
        });
        Ok((d3d11, context))
    }
}

// SAFETY: as SharedSlot; the immediate context is used under the device's multithread protection.
unsafe impl Send for D3d11Bridge {}
unsafe impl Sync for D3d11Bridge {}

impl Drop for D3d11Bridge {
    /// D3D11 destroys a released object later, when it chooses (deferred destruction), and the decoding device
    /// outlives the bridge. Releasing the pool, then flushing the immediate context, destroys the closed project's
    /// shared textures and surface pools now. When this was the device's last bridge (no project open, no export), its
    /// state is cleared too and DXGI asked to trim what the driver keeps for it: the decoders' memory, ~200 MB after a
    /// 1080x1920 project played, which otherwise stayed with the process.
    fn drop(&mut self) {
        if let Ok(mut pool) = self.pool.lock() {
            pool.slots.clear();
            pool.bytes = 0;
        }
        let mut cached = DECODER_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
        let last = match cached.as_mut() {
            Some(made) if made.d3d11 == self.d3d11 => {
                made.bridges = made.bridges.saturating_sub(1);
                made.bridges == 0
            }
            _ => false,
        };
        // SAFETY: the immediate context is valid while `self` is, and multithread-protected; with no other bridge on
        // the device nothing else uses its state.
        unsafe {
            if last {
                self.context.ClearState();
            }
            self.context.Flush();
            if last && let Ok(dxgi) = self.d3d11.cast::<IDXGIDevice3>() {
                dxgi.Trim();
            }
        }
    }
}

/// The D3D11 device decoders decode on, for the D3D12 device it was made beside: one for the process. D3D12 keeps one
/// device per adapter in a process, so every bridge of a process finds the same one. Making a D3D11 device for each
/// open cost ~20 ms, and D3D11 gave a released device's memory back only later: a closed project's ~200 MB came back
/// anywhere from 0.3 to 6 s after close.
struct DecoderDevice {
    d3d12: ID3D12Device,
    d3d11: ID3D11Device,
    context: ID3D11DeviceContext4,
    /// The bridges on it now: when the last goes, the device gives its memory back (`D3d11Bridge`'s drop).
    bridges: usize,
}

// SAFETY: free-threaded COM objects; the D3D11 device is multithread-protected (`D3d11Bridge::new`).
unsafe impl Send for DecoderDevice {}

static DECODER_DEVICE: Mutex<Option<DecoderDevice>> = Mutex::new(None);

/// With no bridge on the decoding device, clears its state and asks DXGI to trim what the driver keeps for it. A
/// bridge's drop does so too, but a playback's bridge goes with its producer, before the delivery thread, the
/// presenter and the leases the device's last poll drops: what those held (~50 MB of the driver's write-combined
/// memory after a 1080x1920 project played) the driver otherwise trims by itself ~3 s later.
pub fn trim_if_idle() {
    let cached = DECODER_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(made) = cached.as_ref()
        && made.bridges == 0
    {
        // SAFETY: the context is valid while the device is, and multithread-protected; with no bridge on the device
        // nothing else uses its state.
        unsafe {
            made.context.ClearState();
            made.context.Flush();
            if let Ok(dxgi) = made.d3d11.cast::<IDXGIDevice3>() {
                dxgi.Trim();
            }
        }
    }
}

/// A fence made by `d3d12` and opened by `d3d11`: the two devices order their work on it.
///
/// # Safety
/// `d3d12` and `d3d11` must be live devices on the same adapter.
unsafe fn shared_fence(
    d3d12: &ID3D12Device,
    d3d11: &ID3D11Device,
) -> Result<(ID3D11Fence, ID3D12Fence), ImportError> {
    // SAFETY: COM calls with valid arguments; every failure is returned and the shared handle is closed.
    unsafe {
        let fence12: ID3D12Fence = d3d12
            .CreateFence(0, D3D12_FENCE_FLAG_SHARED)
            .map_err(|e| err(format!("CreateFence: {e}")))?;
        let handle = d3d12
            .CreateSharedHandle(&fence12, None, GENERIC_ALL.0, None)
            .map_err(|e| err(format!("CreateSharedHandle(fence): {e}")))?;
        let mut fence11: Option<ID3D11Fence> = None;
        let opened = d3d11
            .cast::<ID3D11Device5>()
            .map_err(|e| err(format!("ID3D11Device5: {e}")));
        let opened = opened.and_then(|device| {
            device
                .OpenSharedFence(handle, &mut fence11)
                .map_err(|e| err(format!("OpenSharedFence: {e}")))
        });
        let _ = CloseHandle(handle);
        opened?;
        let fence11 = fence11.ok_or_else(|| err("OpenSharedFence gave no fence"))?;
        Ok((fence11, fence12))
    }
}

impl D3d11Bridge {
    /// A bridge to wgpu's DX12 `device`: the process's D3D11 decoding device on the same adapter (with video support
    /// and multithread protection: the decoder's thread and the importing one share its immediate context, made the
    /// first time), and a fence shared with `device`.
    pub fn new(
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<Self, ImportError> {
        let needed = wgpu::Features::TEXTURE_FORMAT_NV12 | wgpu::Features::TEXTURE_FORMAT_P010;
        if !device.features().contains(needed) {
            return Err(err(format!("the device lacks {needed:?}")));
        }
        // SAFETY: COM calls with valid arguments; every failure is returned.
        unsafe {
            let hal_adapter = adapter
                .as_hal::<Dx12>()
                .ok_or_else(|| err("the wgpu adapter is not DX12"))?;
            let dxgi: IDXGIAdapter = hal_adapter.as_raw().cast().map_err(err)?;
            drop(hal_adapter);
            let d3d12 = device
                .as_hal::<Dx12>()
                .ok_or_else(|| err("the wgpu device is not DX12"))?
                .raw_device()
                .clone();
            let (d3d11, context) = decoder_device(&dxgi, &d3d12)?;
            let d3d11_done = match SharedFence::new(&d3d12, &d3d11) {
                Ok(fence) => fence,
                Err(e) => {
                    // no bridge was made: the decoding device's count goes back, so its last bridge still trims it
                    if let Some(made) = DECODER_DEVICE
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .as_mut()
                        && made.d3d11 == d3d11
                    {
                        made.bridges = made.bridges.saturating_sub(1);
                    }
                    return Err(e);
                }
            };
            Ok(Self {
                device: device.clone(),
                queue: queue.clone(),
                d3d12,
                d3d11,
                context,
                d3d11_done: Arc::new(d3d11_done),
                pool: Arc::default(),
            })
        }
    }

    /// The bridge's D3D11 device, as a raw COM pointer with one reference of its own, for the decoder to take
    /// (FFmpeg releases it with the decoder's device context).
    pub fn decoder_device(&self) -> *mut c_void {
        self.d3d11.clone().into_raw()
    }

    fn slot(&self, format: PixelFormat, size: (u32, u32)) -> Result<SharedSlot, ImportError> {
        if let Some(slot) = self.pool.lock().unwrap().take(format, size) {
            return Ok(slot);
        }
        let (dxgi, wgpu_format): (DXGI_FORMAT, _) = match format {
            PixelFormat::Nv12 => (DXGI_FORMAT_NV12, wgpu::TextureFormat::NV12),
            PixelFormat::P010 => (DXGI_FORMAT_P010, wgpu::TextureFormat::P010),
            PixelFormat::P210 => {
                return Err(ImportError(
                    "D3D11 shared texture pool does not support P210 yet".into(),
                ));
            }
        };
        // Made by D3D11 and opened by D3D12 (the direction a planar texture can be shared in: D3D11 refuses an NV12 or
        // P010 resource D3D12 made shared, E_INVALIDARG, found on an RTX 5070 Ti), synchronised by the shared fence.
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: dxgi,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };
        // SAFETY: plain D3D11 and D3D12 calls with valid descriptors; failures are returned.
        unsafe {
            let mut d3d11: Option<ID3D11Texture2D> = None;
            self.d3d11
                .CreateTexture2D(&desc, None, Some(&mut d3d11))
                .map_err(|e| err(format!("CreateTexture2D(shared {format:?}): {e}")))?;
            let d3d11 = d3d11.ok_or_else(|| err("CreateTexture2D gave no texture"))?;
            let handle = d3d11
                .cast::<IDXGIResource1>()
                .map_err(|e| err(format!("IDXGIResource1: {e}")))?
                .CreateSharedHandle(
                    None,
                    (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                    None,
                )
                .map_err(|e| err(format!("CreateSharedHandle(texture): {e}")))?;
            let mut resource: Option<ID3D12Resource> = None;
            let opened = self.d3d12.OpenSharedHandle(handle, &mut resource);
            let _ = CloseHandle(handle);
            opened.map_err(|e| err(format!("OpenSharedHandle: {e}")))?;
            let resource = resource.ok_or_else(|| err("OpenSharedHandle gave no resource"))?;
            let extent = wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            };
            // The resource has this format and size, one mip, one sample, and is in COMMON (which UNINITIALIZED maps
            // to); its content is written by the copy before every read.
            let hal_texture = wgpu_hal::dx12::Device::texture_from_raw(
                resource,
                wgpu_format,
                wgpu::TextureDimension::D2,
                extent,
                1,
                1,
            );
            let texture = self.device.create_texture_from_hal::<Dx12>(
                hal_texture,
                &wgpu::TextureDescriptor {
                    label: Some("decoded frame, shared"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu_format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                },
                wgpu::TextureUses::UNINITIALIZED,
            );
            Ok(SharedSlot {
                format,
                size,
                d3d11,
                texture,
            })
        }
    }

    /// The D3D11 frame `surface` (a frame of the decoder on [`Self::decoder_device`], which moves into the lease)
    /// copied into a shared texture and read by wgpu's queue after the copy.
    pub fn import_surface<S: NativeSurface + Send + 'static>(
        &self,
        surface: S,
        info: FrameInfo,
    ) -> Result<FrameLease, ImportError> {
        // a D3D11 frame's data[0] is its ID3D11Texture2D and data[1] its array slice (raw() points at data[0])
        let data = surface.raw() as *const *mut c_void;
        if data.is_null() {
            return Err(err("the frame carries no D3D11 texture"));
        }
        // SAFETY: data[0] and data[1] of a D3D11 frame, valid while `surface` lives (it moves into the lease).
        let (source, index) = unsafe {
            (
                ID3D11Texture2D::from_raw_borrowed(&*data)
                    .ok_or_else(|| err("the frame has no texture"))?
                    .clone(),
                *data.add(1) as usize as u32,
            )
        };
        // the copy covers the picture, even-sized (4:2:0 planes)
        let size = (
            info.width.next_multiple_of(2),
            info.height.next_multiple_of(2),
        );
        let slot = self.slot(info.format, size)?;
        // SAFETY: the immediate context of the multithread-protected device; the source slice and the shared texture
        // are both of this device; the box lies inside both. wgpu's queue waits on the D3D12 side of the fence D3D11
        // signals after the copy.
        unsafe {
            self.context.CopySubresourceRegion(
                &slot.d3d11,
                0,
                0,
                0,
                0,
                &source,
                index,
                Some(&D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: size.0,
                    bottom: size.1,
                    back: 1,
                }),
            );
            let value = self.d3d11_done.signal_on(&self.context)?;
            self.queue
                .as_hal::<Dx12>()
                .ok_or_else(|| err("the wgpu queue is not DX12"))?
                .add_wait_fence(self.d3d11_done.fence12.clone(), value);
        }
        // The decoder's surface goes back now, not when wgpu has finished: the copy is recorded on the immediate context
        // FFmpeg's D3D11VA decodes on (it takes the device's own), and D3D11 orders the work of one context, so a decode
        // into this slice later runs after the copy has read it. Kept until wgpu's reading, the surfaces tied FFmpeg's
        // fixed pool to the engine's ring and caches, and the heavy ramp ran it dry (slice W5; Gate A2's hold check).
        drop(source);
        drop(surface);
        let texture = slot.texture.clone();
        let (luma, chroma) = match info.format {
            PixelFormat::Nv12 => (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm),
            PixelFormat::P010 => (
                wgpu::TextureFormat::R16Unorm,
                wgpu::TextureFormat::Rg16Unorm,
            ),
            PixelFormat::P210 => {
                return Err(ImportError(
                    "D3D11 hardware interop does not support P210 yet".into(),
                ));
            }
        };
        let planes = Planes {
            luma: Plane {
                texture: texture.clone(),
                aspect: wgpu::TextureAspect::Plane0,
                format: luma,
                width: info.width,
                height: info.height,
            },
            chroma: Plane {
                texture,
                aspect: wgpu::TextureAspect::Plane1,
                format: chroma,
                width: info.width.div_ceil(2),
                height: info.height.div_ceil(2),
            },
        };
        // the shared texture comes back to the pool once the GPU finished reading it
        let keep_alive: Vec<Box<dyn Any + Send>> = vec![Box::new(Lent {
            slot: Some(slot),
            pool: self.pool.clone(),
        })];
        Ok(FrameLease::new(
            info,
            planes,
            ImportPath::GpuCopy,
            keep_alive,
        ))
    }
}

/// Where the engine's output transform writes the frames for the encoder (part 2 of Gate A4 on Windows), several at
/// once. wgpu 30 renders into single-plane textures only, and D3D11 cannot copy a single-plane texture into a plane of
/// a P010 one (measured: the copy is dropped), so the planes go through D3D12, which can. Each frame takes one
/// [`ExportSlot`] and three queues, each signalling a fence of its own (a fence's value only grows when one queue
/// signals it):
///
/// 1. wgpu's queue renders the codes into the slot's `planes` and signals `rendered` ([`Self::submit`]);
/// 2. a copy queue of wgpu's device waits for that, copies the two planes into the planes of a P010 texture shared with
///    D3D11 and signals `copied` ([`Self::copy`]);
/// 3. once the CPU has seen `copied` pass, D3D11's immediate context copies the P010 texture into the encoder's frame
///    and signals the bridge's `d3d11_done` ([`Self::to_encoder`]), which the encoder waits for.
///
/// So no queue waits on the GPU for D3D11, whose immediate context the decoders share, and a slot is written again
/// only after its last reader: its planes after the CPU saw its copy pass ([`Self::begin`]), its P010 texture after the
/// copy queue waited for D3D11's read of it.
///
/// A removed device fails every frame still in flight: its fences read `u64::MAX`, which the ring's waits answer as an
/// error, never as a completion.
pub struct ExportRing {
    slots: Vec<ExportSlot>,
    next: usize,
    size: (u32, u32),
    queue: wgpu::Queue,
    copy_queue: ID3D12CommandQueue,
    rendered: ID3D12Fence,
    rendered_last: u64,
    /// A fence nothing waits on: [`Self::submit`] stages its signal for wgpu's next submission, so a signal still
    /// staged after `queue.submit` means wgpu submitted nothing (it refused the commands, or holds the device lost).
    submitted: ID3D12Fence,
    copied: SharedFence,
    d3d11_done: Arc<SharedFence>,
    context: ID3D11DeviceContext4,
    /// Why work queued on the copy queue or D3D11 has no fence value to wait for (its signal failed): the ring then
    /// takes no more frames, and its drop never releases what that work may still use (unless the device is removed).
    untracked: Option<String>,
    /// Makes the next signal of the copy fence answer a failure, after it was queued (tests of the ring's drop).
    #[cfg(test)]
    fail_next_copy_signal: bool,
}

/// The textures one exported frame goes through, and what the copy queue records its copy with.
pub struct ExportSlot {
    pub planes: Planes,
    luma: ID3D12Resource,
    chroma: ID3D12Resource,
    planar_12: ID3D12Resource,
    planar_11: ID3D11Texture2D,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    /// `copied`'s value once the copy queue has read `planes` and written the P010 texture (0: never used).
    copied: u64,
    /// `d3d11_done`'s value once D3D11 has read the P010 texture into an encoder's frame (0: never read).
    read: u64,
}

// SAFETY: COM pointers to free-threaded D3D11 and D3D12 objects; the D3D11 device is multithread-protected and the
// ring is used by one thread at a time (`&mut self`).
unsafe impl Send for ExportRing {}

/// What [`ExportRing::submit`] hands back: a value of the ring's `rendered` fence that wgpu's queue was asked to signal
/// after the frame's render, so [`ExportRing::copy`] of the same ring never waits for a value nobody signals.
#[derive(Debug)]
pub struct Rendered {
    /// The ring's `rendered` fence, as a pointer.
    ring: usize,
    value: u64,
}

impl D3d11Bridge {
    /// A P010 texture shared by both devices: made by D3D11 and opened by D3D12 (the direction a planar texture can be
    /// shared in).
    fn shared_planar(
        &self,
        dxgi: DXGI_FORMAT,
        size: (u32, u32),
    ) -> Result<(ID3D11Texture2D, ID3D12Resource), ImportError> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: dxgi,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
        };
        // SAFETY: plain D3D11 and D3D12 calls with valid descriptors; failures are returned.
        unsafe {
            let mut d3d11: Option<ID3D11Texture2D> = None;
            self.d3d11
                .CreateTexture2D(&desc, None, Some(&mut d3d11))
                .map_err(|e| err(format!("CreateTexture2D(shared): {e}")))?;
            let d3d11 = d3d11.ok_or_else(|| err("CreateTexture2D gave no texture"))?;
            let handle = d3d11
                .cast::<IDXGIResource1>()
                .map_err(|e| err(format!("IDXGIResource1: {e}")))?
                .CreateSharedHandle(
                    None,
                    (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0,
                    None,
                )
                .map_err(|e| err(format!("CreateSharedHandle(texture): {e}")))?;
            let mut resource: Option<ID3D12Resource> = None;
            let opened = self.d3d12.OpenSharedHandle(handle, &mut resource);
            let _ = CloseHandle(handle);
            opened.map_err(|e| err(format!("OpenSharedHandle: {e}")))?;
            Ok((
                d3d11,
                resource.ok_or_else(|| err("OpenSharedHandle gave no resource"))?,
            ))
        }
    }

    /// A single-plane texture of wgpu's device that wgpu renders into and the copy queue reads: simultaneous access,
    /// so it is never compressed and falls back to COMMON after each submission, where the copy queue promotes it to a
    /// copy source and wgpu's next render pass to a render target, with no barrier between the two queues.
    fn plane_texture(
        &self,
        dxgi: DXGI_FORMAT,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> Result<(ID3D12Resource, wgpu::Texture), ImportError> {
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Alignment: 0,
            Width: u64::from(size.0),
            Height: size.1,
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
        // SAFETY: a committed resource of wgpu's device with valid descriptors; wrapped below with the same format,
        // size, one mip and one sample, starting in COMMON (which UNINITIALIZED maps to).
        unsafe {
            self.d3d12
                .CreateCommittedResource(
                    &heap,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut resource,
                )
                .map_err(|e| err(format!("CreateCommittedResource(plane): {e}")))?;
            let resource =
                resource.ok_or_else(|| err("CreateCommittedResource gave no resource"))?;
            let extent = wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            };
            let hal = wgpu_hal::dx12::Device::texture_from_raw(
                resource.clone(),
                format,
                wgpu::TextureDimension::D2,
                extent,
                1,
                1,
            );
            let texture = self.device.create_texture_from_hal::<Dx12>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some("export plane"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                },
                wgpu::TextureUses::UNINITIALIZED,
            );
            Ok((resource, texture))
        }
    }

    /// A ring of `depth` slots for exported frames of `size` (even) in `format` (`PixelFormat::P010` or
    /// `PixelFormat::Nv12`): up to `depth` frames between wgpu's render and D3D11's copy into the encoder's frame.
    pub fn export_ring(
        &self,
        format: PixelFormat,
        size: (u32, u32),
        depth: usize,
    ) -> Result<ExportRing, ImportError> {
        if !size.0.is_multiple_of(2) || !size.1.is_multiple_of(2) {
            return Err(err(format!(
                "a 4:2:0 frame of {}x{} is not even-sized",
                size.0, size.1
            )));
        }
        let (dxgi_luma, wgpu_luma, dxgi_chroma, wgpu_chroma, dxgi_planar) = match format {
            PixelFormat::P010 => (
                DXGI_FORMAT_R16_UINT,
                wgpu::TextureFormat::R16Uint,
                DXGI_FORMAT_R16G16_UINT,
                wgpu::TextureFormat::Rg16Uint,
                DXGI_FORMAT_P010,
            ),
            PixelFormat::Nv12 => (
                DXGI_FORMAT_R8_UINT,
                wgpu::TextureFormat::R8Uint,
                DXGI_FORMAT_R8G8_UINT,
                wgpu::TextureFormat::Rg8Uint,
                DXGI_FORMAT_NV12,
            ),
            PixelFormat::P210 => {
                return Err(err(
                    "D3D11 export does not support P210 (ProRes is macOS-only)",
                ));
            }
        };
        let mut slots = Vec::with_capacity(depth);
        for _ in 0..depth.max(1) {
            let (luma, luma_texture) = self.plane_texture(dxgi_luma, wgpu_luma, size)?;
            let (chroma, chroma_texture) =
                self.plane_texture(dxgi_chroma, wgpu_chroma, (size.0 / 2, size.1 / 2))?;
            let (planar_11, planar_12) = self.shared_planar(dxgi_planar, size)?;
            // SAFETY: an allocator and a closed list of the copy type on wgpu's device.
            let (allocator, list) = unsafe {
                let allocator: ID3D12CommandAllocator = self
                    .d3d12
                    .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY)
                    .map_err(|e| err(format!("CreateCommandAllocator(copy): {e}")))?;
                let list: ID3D12GraphicsCommandList = self
                    .d3d12
                    .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)
                    .map_err(|e| err(format!("CreateCommandList(copy): {e}")))?;
                list.Close().map_err(|e| err(format!("Close: {e}")))?;
                (allocator, list)
            };
            slots.push(ExportSlot {
                planes: Planes {
                    luma: Plane::whole(luma_texture),
                    chroma: Plane::whole(chroma_texture),
                },
                luma,
                chroma,
                planar_12,
                planar_11,
                allocator,
                list,
                copied: 0,
                read: 0,
            });
        }
        // SAFETY: a copy queue and a fence of wgpu's device; the copy fence is shared with D3D11 like the bridge's.
        unsafe {
            let copy_queue: ID3D12CommandQueue = self
                .d3d12
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_COPY,
                    ..Default::default()
                })
                .map_err(|e| err(format!("CreateCommandQueue(copy): {e}")))?;
            let fence = || -> Result<ID3D12Fence, ImportError> {
                self.d3d12
                    .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                    .map_err(|e| err(format!("CreateFence: {e}")))
            };
            Ok(ExportRing {
                slots,
                next: 0,
                size,
                queue: self.queue.clone(),
                copy_queue,
                rendered: fence()?,
                rendered_last: 0,
                submitted: fence()?,
                copied: SharedFence::new(&self.d3d12, &self.d3d11)?,
                d3d11_done: self.d3d11_done.clone(),
                context: self.context.clone(),
                untracked: None,
                #[cfg(test)]
                fail_next_copy_signal: false,
            })
        }
    }
}

impl ExportRing {
    /// The next slot, once the copy queue has finished its last copy (it read the slot's planes and ran its list): a
    /// frame renders into its [`Self::planes`], then goes through [`Self::submit`], [`Self::copy`] and
    /// [`Self::to_encoder`]. Slots are taken in turn, so the frames reach the encoder in the order they were begun.
    pub fn begin(&mut self) -> Result<usize, ImportError> {
        self.tracked()?;
        let k = self.next;
        wait_fence(&self.copied.fence12, self.slots[k].copied)?;
        self.next = (k + 1) % self.slots.len();
        Ok(k)
    }

    /// The textures `LinearToYuv` renders slot `k`'s codes into (`R16Uint` and `Rg16Uint` for P010, the shapes of its
    /// planes).
    pub fn planes(&self, k: usize) -> &Planes {
        &self.slots[k].planes
    }

    /// An error once work was queued that no fence value tracks ([`Self::untracked`]).
    fn tracked(&self) -> Result<(), ImportError> {
        match &self.untracked {
            Some(why) => Err(err(format!("the export ring stopped: {why}"))),
            None => Ok(()),
        }
    }

    /// Records that the work just queued has no fence value to wait for, and answers the error.
    fn lose_track(&mut self, why: String) -> ImportError {
        self.untracked = Some(why.clone());
        err(why)
    }

    /// Submits `commands`, which render a slot's planes, on wgpu's queue, then has the queue signal the ring's
    /// `rendered` fence. The signal is queued once the submit has returned, so it follows the frame's render, whatever
    /// another thread submits on the queue meanwhile: a D3D12 queue runs its commands in order.
    pub fn submit(&mut self, commands: wgpu::CommandBuffer) -> Result<Rendered, ImportError> {
        let value = self.rendered_last + 1;
        // SAFETY: the queue is wgpu's DX12 queue; the fence is the ring's, of the same device.
        unsafe {
            self.queue
                .as_hal::<Dx12>()
                .ok_or_else(|| err("the wgpu queue is not DX12"))?
                .add_signal_fence(self.submitted.clone(), value);
        }
        self.queue.submit([commands]);
        // SAFETY: as above; the raw queue is free-threaded, and its signal follows the work submitted before it.
        unsafe {
            let queue = self
                .queue
                .as_hal::<Dx12>()
                .ok_or_else(|| err("the wgpu queue is not DX12"))?;
            if queue.remove_signal_fence(&self.submitted) {
                return Err(err("the export frame's render was not submitted"));
            }
            queue
                .as_raw()
                .Signal(&self.rendered, value)
                .map_err(|e| err(format!("Signal(rendered): {e}")))?;
        }
        self.rendered_last = value;
        Ok(Rendered {
            ring: self.rendered.as_raw() as usize,
            value,
        })
    }

    /// Records and runs slot `k`'s copy on the copy queue: after the render that signals `rendered` and after D3D11's
    /// last read of the slot's P010 texture, the two planes are copied into the texture's plane subresources. Answers
    /// the copy fence's value it signals.
    pub fn copy(&mut self, k: usize, rendered: Rendered) -> Result<u64, ImportError> {
        self.tracked()?;
        if rendered.ring != self.rendered.as_raw() as usize {
            return Err(err("the frame was rendered for another export ring"));
        }
        let slot = &self.slots[k];
        // the slot's allocator may be reset only once its last list has run (normally `begin` saw it already)
        wait_fence(&self.copied.fence12, slot.copied)?;
        let location = |resource: &ID3D12Resource, subresource: u32| D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: the location borrows the resource for the call: the copied pointer sits in a ManuallyDrop, so the
            // reference count is left as it is
            pResource: unsafe {
                std::mem::transmute_copy::<ID3D12Resource, ManuallyDrop<Option<ID3D12Resource>>>(
                    resource,
                )
            },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: subresource,
            },
        };
        let mut copied = self.copied.last.lock().unwrap_or_else(|e| e.into_inner());
        let value = *copied + 1;
        // SAFETY: the slot's allocator is free (above); the list records two plane copies between textures of
        // compatible formats (P010's plane 0 is R16, plane 1 R16G16; NV12's R8 and R8G8); the queue's waits order them
        // after the render and after D3D11's last read, and its signal follows them. Every waited value has been
        // signalled or is queued for signalling. Nothing runs before both waits are queued.
        let signalled = unsafe {
            slot.allocator
                .Reset()
                .map_err(|e| err(format!("Reset(allocator): {e}")))?;
            slot.list
                .Reset(&slot.allocator, None)
                .map_err(|e| err(format!("Reset(list): {e}")))?;
            let (luma_from, luma_to) = (location(&slot.luma, 0), location(&slot.planar_12, 0));
            let (chroma_from, chroma_to) =
                (location(&slot.chroma, 0), location(&slot.planar_12, 1));
            slot.list
                .CopyTextureRegion(&luma_to, 0, 0, 0, &luma_from, None);
            slot.list
                .CopyTextureRegion(&chroma_to, 0, 0, 0, &chroma_from, None);
            slot.list.Close().map_err(|e| err(format!("Close: {e}")))?;
            self.copy_queue
                .Wait(&self.rendered, rendered.value)
                .map_err(|e| err(format!("Wait(rendered): {e}")))?;
            self.copy_queue
                .Wait(&self.d3d11_done.fence12, slot.read)
                .map_err(|e| err(format!("Wait(read): {e}")))?;
            let list: ID3D12CommandList = slot.list.cast().map_err(err)?;
            self.copy_queue.ExecuteCommandLists(&[Some(list)]);
            self.copy_queue.Signal(&self.copied.fence12, value)
        };
        #[cfg(test)]
        let signalled = if std::mem::take(&mut self.fail_next_copy_signal) {
            Err(windows::Win32::Foundation::E_FAIL.into())
        } else {
            signalled
        };
        if let Err(e) = signalled {
            drop(copied);
            return Err(self.lose_track(format!(
                "Signal(copied) failed after the copy was queued: {e}"
            )));
        }
        *copied = value;
        drop(copied);
        self.slots[k].copied = value;
        Ok(value)
    }

    /// Whether the copy that signals `copied` ([`Self::copy`]) is done; an error if the device was removed.
    pub fn is_copied(&self, copied: u64) -> Result<bool, ImportError> {
        fence_passed(&self.copied.fence12, copied)
    }

    /// Returns once the copy that signals `copied` is done.
    pub fn wait_copied(&self, copied: u64) -> Result<(), ImportError> {
        wait_fence(&self.copied.fence12, copied)
    }

    /// Copies slot `k`'s P010 texture into the encoder's frame `target` (a D3D11 frame of the bridge's device) on the
    /// D3D11 immediate context, once the CPU has seen the slot's copy pass, so D3D11 never waits on the GPU. Answers
    /// where the encoder waits before it reads `target`.
    pub fn to_encoder<T: NativeSurface>(
        &mut self,
        k: usize,
        target: &T,
    ) -> Result<FenceWait, ImportError> {
        self.tracked()?;
        let data = target.raw() as *const *mut c_void;
        if data.is_null() {
            return Err(err("the target frame carries no D3D11 texture"));
        }
        // SAFETY: data[0] and data[1] of a live D3D11 frame (the caller holds it for the call)
        let (to, to_index) = unsafe {
            (
                ID3D11Texture2D::from_raw_borrowed(&*data)
                    .ok_or_else(|| err("the target frame has no texture"))?
                    .clone(),
                *data.add(1) as usize as u32,
            )
        };
        let slot = &self.slots[k];
        wait_fence(&self.copied.fence12, slot.copied)?;
        // SAFETY: the immediate context of the multithread-protected device; the wait is on a value the CPU saw pass,
        // so it never holds the context, and tells the driver D3D11's read follows the copy queue's write; the box
        // lies inside both textures.
        unsafe {
            self.context
                .Wait(&self.copied.fence11, slot.copied)
                .map_err(|e| err(format!("Wait(copied): {e}")))?;
            self.context.CopySubresourceRegion(
                &to,
                to_index,
                0,
                0,
                0,
                &slot.planar_11,
                0,
                Some(&D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: self.size.0,
                    bottom: self.size.1,
                    back: 1,
                }),
            );
        }
        match self.d3d11_done.signal_on(&self.context) {
            Ok(read) => {
                self.slots[k].read = read;
                Ok(self.d3d11_done.at(read))
            }
            Err(e) => Err(self.lose_track(format!(
                "{e} after the copy into the encoder's frame was queued"
            ))),
        }
    }

    /// One frame, rendered into slot `k`'s planes by the submission that signalled `rendered`, copied into the
    /// encoder's frame `target`, returning once D3D11's copy is done: the serial path of what [`Self::copy`] and
    /// [`Self::to_encoder`] do apart (proxies).
    pub fn export_frame<T: NativeSurface>(
        &mut self,
        k: usize,
        rendered: Rendered,
        target: &T,
    ) -> Result<(), ImportError> {
        let copied = self.copy(k, rendered)?;
        self.wait_copied(copied)?;
        self.to_encoder(k, target)?.wait()
    }
}

impl Drop for ExportRing {
    /// The copy queue and D3D11 may still read the slots' textures: they are released only after every copy and every
    /// read into an encoder's frame recorded on them is done (every one of those values was queued for signalling, so
    /// the waits end). When that cannot be known (work was queued whose signal failed, or a wait failed) and the device
    /// still works, they are leaked, with a line on stderr, rather than freed under the GPU. A removed device runs
    /// nothing more: its textures are released as on any drop.
    fn drop(&mut self) {
        let unknown = self.untracked.take().or_else(|| {
            self.slots.iter().find_map(|slot| {
                wait_fence(&self.copied.fence12, slot.copied)
                    .and_then(|()| wait_fence(&self.d3d11_done.fence12, slot.read))
                    .err()
                    .map(|e| e.to_string())
            })
        });
        let Some(why) = unknown else { return };
        if removed_reason(&self.copied.fence12).is_some() {
            return;
        }
        eprintln!(
            "[export] the export ring's textures are leaked, the GPU may still use them: {why}"
        );
        for slot in &self.slots {
            std::mem::forget((
                slot.luma.clone(),
                slot.chroma.clone(),
                slot.planar_12.clone(),
                slot.planar_11.clone(),
                slot.allocator.clone(),
                slot.list.clone(),
            ));
        }
        std::mem::forget((
            self.copy_queue.clone(),
            self.rendered.clone(),
            self.copied.fence11.clone(),
            self.copied.fence12.clone(),
            self.d3d11_done.fence12.clone(),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Gpu;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_USAGE_STAGING,
    };

    fn bridge() -> (Gpu, D3d11Bridge) {
        let gpu = Gpu::new(false).expect("the GPU");
        let bridge =
            D3d11Bridge::new(&gpu.adapter, &gpu.device, &gpu.queue).expect("the D3D11 bridge");
        (gpu, bridge)
    }

    /// A P010 frame of the bridge's D3D11 device standing in for the encoder's (data[0] its texture, data[1] its array
    /// slice), which the CPU can read.
    struct Target {
        data: [*mut c_void; 2],
        texture: ID3D11Texture2D,
    }

    // SAFETY: a COM texture of the multithread-protected device.
    unsafe impl Send for Target {}
    unsafe impl Sync for Target {}

    // SAFETY: raw() points at data[0] and data[1] as a D3D11 frame's do, valid while the target is.
    unsafe impl NativeSurface for Target {
        fn raw(&self) -> *mut c_void {
            self.data.as_ptr() as *mut c_void
        }
    }

    impl Target {
        fn new(bridge: &D3d11Bridge, size: (u32, u32)) -> Self {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_P010,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut texture = None;
            // SAFETY: a plain texture of the bridge's device.
            unsafe {
                bridge
                    .d3d11
                    .CreateTexture2D(&desc, None, Some(&mut texture))
            }
            .expect("a P010 staging texture");
            let texture = texture.expect("a texture");
            Self {
                data: [texture.as_raw(), std::ptr::null_mut()],
                texture,
            }
        }

        /// The first luma word copied in.
        fn first_luma(&self, bridge: &D3d11Bridge) -> u16 {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: a staging texture of the bridge's device, mapped for reading and unmapped after one read.
            unsafe {
                bridge
                    .context
                    .Map(&self.texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .expect("Map");
                let word = *(mapped.pData as *const u16);
                bridge.context.Unmap(&self.texture, 0);
                word
            }
        }
    }

    /// The compute loop's length: a few milliseconds of one GPU thread.
    const SPIN_STEPS: u32 = 2_000_000;

    const SPIN: &str = r"
        @group(0) @binding(0) var<storage, read_write> data: array<u32, 4>;
        @compute @workgroup_size(1)
        fn spin() {
            var x = data[0];
            for (var i = 0u; i < data[3]; i++) {
                x = x * 1664525u + 1013904223u;
            }
            data[2] = x;
            data[1] = data[0];
        }
    ";

    const WRITE: &str = r"
        @group(0) @binding(0) var<storage, read> data: array<u32, 4>;
        @vertex
        fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
            let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
            return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
        }
        @fragment
        fn fs() -> @location(0) vec4<u32> {
            return vec4<u32>(data[1], 0u, 0u, 0u);
        }
    ";

    /// A render that writes a P010 slot's luma words only after a long compute pass whose result they read, so it is
    /// still running well after its submit returned.
    struct SlowRender {
        spin: wgpu::ComputePipeline,
        write: wgpu::RenderPipeline,
        spin_bind: wgpu::BindGroup,
        write_bind: wgpu::BindGroup,
        data: wgpu::Buffer,
    }

    impl SlowRender {
        fn new(device: &wgpu::Device) -> Self {
            let data = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("slow render"),
                size: 16,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let spin_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("spin"),
                source: wgpu::ShaderSource::Wgsl(SPIN.into()),
            });
            let spin = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("spin"),
                layout: None,
                module: &spin_module,
                entry_point: Some("spin"),
                compilation_options: Default::default(),
                cache: None,
            });
            let write_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("write"),
                source: wgpu::ShaderSource::Wgsl(WRITE.into()),
            });
            let write = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("write"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &write_module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &write_module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::TextureFormat::R16Uint.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            let bind = |layout: &wgpu::BindGroupLayout| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: data.as_entire_binding(),
                    }],
                })
            };
            Self {
                spin_bind: bind(&spin.get_bind_group_layout(0)),
                write_bind: bind(&write.get_bind_group_layout(0)),
                spin,
                write,
                data,
            }
        }

        /// The commands that write `value` into every luma word of `planes`.
        fn commands(
            &self,
            device: &wgpu::Device,
            queue: &wgpu::Queue,
            planes: &Planes,
            value: u32,
        ) -> wgpu::CommandBuffer {
            let words: Vec<u8> = [value, 0, 0, SPIN_STEPS]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect();
            queue.write_buffer(&self.data, 0, &words);
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("spin"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.spin);
                pass.set_bind_group(0, &self.spin_bind, &[]);
                pass.dispatch_workgroups(1, 1, 1);
            }
            {
                let view = planes.luma.texture.create_view(&Default::default());
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("write"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                pass.set_pipeline(&self.write);
                pass.set_bind_group(0, &self.write_bind, &[]);
                pass.draw(0..3, 0..1);
            }
            encoder.finish()
        }
    }

    /// Finding 1 of the ring's review: another thread submitting on wgpu's queue while the export renders must not
    /// let a frame's copy start before its render is done. Every frame's luma words reach the encoder's frame.
    #[test]
    fn a_frame_is_copied_after_its_render_while_another_thread_submits_on_the_queue() {
        let (gpu, bridge) = bridge();
        let size = (64, 64);
        let mut ring = bridge
            .export_ring(PixelFormat::P010, size, 1)
            .expect("an export ring");
        let target = Target::new(&bridge, size);
        let slow = SlowRender::new(&gpu.device);
        let stop = Arc::new(AtomicBool::new(false));
        let other = {
            let queue = gpu.queue.clone();
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut submits = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    queue.submit(std::iter::empty());
                    submits += 1;
                }
                submits
            })
        };
        let mut wrong = Vec::new();
        for value in 1..=40u32 {
            let k = ring.begin().expect("a slot");
            let commands = slow.commands(&gpu.device, &gpu.queue, ring.planes(k), value);
            let rendered = ring.submit(commands).expect("the render submitted");
            let copied = ring.copy(k, rendered).expect("the copy queued");
            ring.wait_copied(copied).expect("the copy done");
            ring.to_encoder(k, &target)
                .expect("the read into the target queued")
                .wait()
                .expect("the read into the target done");
            let got = target.first_luma(&bridge);
            if u32::from(got) != value {
                wrong.push((value, got));
            }
        }
        stop.store(true, Ordering::Relaxed);
        let submits = other.join().expect("the other thread");
        assert!(submits > 0, "the other thread never submitted");
        assert!(
            wrong.is_empty(),
            "frames copied before their render finished (frame, word copied): {wrong:?}"
        );
    }

    /// Submits a render that clears the next slot's luma plane.
    fn clear_frame(gpu: &Gpu, ring: &mut ExportRing) -> (usize, Result<Rendered, ImportError>) {
        let k = ring.begin().expect("a slot");
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let view = ring.planes(k).luma.texture.create_view(&Default::default());
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        (k, ring.submit(encoder.finish()))
    }

    /// The references a COM object holds, not counting the one this call takes.
    fn references(object: &impl Interface) -> u32 {
        let unknown: windows::core::IUnknown = object.cast().expect("IUnknown");
        // SAFETY: one AddRef and one Release of a live object.
        unsafe {
            let vtable = Interface::vtable(&unknown);
            (vtable.AddRef)(Interface::as_raw(&unknown));
            (vtable.Release)(Interface::as_raw(&unknown)) - 1
        }
    }

    /// Finding 2: once a copy was queued and its signal failed, nothing tells when the copy queue is done with the
    /// slot's textures: the ring takes no more frames and its drop keeps them (on a working device), where a ring whose
    /// work was all signalled gives them back.
    #[test]
    fn a_ring_whose_copy_signal_failed_takes_no_more_frames_and_keeps_its_textures() {
        let (gpu, bridge) = bridge();
        let ring_of = || {
            bridge
                .export_ring(PixelFormat::P010, (64, 64), 1)
                .expect("an export ring")
        };
        let held = |ring: &ExportRing| (ring.slots[0].planar_12.clone(), ring.copy_queue.clone());

        let mut ring = ring_of();
        let (k, rendered) = clear_frame(&gpu, &mut ring);
        let copied = ring
            .copy(k, rendered.expect("the render submitted"))
            .expect("the copy queued");
        ring.wait_copied(copied).expect("the copy done");
        let (planar, queue) = held(&ring);
        let before = (references(&planar), references(&queue));
        drop(ring);
        assert_eq!(
            (references(&planar), references(&queue)),
            (before.0 - 1, before.1 - 1),
            "a ring whose work was all signalled kept its textures"
        );

        let mut ring = ring_of();
        let (k, rendered) = clear_frame(&gpu, &mut ring);
        ring.fail_next_copy_signal = true;
        assert!(
            ring.copy(k, rendered.expect("the render submitted"))
                .is_err()
        );
        assert!(
            ring.begin().is_err(),
            "the ring took a frame after losing track of a copy"
        );
        let (planar, queue) = held(&ring);
        let before = (references(&planar), references(&queue));
        drop(ring);
        assert_eq!(
            (references(&planar), references(&queue)),
            before,
            "the ring released textures a copy it lost track of may still use"
        );
    }

    /// A render wgpu did not submit (here on a device destroyed under the ring) is an error, not a `Rendered` for
    /// planes nobody drew.
    #[test]
    fn a_render_wgpu_did_not_submit_is_an_error() {
        let (gpu, bridge) = bridge();
        let mut ring = bridge
            .export_ring(PixelFormat::P010, (64, 64), 1)
            .expect("an export ring");
        gpu.device.destroy();
        let (_, rendered) = clear_frame(&gpu, &mut ring);
        assert!(
            rendered.is_err(),
            "a render never submitted was taken as rendered"
        );
    }

    /// Finding 3: a removed device's fences read `u64::MAX` (here signalled by hand on a live device), which is no
    /// completion: the encoder must not be handed a frame on it.
    #[test]
    fn a_fence_reading_u64_max_is_an_error_not_a_completion() {
        let (_gpu, bridge) = bridge();
        // SAFETY: a fence of the bridge's D3D12 device, signalled from the CPU.
        let fence: ID3D12Fence = unsafe {
            let fence: ID3D12Fence = bridge
                .d3d12
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .expect("a fence");
            fence.Signal(u64::MAX).expect("signalled");
            fence
        };
        let answer = FenceWait { fence, value: 1 }.wait();
        assert!(
            answer.is_err(),
            "a fence at u64::MAX was taken for the copy's completion"
        );
    }

    #[test]
    fn slot_pool_evicts_lru_across_resolutions_and_caps_per_key() {
        let mut pool =
            SlotPool::with_limits(2, 16, slot_bytes(PixelFormat::P010, (3840, 2160)) * 2);
        // 4K P010 fits twice; inserting a 3rd 4K slot evicts the oldest via per-key cap.
        pool.put(PixelFormat::P010, (3840, 2160), 1u32);
        pool.put(PixelFormat::P010, (3840, 2160), 2u32);
        pool.put(PixelFormat::P010, (3840, 2160), 3u32);
        assert_eq!(pool.slots.len(), 2);
        assert_eq!(pool.take(PixelFormat::P010, (3840, 2160)), Some(3));
        assert_eq!(pool.take(PixelFormat::P010, (3840, 2160)), Some(2));
        assert_eq!(pool.take(PixelFormat::P010, (3840, 2160)), None);

        // Switching to 720p proxy after 4K evicts stale 4K entries once byte budget is exceeded.
        pool.put(PixelFormat::P010, (3840, 2160), 10);
        pool.put(PixelFormat::P010, (3840, 2160), 11);
        pool.put(PixelFormat::Nv12, (1280, 720), 20);
        assert!(pool.bytes <= pool.max_bytes);
        assert_eq!(pool.take(PixelFormat::Nv12, (1280, 720)), Some(20));
        assert_eq!(pool.take(PixelFormat::P010, (3840, 2160)), Some(11));
        assert_eq!(pool.take(PixelFormat::P010, (3840, 2160)), None);
    }
}
