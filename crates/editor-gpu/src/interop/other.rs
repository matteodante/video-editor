use super::{FrameLease, ImportError};
use editor_types::FrameInfo;

pub(super) struct PlatformImporter;

impl PlatformImporter {
    pub(super) fn new(_gpu: &crate::device::Gpu) -> Result<Self, ImportError> {
        Ok(Self)
    }

    pub(super) fn import_surface<S: editor_types::NativeSurface + Send + 'static>(
        &self,
        _device: &wgpu::Device,
        _surface: S,
        _info: FrameInfo,
    ) -> Result<FrameLease, ImportError> {
        Err(ImportError(
            "hardware surface import is only implemented on macOS and Windows".into(),
        ))
    }

    pub(super) fn flush(&self) {}

    pub(super) fn trim_decoder_memory(&self) {}
}

pub(super) fn post_close_cleanup() {}

pub(super) fn device_removed_reason(_device: &wgpu::Device) -> Option<String> {
    None
}
