use editor_gpu::device::Gpu;
use editor_gpu::interop::{FrameLease, Importer, Planes};
use editor_media::encode::{EncodeBackend, EncoderSurface};
use editor_types::FrameInfo;
use std::sync::mpsc;

pub(super) const DEPTH: usize = 3;

const UNSUPPORTED: &str = "proxy transcoding runs on macOS (VideoToolbox) and Windows (NVENC)";

pub(super) fn check_supported() -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub(super) fn make_backend(_importer: &Importer) -> Result<EncodeBackend, String> {
    Err(UNSUPPORTED.into())
}

pub(super) struct ProxyPipeline;
pub(super) struct InFlight;
pub(super) struct Ready;

impl Ready {
    pub(super) fn wait(self) -> Result<(), String> {
        Ok(())
    }
}

impl InFlight {
    pub(super) fn abandon(self) {}
}

impl ProxyPipeline {
    pub(super) fn new(_gpu: &Gpu, _importer: &Importer, _info: FrameInfo) -> Result<Self, String> {
        Err(UNSUPPORTED.into())
    }

    pub(super) fn submit(
        &mut self,
        _gpu: &Gpu,
        _commands: wgpu::CommandEncoder,
        _write_yuv: impl FnOnce(&mut wgpu::CommandEncoder, &Planes),
        _in_lease: Option<FrameLease>,
        _recycle: &mpsc::Receiver<EncoderSurface>,
    ) -> Result<InFlight, String> {
        Err(UNSUPPORTED.into())
    }

    pub(super) fn poll(&self, _gpu: &Gpu, _wait_for: Option<&InFlight>) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    pub(super) fn try_hand_over(
        &mut self,
        _front: &InFlight,
        _recycle: &mpsc::Receiver<EncoderSurface>,
        _wait: bool,
    ) -> Result<Option<(EncoderSurface, Ready)>, String> {
        Err(UNSUPPORTED.into())
    }
}
