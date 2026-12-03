//! The GPU device every stage shares.

/// The platform's own backend (plan section 3: on Windows DX12 is forced, wgpu would pick Vulkan).
#[cfg(target_os = "macos")]
pub const BACKENDS: wgpu::Backends = wgpu::Backends::METAL;
#[cfg(windows)]
pub const BACKENDS: wgpu::Backends = wgpu::Backends::DX12;
#[cfg(not(any(target_os = "macos", windows)))]
pub const BACKENDS: wgpu::Backends = wgpu::Backends::PRIMARY;

/// The backend's options: on Windows, DX12's shaders compiled by the workspace's own DXC (plan §15.5: FXC's pictures
/// differ from 0.1.11's in 3,854 of 172,800 values of Gate B0's warp on Windows, DXC's in 4). Elsewhere the defaults.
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

#[derive(Clone)]
pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// "name (backend, driver)", for reports.
    pub adapter_name: String,
}

/// The instance and adapter this process makes its devices on, with the `validation` the instance was made with.
/// Finding the adapter is the slow part of a device: on Windows' DX12 about 300 ms (DXGI lists every adapter and tries
/// a device on each), against 40 ms for the device itself. Every project opens a device of its own, and a resized
/// viewport opens the project again, so the adapter is found once and each open makes only its device: a device lost
/// to a driver reset still leaves the next open a fresh one.
///
/// The first device of the process sets `validation` for all of them. On DX12 validation is the D3D12 debug layer,
/// which belongs to the process: turning it on once a device exists removes that device, and D3D12 keeps one device
/// per adapter in a process, so every device made so far goes with it. A second instance with other flags would do
/// exactly that.
static ADAPTER: std::sync::Mutex<Option<(bool, wgpu::Instance, wgpu::Adapter)>> =
    std::sync::Mutex::new(None);

/// The device projects' playbacks open on (`Gpu::shared`), and whether wgpu has reported it lost.
struct SharedDevice {
    gpu: Gpu,
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

static SHARED: std::sync::Mutex<Option<SharedDevice>> = std::sync::Mutex::new(None);

/// A new instance and the high-performance adapter on it.
fn find_adapter(validation: bool) -> Result<(wgpu::Instance, wgpu::Adapter), String> {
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
    Ok((instance, adapter))
}

impl Gpu {
    /// A device without a window. `validation` turns on wgpu's validation and the API's debug layer where wgpu can,
    /// when this is the process's first device; later devices keep the first one's ([`ADAPTER`] says why). It asks
    /// for 16-bit normalized textures, which a P010 frame's planes are, and for blending into 32-bit float textures
    /// where the adapter has it. The adapter is the one found for this process before; if a device cannot be made on
    /// it (the adapter went away), the adapter is looked for again once.
    pub fn new(validation: bool) -> Result<Self, String> {
        let mut cached = ADAPTER.lock().unwrap_or_else(|e| e.into_inner());
        let (validation, reused) = match cached.as_ref() {
            Some((first, _, _)) => (*first, true),
            None => (validation, false),
        };
        if !reused {
            let (instance, adapter) = find_adapter(validation)?;
            *cached = Some((validation, instance, adapter));
        }
        let adapter = cached.as_ref().map(|(_, _, a)| a.clone()).unwrap();
        match Self::on(adapter) {
            Err(_) if reused => {
                let (instance, adapter) = find_adapter(validation)?;
                *cached = Some((validation, instance, adapter.clone()));
                Self::on(adapter)
            }
            made => made,
        }
    }

    /// The process's shared device: the one made before while wgpu has not reported it lost, else a new one (`new`).
    /// Projects' playbacks open on it, so what one project compiled for the device serves the next: compiling the
    /// shaders is most of an open (on Windows' DX12 about 0.9 s, against 40 ms for the device). It also keeps a closed
    /// project's GPU memory from waiting on the device: D3D12 gave a released device's memory back about 3 s later.
    pub fn shared(validation: bool) -> Result<Self, String> {
        use std::sync::atomic::Ordering;
        let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(current) = shared.as_ref()
            && !current.lost.load(Ordering::Acquire)
        {
            return Ok(current.gpu.clone());
        }
        let gpu = Self::new(validation)?;
        let lost = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = lost.clone();
        gpu.device
            .set_device_lost_callback(move |_, _| flag.store(true, Ordering::Release));
        *shared = Some(SharedDevice {
            gpu: gpu.clone(),
            lost,
        });
        Ok(gpu)
    }

    /// Whether wgpu has reported the shared device lost (a driver reset, a GPU gone). D3D12 keeps one device per
    /// adapter in a process and gives no new one while anything still holds the removed one, so after this only a new
    /// process plays again: the engine's worker exits on it and is started anew.
    pub fn shared_lost() -> bool {
        use std::sync::atomic::Ordering;
        SHARED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|current| current.lost.load(Ordering::Acquire))
    }

    /// A device on `adapter` (`new`).
    fn on(adapter: wgpu::Adapter) -> Result<Self, String> {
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

#[cfg(test)]
mod tests {
    use super::Gpu;

    /// Two projects opened one after the other draw on one device, so the second reuses what the first compiled.
    #[test]
    fn the_shared_device_is_the_same_device_each_time() {
        let first = Gpu::shared(false).expect("the shared device");
        let second = Gpu::shared(false).expect("the shared device again");
        assert!(first.device == second.device);
        let own = Gpu::new(false).expect("a device of its own");
        assert!(own.device != first.device);
    }

    /// A device asked for with validation after another device exists must not take that device down: on DX12 a new
    /// instance with the debug layer would remove every device the process has (the ADAPTER note).
    #[test]
    fn a_device_asked_for_with_validation_leaves_the_devices_before_it_working() {
        let first = Gpu::new(false).expect("the first device");
        let _second = Gpu::new(true).expect("a device asked for with validation");

        let words: [u32; 4] = [7, 11, 13, 17];
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let source = first.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("device-test-source"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let readback = first.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("device-test-readback"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        first.queue.write_buffer(&source, 0, &bytes);
        let mut encoder = first
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&source, 0, &readback, 0, bytes.len() as u64);
        first.queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| sender.send(r).unwrap());
        first
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the first device still finishes its work");
        receiver
            .recv()
            .unwrap()
            .expect("the first device still maps a buffer");
        let read = readback
            .slice(..)
            .get_mapped_range()
            .expect("mapped")
            .to_vec();
        assert_eq!(read, bytes);
    }
}
