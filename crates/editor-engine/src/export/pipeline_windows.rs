//! Windows' half of the export pipeline: each frame is drawn into a slot of a fenced ring (`ExportRing`: wgpu's queue
//! renders the codes, a D3D12 copy queue copies them into a texture D3D11 shares) and D3D11 copies the slot into the
//! NVENC encoder's surface when the frame is handed over, so rendering never waits for the encoder to give one back.

use super::ExportCodec;
use crate::video::Videos;
use editor_gpu::device::Gpu;
use editor_gpu::interop::d3d11::{ExportRing, FenceWait};
use editor_gpu::interop::{Importer, Planes};
use editor_media::encode::{EncodeBackend, EncoderSurface};
use editor_types::FrameInfo;
use std::sync::mpsc;

/// Frames in flight at most, and the ring's slots: three, as on macOS. Every Windows frame also waits for D3D11's
/// copies (the decoded frame into wgpu's texture, the rendered planes into the encoder's surface), about 7 ms a frame
/// on Windows, and six in flight hide more of that wait, but at a price. A six-clip 4K project exported to HEVC Main 10
/// (one run of 4 trials each): three took 30.1-30.9 s at 5.7 GB peak private bytes, six 27.9-28.1 s at 6.7 GB. Six
/// is 8% faster for 1 GB more GPU memory, most of it not yet explained and not tried on cards with 8 GB or less.
pub(super) const DEPTH: usize = 3;

/// The ring the frames are drawn into.
pub(super) struct Pipeline {
    ring: ExportRing,
}

/// A frame between its submit and its hand-over: the ring slot it was rendered into and the copy fence's value once
/// its planes are copied out (`ExportRing::copy`).
pub(super) struct InFlight {
    slot: usize,
    copied: u64,
}

/// What the encoder thread waits for before it sends the surface: D3D11's copy into it (`ExportRing::to_encoder`).
pub(super) struct Ready(FenceWait);

impl Ready {
    pub(super) fn wait(self) -> Result<(), String> {
        self.0.wait().map_err(|e| e.to_string())
    }
}

impl InFlight {
    /// Lets go of a frame of an abandoned export: the ring's slots wait for their copies when it drops, and D3D11 keeps
    /// a surface it still copies into alive.
    pub(super) fn abandon(self) {}
}

impl Pipeline {
    /// The codecs NVENC has no hardware encoder for.
    pub(super) fn check_codec(codec: ExportCodec) -> Result<(), String> {
        if matches!(codec, ExportCodec::ProRes422 | ExportCodec::ProRes422Hq) {
            return Err("Apple ProRes hardware export is only available on macOS".into());
        }
        Ok(())
    }

    pub(super) fn new(_gpu: &Gpu, importer: &Importer, info: FrameInfo) -> Result<Self, String> {
        let ring = importer
            .d3d11()
            .export_ring(info.format, (info.width, info.height), DEPTH)
            .map_err(|e| e.to_string())?;
        Ok(Self { ring })
    }

    /// NVENC on the D3D11 device the decoders and the ring use.
    pub(super) fn backend(importer: &Importer) -> EncodeBackend {
        EncodeBackend::Nvenc(crate::source::d3d11_device(importer))
    }

    /// Records the frame's codes into the next free slot with `write`, submits `commands` and queues the slot's copy.
    pub(super) fn submit(
        &mut self,
        gpu: &Gpu,
        mut commands: wgpu::CommandEncoder,
        write: impl FnOnce(&mut wgpu::CommandEncoder, &Planes),
        videos: &Videos<'_>,
        _recycle: &mpsc::Receiver<EncoderSurface>,
    ) -> Result<InFlight, String> {
        let slot = self.ring.begin().map_err(|e| e.to_string())?;
        write(&mut commands, self.ring.planes(slot));
        let copied = self
            .ring
            .submit(commands.finish())
            .and_then(|rendered| {
                videos.retire(&gpu.queue);
                self.ring.copy(slot, rendered)
            })
            .map_err(|e| e.to_string())?;
        Ok(InFlight { slot, copied })
    }

    /// Nothing to poll: the copy fence says when a frame is finished.
    pub(super) fn poll(&self, _gpu: &Gpu, _wait: bool) -> Result<(), String> {
        Ok(())
    }

    /// The encoder surface `front` was copied into and what the encoder waits for, once its slot is copied out and the
    /// encoder gave a surface back; with `wait`, blocks until both, otherwise `None` while either is missing.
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
                .map_err(|_| "encoder stopped receiving frames")?,
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err("encoder stopped receiving frames".into());
            }
        };
        let ready = self
            .ring
            .to_encoder(front.slot, &surface)
            .map_err(|e| e.to_string())?;
        Ok(Some((surface, Ready(ready))))
    }
}
