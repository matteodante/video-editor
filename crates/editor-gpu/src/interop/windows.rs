use super::d3d11::{self, D3d11Bridge, OwnedD3d11Device};
use super::{FrameLease, ImportError, Importer};
use editor_types::FrameInfo;

pub(super) struct PlatformImporter(D3d11Bridge);

impl PlatformImporter {
    pub(super) fn new(gpu: &crate::device::Gpu) -> Result<Self, ImportError> {
        D3d11Bridge::new(&gpu.adapter, &gpu.device, &gpu.queue).map(Self)
    }

    pub(super) fn import_surface<S: editor_types::NativeSurface + Send + 'static>(
        &self,
        _device: &wgpu::Device,
        surface: S,
        info: FrameInfo,
    ) -> Result<FrameLease, ImportError> {
        self.0.import_surface(surface, info)
    }

    pub(super) fn flush(&self) {}

    pub(super) fn trim_decoder_memory(&self) {
        self.0.trim_decoder_memory();
    }
}

impl Importer {
    pub fn d3d11(&self) -> &D3d11Bridge {
        &self.inner.0
    }

    pub fn decoder_device(&self) -> Option<OwnedD3d11Device> {
        Some(self.inner.0.decoder_device())
    }
}

pub(super) fn post_close_cleanup() {
    d3d11::trim_if_idle();
    decommit_free_heap_pages();
}

pub(super) fn device_removed_reason(device: &wgpu::Device) -> Option<String> {
    d3d11::device_removed_reason(device)
}

fn decommit_free_heap_pages() {
    use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
    use windows::Win32::System::SystemServices::{
        HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION,
    };
    let info = HEAP_OPTIMIZE_RESOURCES_INFORMATION {
        Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
        Flags: 0,
    };
    // SAFETY: no heap handle asks for every heap of the process; `info` is the structure this class takes.
    let result = unsafe {
        HeapSetInformation(
            None,
            HeapOptimizeResources,
            Some((&raw const info).cast()),
            std::mem::size_of::<HEAP_OPTIMIZE_RESOURCES_INFORMATION>(),
        )
    };
    if let Err(error) = result {
        eprintln!("[rust-diag] heap_decommit_failed {error}");
    }
}
