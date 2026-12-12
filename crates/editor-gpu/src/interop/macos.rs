use super::corevideo::CoreVideoImporter;
use super::{FrameLease, ImportError};
use editor_types::FrameInfo;

pub(super) struct PlatformImporter(CoreVideoImporter);

impl PlatformImporter {
    pub(super) fn new(gpu: &crate::device::Gpu) -> Result<Self, ImportError> {
        CoreVideoImporter::new(&gpu.device).map(Self)
    }

    pub(super) fn import_surface<S: editor_types::NativeSurface + Send + 'static>(
        &self,
        device: &wgpu::Device,
        surface: S,
        info: FrameInfo,
    ) -> Result<FrameLease, ImportError> {
        self.0.import_surface(device, surface, info)
    }

    pub(super) fn flush(&self) {
        self.0.flush();
    }

    pub(super) fn trim_decoder_memory(&self) {}
}

pub(super) fn post_close_cleanup() {}

pub(super) fn device_removed_reason(_device: &wgpu::Device) -> Option<String> {
    None
}
