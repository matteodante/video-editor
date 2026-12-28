use super::{FrameLease, ImportError, ImportPath, Plane, Planes};
use editor_types::{FrameInfo, NativeSurface, PixelFormat};
use std::any::Any;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wgpu_hal::api::Dx12;
use windows::Win32::Foundation::{
    CloseHandle, GENERIC_ALL, HANDLE, HMODULE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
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
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::Interface;

fn copy_box(size: (u32, u32)) -> D3D11_BOX {
    D3D11_BOX {
        left: 0,
        top: 0,
        front: 0,
        right: size.0,
        bottom: size.1,
        back: 1,
    }
}

/// # Safety
/// `surface` must be a live D3D11 frame surface storing `ID3D11Texture2D` in `data[0]` and slice index in `data[1]`.
unsafe fn d3d11_surface_texture<T: NativeSurface>(
    surface: &T,
    missing_msg: &str,
) -> Result<(ID3D11Texture2D, u32), ImportError> {
    let data = surface.raw() as *const *mut c_void;
    if data.is_null() {
        return Err(err(missing_msg));
    }
    // SAFETY: caller guarantees `data[0]` and `data[1]` belong to a live D3D11 frame.
    unsafe {
        Ok((
            ID3D11Texture2D::from_raw_borrowed(&*data)
                .ok_or_else(|| err("the frame has no texture"))?
                .clone(),
            *data.add(1) as usize as u32,
        ))
    }
}

/// # Safety
/// `resource` must be a committed D3D12 texture on `device` matching `format` and `size` in COMMON state.
unsafe fn wrap_d3d12_texture(
    device: &wgpu::Device,
    resource: ID3D12Resource,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    label: &'static str,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    let extent = wgpu::Extent3d {
        width: size.0,
        height: size.1,
        depth_or_array_layers: 1,
    };
    // SAFETY: caller guarantees descriptor matches `resource`.
    unsafe {
        let hal = wgpu_hal::dx12::Device::texture_from_raw(
            resource,
            format,
            wgpu::TextureDimension::D2,
            extent,
            1,
            1,
        );
        device.create_texture_from_hal::<Dx12>(
            hal,
            &wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            },
            wgpu::TextureUses::UNINITIALIZED,
        )
    }
}

fn err(what: impl std::fmt::Display) -> ImportError {
    ImportError(what.to_string())
}

pub fn adapter_memory_bytes(adapter: &wgpu::Adapter) -> Option<(usize, usize)> {
    // SAFETY: only queries the DXGI adapter's description.
    let hal = unsafe { adapter.as_hal::<Dx12>() }?;
    let dxgi: IDXGIAdapter = hal.as_raw().cast().ok()?;
    // SAFETY: GetDesc reads a POD adapter description.
    let desc = unsafe { dxgi.GetDesc() }.ok()?;
    Some((desc.DedicatedVideoMemory, desc.SharedSystemMemory))
}

pub fn device_removed_reason(device: &wgpu::Device) -> Option<String> {
    // SAFETY: only queries the device's state.
    let hal = unsafe { device.as_hal::<Dx12>() }?;
    match unsafe { hal.raw_device().GetDeviceRemovedReason() } {
        Ok(()) => None,
        Err(e) => Some(format!("{e}")),
    }
}

fn d3d11_removed_reason(d3d11: &ID3D11Device) -> Option<String> {
    // SAFETY: only queries the D3D11 device's removed state.
    match unsafe { d3d11.GetDeviceRemovedReason() } {
        Ok(()) => None,
        Err(e) => Some(format!("D3D11 device removed: {e}")),
    }
}

struct EventHandle(HANDLE);

impl Drop for EventHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an owned Win32 event handle created by `CreateEventW`.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Debug)]
pub struct OwnedD3d11Device(ID3D11Device);

// SAFETY: `ID3D11Device` in `D3d11Bridge` has multithread protection enabled and COM refcounting is thread-safe.
unsafe impl Send for OwnedD3d11Device {}
unsafe impl Sync for OwnedD3d11Device {}

// SAFETY: `self.0` holds one owned COM reference to the bridge's multithread-protected D3D11 device; `into_raw`
// transfers that reference without releasing it, while `Drop` releases it if `into_raw` is not called.
unsafe impl editor_types::NativeDecoderDevice for OwnedD3d11Device {
    fn into_raw(self) -> *mut c_void {
        self.0.into_raw()
    }
}

impl OwnedD3d11Device {
    pub fn as_d3d11(&self) -> &ID3D11Device {
        &self.0
    }
}

struct SharedSlot {
    format: PixelFormat,
    size: (u32, u32),
    d3d11: ID3D11Texture2D,
    texture: wgpu::Texture,
}

// SAFETY: COM pointers to free-threaded D3D11 and D3D12 objects; the D3D11 device is multithread-protected.
unsafe impl Send for SharedSlot {}
unsafe impl Sync for SharedSlot {}

const MAX_IDLE_SLOTS_PER_KEY: usize = 4;
const MAX_IDLE_SLOTS: usize = 32;
const MAX_IDLE_POOL_BYTES: u64 = 128 * 1024 * 1024;

fn slot_pool_limits_for_vram(usable_vram_bytes: Option<u64>) -> (usize, usize, u64) {
    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;
    match usable_vram_bytes {
        Some(v) if v <= 6 * GIB => (2, 16, 64 * MIB),
        Some(v) if v <= 8 * GIB => (3, 24, 96 * MIB),
        _ => (MAX_IDLE_SLOTS_PER_KEY, MAX_IDLE_SLOTS, MAX_IDLE_POOL_BYTES),
    }
}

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

impl<T> SlotPool<T> {
    fn with_limits(max_per_key: usize, max_slots: usize, max_bytes: u64) -> Self {
        let slots = VecDeque::new();
        Self {
            slots,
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

struct SharedFence {
    fence11: ID3D11Fence,
    fence12: ID3D12Fence,
    d3d11: ID3D11Device,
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
            d3d11: d3d11.clone(),
            last: Mutex::new(0),
        })
    }

    fn signal_on(&self, context: &ID3D11DeviceContext4) -> Result<u64, ImportError> {
        if let Some(why) = d3d11_removed_reason(&self.d3d11) {
            return Err(err(why));
        }
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let value = *last + 1;
        // SAFETY: the immediate context of the multithread-protected device that opened the fence.
        unsafe {
            context
                .Signal(&self.fence11, value)
                .map_err(|e| err(format!("Signal: {e}")))?;
            context.Flush();
        }
        if let Some(why) = d3d11_removed_reason(&self.d3d11) {
            return Err(err(why));
        }
        *last = value;
        Ok(value)
    }

    fn at(&self, value: u64) -> FenceWait {
        FenceWait {
            fence: self.fence12.clone(),
            d3d11: self.d3d11.clone(),
            value,
        }
    }
}

pub struct FenceWait {
    fence: ID3D12Fence,
    d3d11: ID3D11Device,
    value: u64,
}

// SAFETY: a free-threaded COM fence and multithread-protected D3D11 device.
unsafe impl Send for FenceWait {}

impl FenceWait {
    pub fn wait(&self) -> Result<(), ImportError> {
        wait_fence_with_d3d11(&self.fence, &self.d3d11, self.value)
    }
}

fn completed(fence: &ID3D12Fence) -> Result<u64, ImportError> {
    // SAFETY: a live fence.
    let value = unsafe { fence.GetCompletedValue() };
    if value == u64::MAX {
        let why = removed_reason(fence).unwrap_or_else(|| "its fence reads u64::MAX".into());
        return Err(err(format!("the GPU device was removed: {why}")));
    }
    Ok(value)
}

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

fn wait_fence_dx12(fence: &ID3D12Fence, value: u64) -> Result<(), ImportError> {
    if completed(fence)? >= value {
        return Ok(());
    }
    // SAFETY: manual-reset Win32 event closed by `EventHandle::drop`; `SetEventOnCompletion` signals it
    // when the DX12 fence reaches `value` or when the DX12 device is removed.
    let event = EventHandle(
        unsafe { CreateEventW(None, true, false, None) }
            .map_err(|e| err(format!("CreateEventW: {e}")))?,
    );
    unsafe { fence.SetEventOnCompletion(value, event.0) }
        .map_err(|e| err(format!("SetEventOnCompletion: {e}")))?;
    loop {
        let waited = unsafe { WaitForSingleObject(event.0, INFINITE) };
        if waited == WAIT_OBJECT_0 {
            if completed(fence)? >= value {
                return Ok(());
            }
            continue;
        }
        return Err(err(format!(
            "WaitForSingleObject(dx12 fence) failed ({})",
            waited.0
        )));
    }
}

fn check_d3d11(d3d11: &ID3D11Device) -> Result<(), ImportError> {
    match d3d11_removed_reason(d3d11) {
        Some(why) => Err(err(why)),
        None => Ok(()),
    }
}

fn wait_fence_with_d3d11(
    fence: &ID3D12Fence,
    d3d11: &ID3D11Device,
    value: u64,
) -> Result<(), ImportError> {
    if completed(fence)? >= value {
        return check_d3d11(d3d11);
    }
    check_d3d11(d3d11)?;
    // SAFETY: manual-reset Win32 event closed by `EventHandle::drop`; `SetEventOnCompletion` signals it on completion
    // or D3D12 device removal, while the 50 ms wait polls D3D11-only removal so a dead D3D11 device never hangs.
    let event = EventHandle(
        unsafe { CreateEventW(None, true, false, None) }
            .map_err(|e| err(format!("CreateEventW: {e}")))?,
    );
    unsafe { fence.SetEventOnCompletion(value, event.0) }
        .map_err(|e| err(format!("SetEventOnCompletion: {e}")))?;
    loop {
        let waited = unsafe { WaitForSingleObject(event.0, 50) };
        if waited == WAIT_OBJECT_0 {
            completed(fence)?;
            return check_d3d11(d3d11);
        }
        if waited == WAIT_TIMEOUT {
            if completed(fence)? >= value {
                return check_d3d11(d3d11);
            }
            check_d3d11(d3d11)?;
            continue;
        }
        return Err(err(format!(
            "WaitForSingleObject(fence) failed ({})",
            waited.0
        )));
    }
}

fn drain_fence_for_drop(
    fence: &ID3D12Fence,
    target: u64,
    d3d11: Option<&ID3D11Device>,
) -> Result<(), String> {
    let first = match d3d11 {
        Some(dev) => wait_fence_with_d3d11(fence, dev, target),
        None => wait_fence_dx12(fence, target),
    };
    let Err(err) = first else { return Ok(()) };
    if removed_reason(fence).is_some() || d3d11.and_then(d3d11_removed_reason).is_some() {
        return Err(err.to_string());
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        match completed(fence) {
            Ok(v) if v >= target => return Ok(()),
            Ok(_) if d3d11.and_then(d3d11_removed_reason).is_some() => return Err(err.to_string()),
            Ok(_) => std::thread::sleep(Duration::from_millis(1)),
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(err.to_string())
}

fn fence_passed(fence: &ID3D12Fence, value: u64) -> Result<bool, ImportError> {
    Ok(completed(fence)? >= value)
}

pub struct D3d11Bridge {
    vendor_id: u32,
    device: wgpu::Device,
    queue: wgpu::Queue,
    queue_submit: Arc<Mutex<()>>,
    d3d12: ID3D12Device,
    d3d11: ID3D11Device,
    context: ID3D11DeviceContext4,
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
) -> Result<(ID3D11Device, ID3D11DeviceContext4, Arc<Mutex<()>>), ImportError> {
    let mut cached = DECODER_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(made) = cached.as_mut()
        && made.d3d12 == *d3d12
    {
        made.bridges += 1;
        return Ok((
            made.d3d11.clone(),
            made.context.clone(),
            Arc::clone(&made.queue_submit),
        ));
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
        let queue_submit = Arc::new(Mutex::new(()));
        *cached = Some(DecoderDevice {
            d3d12: d3d12.clone(),
            d3d11: d3d11.clone(),
            context: context.clone(),
            queue_submit: Arc::clone(&queue_submit),
            bridges: 1,
        });
        Ok((d3d11, context, queue_submit))
    }
}

// SAFETY: as SharedSlot; the immediate context is used under the device's multithread protection.
unsafe impl Send for D3d11Bridge {}
unsafe impl Sync for D3d11Bridge {}

/// # Safety
/// `context` must be the multithread-protected immediate context of `d3d11`.
unsafe fn flush_and_trim(
    d3d11: &ID3D11Device,
    context: &ID3D11DeviceContext4,
    clear: bool,
    trim: bool,
) {
    // SAFETY: caller ensures `d3d11` and `context` are live; `clear` only runs when idle.
    unsafe {
        if clear {
            context.ClearState();
        }
        context.Flush();
        if trim && let Ok(dxgi) = d3d11.cast::<IDXGIDevice3>() {
            dxgi.Trim();
        }
    }
}

impl D3d11Bridge {
    /// Flushes deferred D3D11 destructions and asks DXGI to trim driver-retained surfaces.
    pub fn trim_decoder_memory(&self) {
        // SAFETY: the immediate context is valid while `self` is alive and multithread-protected.
        unsafe { flush_and_trim(&self.d3d11, &self.context, false, true) };
    }
}

impl Drop for D3d11Bridge {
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
        // SAFETY: immediate context is valid while `self` is; `last` means no other bridge uses it.
        unsafe { flush_and_trim(&self.d3d11, &self.context, last, last) };
    }
}

struct DecoderDevice {
    d3d12: ID3D12Device,
    d3d11: ID3D11Device,
    context: ID3D11DeviceContext4,
    queue_submit: Arc<Mutex<()>>,
    bridges: usize,
}

// SAFETY: free-threaded COM objects; the D3D11 device is multithread-protected (`D3d11Bridge::new`).
unsafe impl Send for DecoderDevice {}

static DECODER_DEVICE: Mutex<Option<DecoderDevice>> = Mutex::new(None);

pub fn trim_if_idle() {
    let cached = DECODER_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(made) = cached.as_ref()
        && made.bridges == 0
    {
        // SAFETY: no bridge is active on this device.
        unsafe { flush_and_trim(&made.d3d11, &made.context, true, true) };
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
            let (d3d11, context, queue_submit) = decoder_device(&dxgi, &d3d12)?;
            let d3d11_done = match SharedFence::new(&d3d12, &d3d11) {
                Ok(fence) => fence,
                Err(e) => {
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
            let usable_vram = adapter_memory_bytes(adapter).map(|(d, s)| {
                let d = d as u64;
                if d >= 1024 * 1024 * 1024 {
                    d
                } else {
                    d.saturating_add(s as u64)
                }
            });
            let (max_per_key, max_slots, max_bytes) = slot_pool_limits_for_vram(usable_vram);
            Ok(Self {
                vendor_id: adapter.get_info().vendor,
                device: device.clone(),
                queue: queue.clone(),
                queue_submit,
                d3d12,
                d3d11,
                context,
                d3d11_done: Arc::new(d3d11_done),
                pool: Arc::new(Mutex::new(SlotPool::with_limits(
                    max_per_key,
                    max_slots,
                    max_bytes,
                ))),
            })
        }
    }

    pub fn vendor_id(&self) -> u32 {
        self.vendor_id
    }

    pub fn decoder_device(&self) -> OwnedD3d11Device {
        OwnedD3d11Device(self.d3d11.clone())
    }

    fn slot(&self, format: PixelFormat, size: (u32, u32)) -> Result<SharedSlot, ImportError> {
        if let Some(slot) = self
            .pool
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take(format, size)
        {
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
        let (d3d11, resource) = self.shared_planar(dxgi, size)?;
        // SAFETY: `resource` is a committed D3D12 resource opened from `d3d11` matching `wgpu_format` and `size`.
        let texture = unsafe {
            wrap_d3d12_texture(
                &self.device,
                resource,
                wgpu_format,
                size,
                "decoded frame, shared",
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            )
        };
        Ok(SharedSlot {
            format,
            size,
            d3d11,
            texture,
        })
    }

    pub fn import_surface<S: NativeSurface + Send + 'static>(
        &self,
        surface: S,
        info: FrameInfo,
    ) -> Result<FrameLease, ImportError> {
        // SAFETY: `surface` is a live D3D11 frame owned by this call.
        let (source, index) =
            unsafe { d3d11_surface_texture(&surface, "the frame carries no D3D11 texture")? };
        let size = (
            info.width.next_multiple_of(2),
            info.height.next_multiple_of(2),
        );
        check_d3d11(&self.d3d11)?;
        let slot = self.slot(info.format, size)?;
        let region = copy_box(size);
        // SAFETY: immediate context of the multithread-protected device; source and shared textures belong to it.
        {
            let _submit_guard = self.queue_submit.lock().unwrap_or_else(|e| e.into_inner());
            unsafe {
                self.context.CopySubresourceRegion(
                    &slot.d3d11,
                    0,
                    0,
                    0,
                    0,
                    &source,
                    index,
                    Some(&region),
                );
                let value = self.d3d11_done.signal_on(&self.context)?;
                self.queue
                    .as_hal::<Dx12>()
                    .ok_or_else(|| err("the wgpu queue is not DX12"))?
                    .add_wait_fence(self.d3d11_done.fence12.clone(), value);
            }
        }
        // Release decoder surface now: D3D11 immediate context orders subsequent decodes after the copy.
        drop(source);
        drop(surface);
        let texture = slot.texture.clone();
        let (luma, chroma) = match info.format {
            PixelFormat::Nv12 => (wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm),
            PixelFormat::P010
                if self
                    .device
                    .features()
                    .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) =>
            {
                (
                    wgpu::TextureFormat::R16Unorm,
                    wgpu::TextureFormat::Rg16Unorm,
                )
            }
            PixelFormat::P010 => (wgpu::TextureFormat::R16Uint, wgpu::TextureFormat::Rg16Uint),
            PixelFormat::P210 => {
                return Err(err("D3D11 hardware interop does not support P210 yet"));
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

/// Multi-slot D3D12->D3D11 export ring: wgpu renders planar Y/UV -> copy queue writes shared planar
/// texture -> D3D11 immediate context copies into the encoder frame, ordered by per-queue fences.
pub struct ExportRing {
    slots: Vec<ExportSlot>,
    next: usize,
    size: (u32, u32),
    device: wgpu::Device,
    queue: wgpu::Queue,
    queue_submit: Arc<Mutex<()>>,
    d3d11: ID3D11Device,
    copy_queue: ID3D12CommandQueue,
    rendered: ID3D12Fence,
    rendered_last: u64,
    submitted: ID3D12Fence,
    copied: SharedFence,
    d3d11_done: Arc<SharedFence>,
    context: ID3D11DeviceContext4,
    stopped: Option<String>,
    dx12_copy_untracked: bool,
    d3d11_read_untracked: bool,
    #[cfg(test)]
    fail_next_copy_signal: bool,
}

pub struct ExportSlot {
    pub planes: Planes,
    luma: ID3D12Resource,
    chroma: ID3D12Resource,
    planar_12: ID3D12Resource,
    planar_11: ID3D11Texture2D,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    copied: u64,
    read: u64,
}

// SAFETY: COM pointers to free-threaded D3D11 and D3D12 objects; the D3D11 device is multithread-protected and the
// ring is used by one thread at a time (`&mut self`).
unsafe impl Send for ExportRing {}

#[derive(Debug)]
pub struct Rendered {
    ring: usize,
    value: u64,
}

impl D3d11Bridge {
    /// A shared planar texture (NV12/P010) created on D3D11 and opened on D3D12.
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
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0)
                as u32,
            ..Default::default()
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

    /// Single-plane simultaneous-access render-target texture on wgpu's DX12 device (COMMON between queues).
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
            ..Default::default()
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
            let texture = wrap_d3d12_texture(
                &self.device,
                resource.clone(),
                format,
                size,
                "export plane",
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            );
            Ok((resource, texture))
        }
    }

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
                device: self.device.clone(),
                queue: self.queue.clone(),
                queue_submit: self.queue_submit.clone(),
                d3d11: self.d3d11.clone(),
                copy_queue,
                rendered: fence()?,
                rendered_last: 0,
                submitted: fence()?,
                copied: SharedFence::new(&self.d3d12, &self.d3d11)?,
                d3d11_done: self.d3d11_done.clone(),
                context: self.context.clone(),
                stopped: None,
                dx12_copy_untracked: false,
                d3d11_read_untracked: false,
                #[cfg(test)]
                fail_next_copy_signal: false,
            })
        }
    }
}

impl ExportRing {
    pub fn begin(&mut self) -> Result<usize, ImportError> {
        self.tracked()?;
        if let Some(why) = d3d11_removed_reason(&self.d3d11) {
            return Err(self.stop(why));
        }
        let k = self.next;
        wait_fence_with_d3d11(&self.copied.fence12, &self.d3d11, self.slots[k].copied)?;
        self.next = (k + 1) % self.slots.len();
        Ok(k)
    }

    pub fn planes(&self, k: usize) -> &Planes {
        &self.slots[k].planes
    }

    fn tracked(&self) -> Result<(), ImportError> {
        match &self.stopped {
            Some(why) => Err(err(format!("the export ring stopped: {why}"))),
            None => Ok(()),
        }
    }

    fn stop(&mut self, why: String) -> ImportError {
        self.stopped = Some(why.clone());
        err(why)
    }

    pub fn submit(&mut self, commands: wgpu::CommandBuffer) -> Result<Rendered, ImportError> {
        self.tracked()?;
        if let Some(why) = device_removed_reason(&self.device) {
            return Err(self.stop(format!("the GPU device was removed: {why}")));
        }
        if let Some(why) = d3d11_removed_reason(&self.d3d11) {
            return Err(self.stop(why));
        }
        let submit_lock = Arc::clone(&self.queue_submit);
        let _submit_guard = submit_lock.lock().unwrap_or_else(|e| e.into_inner());
        let value = self.rendered_last + 1;
        // SAFETY: the queue is wgpu's DX12 queue; the fence is the ring's, of the same device.
        // Holding `queue_submit` binds the pending signal fence and raw `Signal` to this `submit` call.
        unsafe {
            self.queue
                .as_hal::<Dx12>()
                .ok_or_else(|| err("the wgpu queue is not DX12"))?
                .add_signal_fence(self.submitted.clone(), value);
        }
        self.queue.submit([commands]);
        // SAFETY: as above; the raw queue is free-threaded, and its signal follows the work submitted before it.
        let submit_outcome = unsafe {
            let queue = self
                .queue
                .as_hal::<Dx12>()
                .ok_or_else(|| err("the wgpu queue is not DX12"))?;
            if queue.remove_signal_fence(&self.submitted) {
                Err("the export frame's render was not submitted".to_string())
            } else {
                queue
                    .as_raw()
                    .Signal(&self.rendered, value)
                    .map_err(|e| format!("Signal(rendered): {e}"))
            }
        };
        drop(_submit_guard);
        if let Err(reason) = submit_outcome {
            return Err(self.stop(reason));
        }
        self.rendered_last = value;
        Ok(Rendered {
            ring: self.rendered.as_raw() as usize,
            value,
        })
    }

    pub fn copy(&mut self, k: usize, rendered: Rendered) -> Result<u64, ImportError> {
        self.tracked()?;
        if rendered.ring != self.rendered.as_raw() as usize {
            return Err(err("the frame was rendered for another export ring"));
        }
        let slot = &self.slots[k];
        wait_fence_with_d3d11(&self.copied.fence12, &self.d3d11, slot.copied)?;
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
            self.dx12_copy_untracked = true;
            return Err(self.stop(format!(
                "Signal(copied) failed after the copy was queued: {e}"
            )));
        }
        *copied = value;
        drop(copied);
        self.slots[k].copied = value;
        Ok(value)
    }

    pub fn is_copied(&self, copied: u64) -> Result<bool, ImportError> {
        if let Some(why) = d3d11_removed_reason(&self.d3d11) {
            return Err(err(why));
        }
        fence_passed(&self.copied.fence12, copied)
    }

    pub fn wait_copied(&self, copied: u64) -> Result<(), ImportError> {
        wait_fence_with_d3d11(&self.copied.fence12, &self.d3d11, copied)
    }

    pub fn to_encoder<T: NativeSurface>(
        &mut self,
        k: usize,
        target: &T,
    ) -> Result<FenceWait, ImportError> {
        self.tracked()?;
        if let Some(why) = d3d11_removed_reason(&self.d3d11) {
            return Err(self.stop(why));
        }
        // SAFETY: `target` is a live D3D11 frame owned by the caller for this call.
        let (to, to_index) =
            unsafe { d3d11_surface_texture(target, "the target frame carries no D3D11 texture")? };
        let slot = &self.slots[k];
        wait_fence_with_d3d11(&self.copied.fence12, &self.d3d11, slot.copied)?;
        let region = copy_box(self.size);
        // SAFETY: immediate context of the multithread-protected device; copied fence already passed on CPU.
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
                Some(&region),
            );
        }
        match self.d3d11_done.signal_on(&self.context) {
            Ok(read) => {
                self.slots[k].read = read;
                Ok(self.d3d11_done.at(read))
            }
            Err(e) => {
                self.d3d11_read_untracked = true;
                Err(self.stop(format!(
                    "{e} after the copy into the encoder's frame was queued"
                )))
            }
        }
    }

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
    fn drop(&mut self) {
        let leak_all = |ring: &ExportRing, why: &str| {
            eprintln!("[export] export ring textures leaked, GPU may still use them: {why}");
            for s in &ring.slots {
                std::mem::forget((
                    s.luma.clone(),
                    s.chroma.clone(),
                    s.planar_12.clone(),
                    s.planar_11.clone(),
                    s.allocator.clone(),
                    s.list.clone(),
                ));
            }
            std::mem::forget((
                ring.copy_queue.clone(),
                ring.rendered.clone(),
                ring.copied.fence11.clone(),
                ring.copied.fence12.clone(),
                ring.d3d11_done.fence12.clone(),
            ));
        };
        let dx12_err = if self.dx12_copy_untracked {
            Some(
                self.stopped
                    .as_deref()
                    .unwrap_or("untracked DX12 copy")
                    .to_owned(),
            )
        } else {
            self.slots
                .iter()
                .find_map(|s| drain_fence_for_drop(&self.copied.fence12, s.copied, None).err())
        };
        if let Some(why) = dx12_err {
            if removed_reason(&self.copied.fence12).is_none() {
                leak_all(self, &why);
            }
            return;
        }
        // Phase 2: DX12 copies finished; drain D3D11 reads and scope any live-device leak to shared planar surfaces.
        let d3d11_gone = || {
            d3d11_removed_reason(&self.d3d11).is_some()
                || removed_reason(&self.d3d11_done.fence12).is_some()
        };
        if d3d11_gone() {
            return;
        }
        let d3d11_err = if self.d3d11_read_untracked {
            // SAFETY: immediate context of the multithread-protected D3D11 device.
            unsafe { self.context.Flush() };
            if d3d11_gone() {
                return;
            }
            Some(
                self.stopped
                    .as_deref()
                    .unwrap_or("untracked D3D11 copy")
                    .to_owned(),
            )
        } else {
            self.slots.iter().find_map(|s| {
                drain_fence_for_drop(&self.d3d11_done.fence12, s.read, Some(&self.d3d11)).err()
            })
        };
        if let Some(why) = d3d11_err
            && !d3d11_gone()
        {
            eprintln!(
                "[export] leaking shared D3D11 export surfaces after read wait failed: {why}"
            );
            for s in &self.slots {
                std::mem::forget((s.planar_12.clone(), s.planar_11.clone()));
            }
            std::mem::forget(self.d3d11_done.fence12.clone());
        }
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
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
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

    fn color_attachment(view: &wgpu::TextureView) -> wgpu::RenderPassColorAttachment<'_> {
        wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        }
    }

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
            let shader = |label, src: &str| {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(src.into()),
                })
            };
            let spin_module = shader("spin", SPIN);
            let spin = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("spin"),
                layout: None,
                module: &spin_module,
                entry_point: Some("spin"),
                compilation_options: Default::default(),
                cache: None,
            });
            let write_module = shader("write", WRITE);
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
                    color_attachments: &[Some(color_attachment(&view))],
                    ..Default::default()
                });
                pass.set_pipeline(&self.write);
                pass.set_bind_group(0, &self.write_bind, &[]);
                pass.draw(0..3, 0..1);
            }
            encoder.finish()
        }
    }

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
            ring.export_frame(k, rendered, &target).expect("export");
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

    fn clear_frame(gpu: &Gpu, ring: &mut ExportRing) -> (usize, Result<Rendered, ImportError>) {
        let k = ring.begin().expect("a slot");
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let view = ring.planes(k).luma.texture.create_view(&Default::default());
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear"),
                color_attachments: &[Some(color_attachment(&view))],
                ..Default::default()
            });
        }
        (k, ring.submit(encoder.finish()))
    }

    fn references(object: &impl Interface) -> u32 {
        let unknown: windows::core::IUnknown = object.cast().expect("IUnknown");
        // SAFETY: one AddRef and one Release of a live object.
        unsafe {
            let vtable = Interface::vtable(&unknown);
            (vtable.AddRef)(Interface::as_raw(&unknown));
            (vtable.Release)(Interface::as_raw(&unknown)) - 1
        }
    }

    #[test]
    fn a_ring_whose_copy_signal_failed_takes_no_more_frames_and_keeps_its_textures() {
        let (gpu, bridge) = bridge();
        let ring_of = || {
            bridge
                .export_ring(PixelFormat::P010, (64, 64), 1)
                .expect("an export ring")
        };
        let held = |ring: &ExportRing| (ring.slots[0].planar_12.clone(), ring.copy_queue.clone());

        let (mut p0, mut p1) = (ring_of(), ring_of());
        let (k, rendered) = clear_frame(&gpu, &mut p0);
        let copied = p0.copy(k, rendered.expect("submitted")).expect("copied");
        p0.wait_copied(copied).expect("done");
        let (planar, queue) = held(&p0);
        let before = (references(&planar), references(&queue));
        drop(p0);
        assert_eq!(
            (references(&planar), references(&queue)),
            (before.0 - 1, before.1 - 1)
        );

        let (k, rendered) = clear_frame(&gpu, &mut p1);
        p1.fail_next_copy_signal = true;
        assert!(p1.copy(k, rendered.expect("submitted")).is_err());
        assert!(
            p1.begin().is_err(),
            "ring took a frame after untracked copy"
        );
        let (planar, queue) = held(&p1);
        let before = (references(&planar), references(&queue));
        drop(p1);
        assert_eq!((references(&planar), references(&queue)), before);
    }

    #[test]
    fn a_render_wgpu_did_not_submit_is_an_error_and_does_not_leak_ring() {
        let (gpu, bridge) = bridge();
        let mut ring = bridge
            .export_ring(PixelFormat::P010, (64, 64), 1)
            .expect("ring");
        gpu.device.destroy();
        let (_, rendered) = clear_frame(&gpu, &mut ring);
        assert!(
            rendered.is_err(),
            "a render never submitted was taken as rendered"
        );
        let (planar, queue) = (ring.slots[0].planar_12.clone(), ring.copy_queue.clone());
        let before = (references(&planar), references(&queue));
        drop(ring);
        assert_eq!(
            (references(&planar), references(&queue)),
            (before.0 - 1, before.1 - 1)
        );
    }

    #[test]
    fn slot_pool_limits_scale_with_adapter_vram() {
        let (gib, mib) = (1024 * 1024 * 1024u64, 1024 * 1024u64);
        assert_eq!(slot_pool_limits_for_vram(Some(6 * gib)), (2, 16, 64 * mib));
        assert_eq!(slot_pool_limits_for_vram(Some(8 * gib)), (3, 24, 96 * mib));
        assert_eq!(
            slot_pool_limits_for_vram(Some(16 * gib)),
            (4, 32, 128 * mib)
        );
        assert_eq!(slot_pool_limits_for_vram(None), (4, 32, 128 * mib));
    }

    #[test]
    fn a_fence_reading_u64_max_is_an_error_not_a_completion() {
        let (_gpu, bridge) = bridge();
        // SAFETY: a fence of the bridge's D3D12 device, signalled from the CPU.
        let fence: ID3D12Fence = unsafe {
            let f: ID3D12Fence = bridge
                .d3d12
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .expect("fence");
            f.Signal(u64::MAX).expect("signalled");
            f
        };
        assert!(
            FenceWait {
                fence,
                d3d11: bridge.d3d11.clone(),
                value: 1
            }
            .wait()
            .is_err(),
            "a fence at u64::MAX was taken for the copy's completion"
        );
    }

    #[test]
    fn slot_pool_evicts_lru_across_resolutions_and_caps_per_key() {
        let k4 = (3840, 2160);
        let mut pool = SlotPool::with_limits(2, 16, slot_bytes(PixelFormat::P010, k4) * 2);
        for v in [1u32, 2, 3] {
            pool.put(PixelFormat::P010, k4, v);
        }
        assert_eq!(pool.slots.len(), 2);
        assert_eq!(
            (
                pool.take(PixelFormat::P010, k4),
                pool.take(PixelFormat::P010, k4),
                pool.take(PixelFormat::P010, k4),
            ),
            (Some(3), Some(2), None)
        );
        pool.put(PixelFormat::P010, k4, 10);
        pool.put(PixelFormat::P010, k4, 11);
        pool.put(PixelFormat::Nv12, (1280, 720), 20);
        assert!(pool.bytes <= pool.max_bytes);
        assert_eq!(pool.take(PixelFormat::Nv12, (1280, 720)), Some(20));
        assert_eq!(pool.take(PixelFormat::P010, k4), Some(11));
        assert_eq!(pool.take(PixelFormat::P010, k4), None);
    }
}
