use editor_gpu::device::Gpu;
use editor_gpu::interop::d3d11::{ExportRing, FenceWait};
use editor_gpu::interop::{FrameLease, Importer, Planes};
use editor_media::encode::{EncodeBackend, EncoderSurface};
use editor_types::FrameInfo;
use std::sync::mpsc;

pub(super) const DEPTH: usize = 3;

pub(super) fn check_supported() -> Result<(), String> {
    Ok(())
}

pub(super) fn make_backend(importer: &Importer) -> Result<EncodeBackend, String> {
    Ok(EncodeBackend::Nvenc(crate::source::d3d11_device(importer)?))
}

pub(super) struct ProxyPipeline {
    ring: ExportRing,
}

pub(super) struct InFlight {
    slot: usize,
    copied: u64,
}

pub(super) struct Ready(FenceWait);

impl Ready {
    pub(super) fn wait(self) -> Result<(), String> {
        self.0.wait().map_err(|e| e.to_string())
    }
}

impl InFlight {
    pub(super) fn abandon(self) {}
}

impl ProxyPipeline {
    pub(super) fn new(_gpu: &Gpu, importer: &Importer, info: FrameInfo) -> Result<Self, String> {
        let ring = importer
            .d3d11()
            .export_ring(info.format, (info.width, info.height), DEPTH)
            .map_err(|e| e.to_string())?;
        Ok(Self { ring })
    }

    pub(super) fn submit(
        &mut self,
        gpu: &Gpu,
        mut commands: wgpu::CommandEncoder,
        write_yuv: impl FnOnce(&mut wgpu::CommandEncoder, &Planes),
        in_lease: Option<FrameLease>,
        _recycle: &mpsc::Receiver<EncoderSurface>,
    ) -> Result<InFlight, String> {
        let slot = self.ring.begin().map_err(|e| e.to_string())?;
        write_yuv(&mut commands, self.ring.planes(slot));
        let copied = self
            .ring
            .submit(commands.finish())
            .and_then(|rendered| {
                if let Some(lease) = in_lease {
                    lease.retire(&gpu.queue);
                }
                self.ring.copy(slot, rendered)
            })
            .map_err(|e| e.to_string())?;
        Ok(InFlight { slot, copied })
    }

    pub(super) fn poll(&self, gpu: &Gpu, _wait_for: Option<&InFlight>) -> Result<(), String> {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        Ok(())
    }

    pub(super) fn try_hand_over(
        &mut self,
        front: &InFlight,
        recycle: &mpsc::Receiver<EncoderSurface>,
        wait: bool,
    ) -> Result<Option<(EncoderSurface, Ready)>, String> {
        if !self
            .ring
            .is_copied(front.copied)
            .map_err(|e| e.to_string())?
        {
            if !wait {
                return Ok(None);
            }
            self.ring
                .wait_copied(front.copied)
                .map_err(|e| e.to_string())?;
        }
        let surface = match recycle.try_recv() {
            Ok(s) => s,
            Err(mpsc::TryRecvError::Empty) if wait => recycle
                .recv()
                .map_err(|_| "proxy encoder stopped receiving frames".to_string())?,
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err("proxy encoder stopped receiving frames".into());
            }
        };
        let ready = self
            .ring
            .to_encoder(front.slot, &surface)
            .map_err(|e| e.to_string())?;
        Ok(Some((surface, Ready(ready))))
    }
}
