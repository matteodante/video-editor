use super::ExportCodec;
use crate::video::Videos;
use editor_gpu::device::Gpu;
use editor_gpu::interop::corevideo::CoreVideoImporter;
use editor_gpu::interop::{Importer, Planes};
use editor_media::encode::{EncodeBackend, EncoderSurface};
use editor_types::FrameInfo;
use std::any::Any;
use std::sync::mpsc;

pub(super) const DEPTH: usize = 3;
const TEXTURE_CACHE_FLUSH_INTERVAL: u64 = 32;

pub(super) struct Pipeline {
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

impl Pipeline {
    pub(super) fn check_codec(_codec: ExportCodec) -> Result<(), String> {
        Ok(())
    }

    pub(super) fn new(gpu: &Gpu, _importer: &Importer, info: FrameInfo) -> Result<Self, String> {
        let writer = CoreVideoImporter::new_writable(&gpu.device).map_err(|e| e.to_string())?;
        Ok(Self {
            writer,
            info,
            submitted_frames: 0,
        })
    }

    pub(super) fn backend(_importer: &Importer) -> Result<EncodeBackend, String> {
        Ok(EncodeBackend::VideoToolbox)
    }

    pub(super) fn submit(
        &mut self,
        gpu: &Gpu,
        mut commands: wgpu::CommandEncoder,
        write: impl FnOnce(&mut wgpu::CommandEncoder, &Planes),
        videos: &Videos<'_>,
        recycle: &mpsc::Receiver<EncoderSurface>,
    ) -> Result<InFlight, String> {
        let surface = recycle
            .recv()
            .map_err(|_| "encoder stopped receiving frames")?;
        let lease = self
            .writer
            .import_surface(&gpu.device, surface, self.info)
            .map_err(|e| e.to_string())?;
        write(&mut commands, &lease.planes);
        let sub = gpu.queue.submit([commands.finish()]);
        videos.retire(&gpu.queue);
        let (fence_tx, fence_rx) = mpsc::channel();
        lease.retire_with(&gpu.queue, move |kept| {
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
                .map_err(|_| "the encoder surface was not given back")?,
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err("the encoder surface was not given back".into());
            }
        };
        let surface = kept
            .into_iter()
            .find_map(|b| b.downcast::<EncoderSurface>().ok())
            .ok_or("the lease kept no encoder surface")?;
        Ok(Some((*surface, Ready)))
    }
}
