use editor_gpu::color::{Conversion, LinearToYuv};
use editor_gpu::device::Gpu;
use editor_gpu::interop::Importer;
use editor_media::encode::{EncodeBackend, EncoderSurface};
use editor_types::{FrameInfo, PixelFormat};

const UNSUPPORTED: &str = "proxy transcoding runs on macOS (VideoToolbox) and Windows (NVENC)";

pub(super) fn check_supported() -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub(super) fn make_backend(_importer: &Importer) -> Result<EncodeBackend, String> {
    Err(UNSUPPORTED.into())
}

pub(super) struct ProxyWriter;

impl ProxyWriter {
    pub(super) fn new(
        _gpu: &Gpu,
        _importer: &Importer,
        _out_pix_fmt: PixelFormat,
        _target_size: (u32, u32),
    ) -> Result<Self, String> {
        Err(UNSUPPORTED.into())
    }

    pub(super) fn encode_frame(
        &mut self,
        _gpu: &Gpu,
        _linear_to_yuv: &LinearToYuv,
        _canvas: &wgpu::Texture,
        _out_info: FrameInfo,
        _out_conv: &Conversion,
        _surface: EncoderSurface,
    ) -> Result<EncoderSurface, String> {
        Err(UNSUPPORTED.into())
    }
}
