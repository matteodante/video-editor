#[cfg(target_os = "macos")]
pub const BACKENDS: wgpu::Backends = wgpu::Backends::METAL;
#[cfg(windows)]
pub const BACKENDS: wgpu::Backends = wgpu::Backends::DX12;
#[cfg(not(any(target_os = "macos", windows)))]
pub const BACKENDS: wgpu::Backends = wgpu::Backends::PRIMARY;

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

#[cfg(windows)]
fn dxc_path() -> Result<String, String> {
    use std::path::PathBuf;
    #[cfg(debug_assertions)]
    let dev_dxc = option_env!("EDITOR_DEV_DXC_DLL")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    #[cfg(not(debug_assertions))]
    let dev_dxc: Option<PathBuf> = None;

    let candidates = std::env::var_os("EDITOR_DXC_DLL")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .into_iter()
        .chain(
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join("dxcompiler.dll"))),
        )
        .chain(dev_dxc);
    let mut tried = Vec::new();
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate.to_string_lossy().into_owned());
        }
        tried.push(candidate.display().to_string());
    }
    Err(format!(
        "no dxcompiler.dll ({}): run video-editor/scripts/fetch-dxc.sh",
        tried.join(", ")
    ))
}

/// The features the engine asks for when the adapter has them. `FLOAT32_FILTERABLE` lets a project keep its
/// pictures in `Rgba32Float` (they are sampled through linear filters); `FLOAT32_BLENDABLE` lets passes blend into
/// `Rgba32Float` in fixed function, and they blend in the shader without it. Neither depends on the other.
const OPTIONAL_FEATURES: wgpu::Features = wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
    .union(wgpu::Features::FLOAT32_BLENDABLE)
    .union(wgpu::Features::FLOAT32_FILTERABLE)
    .union(wgpu::Features::TEXTURE_FORMAT_NV12)
    .union(wgpu::Features::TEXTURE_FORMAT_P010);

#[derive(Clone)]
pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter_name: String,
}

/// The first device of the process sets `validation` for all of them. On DX12 validation is the D3D12 debug layer,
/// which belongs to the process: turning it on once a device exists removes that device, and D3D12 keeps one device
/// per adapter in a process, so every device made so far goes with it. A second instance with other flags would do
/// exactly that.
static ADAPTER: std::sync::Mutex<Option<(bool, wgpu::Instance, wgpu::Adapter)>> =
    std::sync::Mutex::new(None);

struct SharedDevice {
    gpu: Gpu,
    lost: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

static SHARED: std::sync::Mutex<Option<SharedDevice>> = std::sync::Mutex::new(None);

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
    pub fn new(validation: bool) -> Result<Self, String> {
        let mut cached = ADAPTER.lock().unwrap_or_else(|e| e.into_inner());
        let (validation, existing) = match cached.as_ref() {
            Some((first, _, adapter)) => (*first, Some(adapter.clone())),
            None => (validation, None),
        };
        let (adapter, reused) = match existing {
            Some(adapter) => (adapter, true),
            None => {
                let (instance, adapter) = find_adapter(validation)?;
                *cached = Some((validation, instance, adapter.clone()));
                (adapter, false)
            }
        };
        match Self::on(adapter) {
            Err(_) if reused => {
                let (instance, adapter) = find_adapter(validation)?;
                *cached = Some((validation, instance, adapter.clone()));
                Self::on(adapter)
            }
            made => made,
        }
    }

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

    pub fn supports_16bit_norm(&self) -> bool {
        self.device
            .features()
            .contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM)
    }

    pub fn memory_budget_hint_bytes(&self) -> Option<u64> {
        #[cfg(target_os = "macos")]
        return crate::interop::corevideo::device_recommended_working_set(&self.device);
        #[cfg(windows)]
        return crate::interop::d3d11::adapter_memory_bytes(&self.adapter)
            .map(|(vram, _)| vram as u64);
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            None
        }
    }

    /// A device of its own without some of the optional features, to exercise the fallbacks the engine takes on
    /// adapters that lack them (for example `Rgba32Float` blended in the shader without `FLOAT32_BLENDABLE`).
    pub fn without_features(validation: bool, removed: wgpu::Features) -> Result<Self, String> {
        let adapter = {
            let mut cached = ADAPTER.lock().unwrap_or_else(|e| e.into_inner());
            match cached.as_ref() {
                Some((_, _, adapter)) => adapter.clone(),
                None => {
                    let (instance, adapter) = find_adapter(validation)?;
                    *cached = Some((validation, instance, adapter.clone()));
                    adapter
                }
            }
        };
        Self::with_optional(adapter, OPTIONAL_FEATURES - removed)
    }

    fn on(adapter: wgpu::Adapter) -> Result<Self, String> {
        Self::with_optional(adapter, OPTIONAL_FEATURES)
    }

    fn with_optional(adapter: wgpu::Adapter, wanted: wgpu::Features) -> Result<Self, String> {
        let info = adapter.get_info();
        let optional = adapter.features() & wanted;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("editor-gpu"),
            required_features: optional,
            memory_hints: wgpu::MemoryHints::Manual {
                suballocated_device_memory_block_size: (64 * 1024 * 1024)..(128 * 1024 * 1024),
            },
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

/// Integrated GPUs report only a small dedicated carve-out (often 128 MiB) and draw from shared
/// system memory, so the shared part counts for them.
#[cfg(any(windows, test))]
fn usable_adapter_bytes(dedicated: u64, shared: u64) -> u64 {
    const DISCRETE_MIN_BYTES: u64 = 1024 * 1024 * 1024;
    if dedicated >= DISCRETE_MIN_BYTES {
        dedicated
    } else {
        dedicated.saturating_add(shared)
    }
}

/// Best-effort GPU working-set / VRAM budget in bytes for `device`.
pub fn device_working_set_budget_bytes(device: &wgpu::Device) -> Option<u64> {
    #[cfg(target_os = "macos")]
    return crate::interop::corevideo::device_recommended_working_set(device);
    #[cfg(windows)]
    {
        let _ = device;
        ADAPTER
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|(_, _, adapter)| crate::interop::d3d11::adapter_memory_bytes(adapter))
            .map(|(dedicated, shared)| usable_adapter_bytes(dedicated as u64, shared as u64))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = device;
        None
    }
}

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

    #[test]
    fn integrated_adapters_count_their_shared_memory() {
        let mib = 1024 * 1024;
        assert_eq!(
            super::usable_adapter_bytes(128 * mib, 8192 * mib),
            8320 * mib
        );
        assert_eq!(
            super::usable_adapter_bytes(8192 * mib, 16384 * mib),
            8192 * mib
        );
    }

    #[test]
    fn the_shared_device_is_the_same_device_each_time() {
        let first = Gpu::shared(false).expect("the shared device");
        let second = Gpu::shared(false).expect("the shared device again");
        assert!(first.device == second.device);
        let own = Gpu::new(false).expect("a device of its own");
        assert!(own.device != first.device);
    }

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
