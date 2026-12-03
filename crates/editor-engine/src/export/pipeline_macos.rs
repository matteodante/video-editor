//! macOS' half of the export pipeline: the GPU draws each frame's codes straight into the VideoToolbox encoder's
//! surface, taken when the frame is recorded and handed over once wgpu's queue has finished the frame.

use super::ExportCodec;
use crate::video::Videos;
use editor_gpu::device::Gpu;
use editor_gpu::interop::corevideo::CoreVideoImporter;
use editor_gpu::interop::{Importer, Planes};
use editor_media::encode::{EncodeBackend, EncoderSurface};
use editor_types::FrameInfo;
use std::any::Any;
use std::sync::mpsc;

/// Frames in flight at most, across GPU rendering and hardware encoding.
pub(super) const DEPTH: usize = 3;

/// Wraps the encoder's surfaces as textures the GPU writes.
pub(super) struct Pipeline {
    writer: CoreVideoImporter,
    info: FrameInfo,
}

/// A frame between its submit and its hand-over: the encoder surface the GPU wrote, handed back once wgpu's queue
/// finished the frame's work.
pub(super) struct InFlight {
    fence: mpsc::Receiver<Vec<Box<dyn Any + Send>>>,
}

/// Nothing to wait for before the encoder sends the surface: wgpu's queue finished writing it before the hand-over.
pub(super) struct Ready;

impl Ready {
    pub(super) fn wait(self) -> Result<(), String> {
        Ok(())
    }
}

impl InFlight {
    /// Lets go of a frame of an abandoned export once wgpu's queue gave its encoder surface back.
    pub(super) fn abandon(self) {
        let _ = self.fence.recv();
    }
}

impl Pipeline {
    /// VideoToolbox encodes every export codec.
    pub(super) fn check_codec(_codec: ExportCodec) -> Result<(), String> {
        Ok(())
    }

    pub(super) fn new(gpu: &Gpu, _importer: &Importer, info: FrameInfo) -> Result<Self, String> {
        let writer = CoreVideoImporter::new_writable(&gpu.device).map_err(|e| e.to_string())?;
        Ok(Self { writer, info })
    }

    pub(super) fn backend(_importer: &Importer) -> EncodeBackend {
        EncodeBackend::VideoToolbox
    }

    /// Takes an encoder surface, records the frame's codes into it with `write` and submits `commands`.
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
        gpu.queue.submit([commands.finish()]);
        videos.retire(&gpu.queue);
        let (fence_tx, fence_rx) = mpsc::channel();
        lease.retire_with(&gpu.queue, move |kept| {
            let _ = fence_tx.send(kept);
        });
        Ok(InFlight { fence: fence_rx })
    }

    /// Runs wgpu's completion callbacks: with `wait`, after the GPU finished everything submitted.
    pub(super) fn poll(&self, gpu: &Gpu, wait: bool) -> Result<(), String> {
        if wait {
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| e.to_string())?;
        } else {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
        Ok(())
    }

    /// The encoder surface of `front` once wgpu's queue gave it back; with `wait`, blocks until then, otherwise `None`
    /// while it is still the GPU's.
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
