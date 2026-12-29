//! A decoder for work that reads pixels on the CPU and opens no GPU: thumbnails, filmstrips and footage analysis.

#[cfg(target_os = "macos")]
use crate::decode::{Backend, DecodedFrame, VideoDecoder};
use crate::decode::{DecodeError, MemoryFrame, SoftwareDecoder};
use editor_types::FrameInfo;
use std::path::Path;

/// The fastest decoder that needs no GPU device from the caller: VideoToolbox on macOS, FFmpeg's software decoders
/// elsewhere (D3D11VA decodes onto a device the caller would have to make).
pub struct CpuDecoder(Inner);

enum Inner {
    #[cfg(target_os = "macos")]
    Hardware(VideoDecoder),
    Software(SoftwareDecoder),
}

/// A decoded picture whose planes are copied to the CPU only when [`CpuFrame::into_planes`] asks for them, so a frame
/// decoded on the way to a later one costs no copy.
pub struct CpuFrame(FrameData);

enum FrameData {
    #[cfg(target_os = "macos")]
    Hardware(DecodedFrame),
    Software(MemoryFrame),
}

impl CpuDecoder {
    pub fn open(path: &Path) -> Result<Self, DecodeError> {
        #[cfg(target_os = "macos")]
        if let Ok(decoder) = VideoDecoder::open(path, Backend::VideoToolbox) {
            return Ok(Self(Inner::Hardware(decoder)));
        }
        Self::open_software(path)
    }

    /// The software decoder, for a stream the hardware opens and then refuses to decode.
    pub fn open_software(path: &Path) -> Result<Self, DecodeError> {
        SoftwareDecoder::open(path).map(|decoder| Self(Inner::Software(decoder)))
    }

    pub fn is_hardware(&self) -> bool {
        match &self.0 {
            #[cfg(target_os = "macos")]
            Inner::Hardware(_) => true,
            Inner::Software(_) => false,
        }
    }

    pub fn set_skip_nonkey(&mut self, skip: bool) {
        match &mut self.0 {
            #[cfg(target_os = "macos")]
            Inner::Hardware(d) => d.set_skip_nonkey(skip),
            Inner::Software(d) => d.set_skip_nonkey(skip),
        }
    }

    pub fn gop_interval_seconds(&self) -> Option<f64> {
        match &self.0 {
            #[cfg(target_os = "macos")]
            Inner::Hardware(d) => d.gop_interval_seconds(),
            Inner::Software(d) => d.gop_interval_seconds(),
        }
    }

    pub fn next_frame(&mut self) -> Result<Option<CpuFrame>, DecodeError> {
        Ok(match &mut self.0 {
            #[cfg(target_os = "macos")]
            Inner::Hardware(d) => d.next_frame()?.map(FrameData::Hardware),
            Inner::Software(d) => d.next_frame()?.map(FrameData::Software),
        }
        .map(CpuFrame))
    }

    pub fn sample_at(&mut self, seconds: f64) -> Result<Option<CpuFrame>, DecodeError> {
        Ok(match &mut self.0 {
            #[cfg(target_os = "macos")]
            Inner::Hardware(d) => d.sample_at(seconds)?.map(FrameData::Hardware),
            Inner::Software(d) => d.sample_at(seconds)?.map(FrameData::Software),
        }
        .map(CpuFrame))
    }

    /// The frame [`CpuDecoder::sample_at`] gives, and the one after it when it had to be decoded too: the decoder is
    /// past it, so the next [`CpuDecoder::next_frame`] gives the one after that.
    pub fn sample_and_ahead(
        &mut self,
        seconds: f64,
    ) -> Result<(Option<CpuFrame>, Option<CpuFrame>), DecodeError> {
        let (sample, ahead) = match &mut self.0 {
            #[cfg(target_os = "macos")]
            Inner::Hardware(d) => {
                let (sample, ahead) = d.sample_and_ahead(seconds)?;
                (
                    sample.map(FrameData::Hardware),
                    ahead.map(FrameData::Hardware),
                )
            }
            Inner::Software(d) => {
                let (sample, ahead) = d.sample_and_ahead(seconds)?;
                (
                    sample.map(FrameData::Software),
                    ahead.map(FrameData::Software),
                )
            }
        };
        Ok((sample.map(CpuFrame), ahead.map(CpuFrame)))
    }
}

impl CpuFrame {
    pub fn info(&self) -> &FrameInfo {
        match &self.0 {
            #[cfg(target_os = "macos")]
            FrameData::Hardware(f) => &f.info,
            FrameData::Software(f) => &f.info,
        }
    }

    pub fn into_planes(self) -> Result<(FrameInfo, [Vec<u8>; 2]), DecodeError> {
        match self.0 {
            #[cfg(target_os = "macos")]
            FrameData::Hardware(f) => Ok((f.info, f.surface.read_planes(&f.info)?)),
            FrameData::Software(f) => Ok((f.info, f.planes)),
        }
    }
}
