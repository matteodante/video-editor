//! The GPU device every stage shares.

/// The platform's own backend (plan section 3: on Windows DX12 is forced, wgpu would pick Vulkan).
#[cfg(target_os = "macos")]
pub const BACKENDS: wgpu::Backends = wgpu::Backends::METAL;
#[cfg(windows)]
pub const BACKENDS: wgpu::Backends = wgpu::Backends::DX12;
#[cfg(not(any(target_os = "macos", windows)))]
pub const BACKENDS: wgpu::Backends = wgpu::Backends::PRIMARY;

/// The backend's options: on Windows, DX12's shaders compiled by the workspace's own DXC (plan §15.5: FXC's pictures
/// differ from 0.1.11's in 3,854 of 172,800 values of Gate B0's warp on the PC, DXC's in 4). Elsewhere the defaults.
#[cfg(windows)]
fn backend_options() -> Result<wgpu::BackendOptions, String> {
    Ok(wgpu::BackendOptions {
        dx12: wgpu::Dx12BackendOptions {
            shader_compiler: wgpu::Dx12Compiler::DynamicDxc {
                dxc_path: dxc_path()?,
            },
            ..Default::default()
        },
        ..Default::default()
    })
}

#[cfg(not(windows))]
fn backend_options() -> Result<wgpu::BackendOptions, String> {
    Ok(wgpu::BackendOptions::default())
}

/// The DXC the device loads: `EDITOR_DXC_DLL` at run time (a packaged app names its own), else `dxcompiler.dll` beside
/// the executable, else the workspace's, whose path the build recorded. Never one found on PATH, and never FXC: a
/// missing DXC is an error (wgpu does not fall back from a named DXC either).
#[cfg(windows)]
fn dxc_path() -> Result<String, String> {
    use std::path::PathBuf;
    let candidates = std::env::var_os("EDITOR_DXC_DLL")
        .map(PathBuf::from)
        .into_iter()
        .chain(
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join("dxcompiler.dll"))),
        )
        .chain(std::iter::once(PathBuf::from(env!("EDITOR_DXC_DLL"))));
    let mut tried = Vec::new();
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate.to_string_lossy().into_owned());
        }
        tried.push(candidate.display().to_string());
    }
    Err(format!(
        "no dxcompiler.dll ({}): run scripts/fetch-dxc.sh",
        tried.join(", ")
    ))
}

pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// "name (backend, driver)", for reports.
    pub adapter_name: String,
}

impl Gpu {
    /// A device without a window. `validation` turns on wgpu's validation and the API's debug layer where wgpu can.
    /// It asks for 16-bit normalized textures, which a P010 frame's planes are, and for blending into 32-bit float
    /// textures where the adapter has it.
    pub fn new(validation: bool) -> Result<Self, String> {
        let mut flags = wgpu::InstanceFlags::empty();
        if validation {
            flags |= wgpu::InstanceFlags::VALIDATION | wgpu::InstanceFlags::DEBUG;
        }
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: BACKENDS,
            flags,
            backend_options: backend_options()?,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            ..Default::default()
        }))
        .map_err(|e| format!("no adapter on {BACKENDS:?}: {e}"))?;
        let info = adapter.get_info();
        let needed = wgpu::Features::TEXTURE_FORMAT_16BIT_NORM;
        if !adapter.features().contains(needed) {
            return Err(format!("{} lacks {needed:?}", info.name));
        }
        // Blending into rgba32float, where the adapter has it, keeps the motion blur's sum in 32-bit floats (0.1.11's
        // `accumulatorFormatFor`); without it the sum is held in rgba16float.
        // Decoded frames on DX12 are NV12 or P010 textures of their own (interop::d3d12), where the adapter has them.
        let optional = adapter.features()
            & (wgpu::Features::FLOAT32_BLENDABLE
                | wgpu::Features::TEXTURE_FORMAT_NV12
                | wgpu::Features::TEXTURE_FORMAT_P010);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("editor-gpu"),
            required_features: needed | optional,
            ..Default::default()
        }))
        .map_err(|e| format!("request_device: {e}"))?;
        let adapter_name = format!(
            "{} ({:?}, driver {} {})",
            info.name, info.backend, info.driver, info.driver_info
        );
        Ok(Self {
            adapter,
            device,
            queue,
            adapter_name,
        })
    }
}

/// The memory the engine's device holds now, where the platform says: on macOS Metal's `currentAllocatedSize` of the
/// device (its textures and buffers: the nearest macOS gives to a process's video memory on unified memory). `None`
/// elsewhere for now (Windows' figure, DXGI's per-process video memory, needs the adapter: a later step).
pub fn allocated_bytes(device: &wgpu::Device) -> Option<u64> {
    #[cfg(target_os = "macos")]
    return crate::interop::corevideo::device_allocated_bytes(device);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = device;
        None
    }
}
