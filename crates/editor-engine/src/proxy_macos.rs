use editor_gpu::device::Gpu;
use editor_gpu::interop::corevideo::CoreVideoImporter;
use editor_gpu::interop::{FrameLease, Importer, Planes};
use editor_media::encode::{EncodeBackend, EncoderSurface};
use editor_types::FrameInfo;
use std::any::Any;
use std::sync::mpsc;

pub(super) const DEPTH: usize = 3;
const TEXTURE_CACHE_FLUSH_INTERVAL: u64 = 32;

pub(super) fn check_supported() -> Result<(), String> {
    Ok(())
}

pub(super) fn make_backend(_importer: &Importer) -> Result<EncodeBackend, String> {
    Ok(EncodeBackend::VideoToolbox)
}

pub(super) struct ProxyPipeline {
    writer: CoreVideoImporter,
    info: FrameInfo,
    submitted_frames: u64,
}

pub(super) struct InFlight {
    sub: wgpu::SubmissionIndex,
    fence: mpsc::Receiver<Vec<Box<dyn Any + Send>>>,
}

pub(super) struct Ready;

impl Ready {
    pub(super) fn wait(self) -> Result<(), String> {
        Ok(())
    }
}

impl InFlight {
    pub(super) fn abandon(self) {
        let _ = self.fence.recv();
    }
}

impl ProxyPipeline {
    pub(super) fn new(gpu: &Gpu, _importer: &Importer, info: FrameInfo) -> Result<Self, String> {
        let writer = CoreVideoImporter::new_writable(&gpu.device).map_err(|e| e.to_string())?;
        Ok(Self {
            writer,
            info,
            submitted_frames: 0,
        })
    }

    pub(super) fn submit(
        &mut self,
        gpu: &Gpu,
        mut commands: wgpu::CommandEncoder,
        write_yuv: impl FnOnce(&mut wgpu::CommandEncoder, &Planes),
        in_lease: Option<FrameLease>,
        recycle: &mpsc::Receiver<EncoderSurface>,
    ) -> Result<InFlight, String> {
        let surface = recycle
            .recv()
            .map_err(|_| "proxy encoder stopped receiving frames".to_string())?;
        let out_lease = self
            .writer
            .import_surface(&gpu.device, surface, self.info)
            .map_err(|e| e.to_string())?;
        write_yuv(&mut commands, &out_lease.planes);
        let sub = gpu.queue.submit([commands.finish()]);
        if let Some(lease) = in_lease {
            lease.retire(&gpu.queue);
        }
        let (fence_tx, fence_rx) = mpsc::channel();
        out_lease.retire_with(&gpu.queue, move |kept| {
            let _ = fence_tx.send(kept);
        });
        self.submitted_frames = self.submitted_frames.wrapping_add(1);
        if self
            .submitted_frames
            .is_multiple_of(TEXTURE_CACHE_FLUSH_INTERVAL)
        {
            self.writer.flush();
        }
        Ok(InFlight {
            sub,
            fence: fence_rx,
        })
    }

    pub(super) fn poll(&self, gpu: &Gpu, wait_for: Option<&InFlight>) -> Result<(), String> {
        if let Some(front) = wait_for {
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(front.sub.clone()),
                    timeout: None,
                })
                .map_err(|e| e.to_string())?;
        } else {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
        Ok(())
    }

    pub(super) fn try_hand_over(
        &mut self,
        front: &InFlight,
        _recycle: &mpsc::Receiver<EncoderSurface>,
        wait: bool,
    ) -> Result<Option<(EncoderSurface, Ready)>, String> {
        let kept = match front.fence.try_recv() {
            Ok(kept) => kept,
            Err(mpsc::TryRecvError::Empty) if wait => front
                .fence
                .recv()
                .map_err(|_| "proxy encoder surface was not returned".to_string())?,
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err("proxy encoder surface was not returned".into());
            }
        };
        let surface = kept
            .into_iter()
            .find_map(|b| b.downcast::<EncoderSurface>().ok())
            .ok_or("proxy lease kept no encoder surface")?;
        Ok(Some((*surface, Ready)))
    }
}
