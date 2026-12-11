use editor_gpu::color::{Conversion, LinearToYuv};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::interop::corevideo::CoreVideoImporter;
use editor_media::encode::{EncodeBackend, EncoderSurface};
use editor_types::{FrameInfo, PixelFormat};
use std::any::Any;
use std::sync::mpsc;

pub(super) fn check_supported() -> Result<(), String> {
    Ok(())
}

pub(super) fn make_backend(_importer: &Importer) -> Result<EncodeBackend, String> {
    Ok(EncodeBackend::VideoToolbox)
}

pub(super) struct ProxyWriter {
    writer: CoreVideoImporter,
    tx: mpsc::Sender<Vec<Box<dyn Any + Send>>>,
    rx: mpsc::Receiver<Vec<Box<dyn Any + Send>>>,
}

impl ProxyWriter {
    pub(super) fn new(
        gpu: &Gpu,
        _importer: &Importer,
        _out_pix_fmt: PixelFormat,
        _target_size: (u32, u32),
    ) -> Result<Self, String> {
        let writer = CoreVideoImporter::new_writable(&gpu.device).map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel();
        Ok(Self { writer, tx, rx })
    }

    pub(super) fn encode_frame(
        &mut self,
        gpu: &Gpu,
        linear_to_yuv: &LinearToYuv,
        canvas: &wgpu::Texture,
        out_info: FrameInfo,
        out_conv: &Conversion,
        surface: EncoderSurface,
    ) -> Result<EncoderSurface, String> {
        let mut commands = gpu.device.create_command_encoder(&Default::default());
        let out_lease = self
            .writer
            .import_surface(&gpu.device, surface, out_info)
            .map_err(|e| e.to_string())?;
        linear_to_yuv.encode(
            &gpu.device,
            &mut commands,
            canvas,
            &out_lease.planes,
            out_info.format,
            out_conv,
        );
        gpu.queue.submit([commands.finish()]);
        let tx = self.tx.clone();
        out_lease.retire_with(&gpu.queue, move |kept| {
            let _ = tx.send(kept);
        });
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        let kept = self
            .rx
            .recv()
            .map_err(|_| "proxy encoder surface was not returned".to_string())?;
        let surface = kept
            .into_iter()
            .find_map(|b| b.downcast::<EncoderSurface>().ok())
            .ok_or("proxy lease kept no encoder surface")?;
        Ok(*surface)
    }
}
