use editor_gpu::color::{Conversion, LinearToYuv};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_gpu::interop::d3d11::ExportRing;
use editor_media::encode::{EncodeBackend, EncoderSurface};
use editor_types::{FrameInfo, PixelFormat};

pub(super) fn check_supported() -> Result<(), String> {
    Ok(())
}

pub(super) fn make_backend(importer: &Importer) -> Result<EncodeBackend, String> {
    Ok(EncodeBackend::Nvenc(crate::source::d3d11_device(importer)?))
}

pub(super) struct ProxyWriter {
    ring: ExportRing,
}

impl ProxyWriter {
    pub(super) fn new(
        _gpu: &Gpu,
        importer: &Importer,
        out_pix_fmt: PixelFormat,
        target_size: (u32, u32),
    ) -> Result<Self, String> {
        let ring = importer
            .d3d11()
            .export_ring(out_pix_fmt, target_size, 1)
            .map_err(|e| e.to_string())?;
        Ok(Self { ring })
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
        let slot = self.ring.begin().map_err(|e| e.to_string())?;
        linear_to_yuv.encode(
            &gpu.device,
            &mut commands,
            canvas,
            self.ring.planes(slot),
            out_info.format,
            out_conv,
        );
        let rendered = self
            .ring
            .submit(commands.finish())
            .map_err(|e| e.to_string())?;
        self.ring
            .export_frame(slot, rendered, &surface)
            .map_err(|e| e.to_string())?;
        Ok(surface)
    }
}
