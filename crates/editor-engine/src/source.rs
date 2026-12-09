use editor_gpu::interop::{FrameLease, Importer};
use editor_media::decode::{Backend, DecodedFrame, MemoryFrame, SoftwareDecoder, VideoDecoder};
use std::path::Path;

pub fn backend_for(importer: &Importer) -> Result<Backend, String> {
    #[cfg(target_os = "macos")]
    {
        let _ = importer;
        Ok(Backend::VideoToolbox)
    }
    #[cfg(windows)]
    {
        Ok(Backend::D3d11(d3d11_device(importer)?))
    }
}

#[cfg(windows)]
pub fn d3d11_device(importer: &Importer) -> Result<editor_media::decode::D3d11Device, String> {
    let raw = importer
        .decoder_device()
        .ok_or_else(|| "on Windows the importer has no D3D11 device".to_string())?;
    editor_media::decode::D3d11Device::try_take(raw)
        .map_err(|e| format!("invalid D3D11 device pointer: {e}"))
}

pub enum Decoder {
    Hardware(VideoDecoder),
    Software {
        decoder: SoftwareDecoder,
        refusal: String,
    },
}

pub enum Frame {
    Hardware(DecodedFrame),
    Memory(MemoryFrame),
}

impl Frame {
    pub fn info(&self) -> &editor_types::FrameInfo {
        match self {
            Frame::Hardware(f) => &f.info,
            Frame::Memory(f) => &f.info,
        }
    }

    pub fn planes(&self) -> Result<[Vec<u8>; 2], String> {
        match self {
            Frame::Hardware(f) => f.surface.read_planes(&f.info).map_err(|e| e.to_string()),
            Frame::Memory(f) => Ok(f.planes.clone()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Fallback,
    HardwareOnly,
    SoftwareOnly,
}

pub fn open_at(
    backend: Backend,
    path: &Path,
    policy: Policy,
    seconds: f64,
) -> Result<(Forward, Option<Frame>), String> {
    open_at_with_surface_cap(
        backend,
        path,
        policy,
        seconds,
        editor_media::decode::HELD_OUTSIDE_THE_DECODER,
    )
}

pub fn open_at_with_surface_cap(
    backend: Backend,
    path: &Path,
    policy: Policy,
    seconds: f64,
    max_held_surfaces: usize,
) -> Result<(Forward, Option<Frame>), String> {
    let open_software = |refusal: String| -> Result<(Forward, Option<Frame>), String> {
        let mut decoder = SoftwareDecoder::open(path).map_err(|e| {
            format!("{refusal}; the software decoder could not open it either: {e}")
        })?;
        let (shown, ahead) = decoder
            .sample_and_ahead(seconds)
            .map_err(|e| format!("{refusal}; the software decoder failed to seek: {e}"))?;
        let shown = shown.map(Frame::Memory);
        let ahead = ahead.map(Frame::Memory);
        let had_shown = shown.is_some();
        Ok((
            Forward::from_seek(
                Decoder::Software { decoder, refusal },
                seconds,
                had_shown,
                ahead,
            ),
            shown,
        ))
    };
    if policy == Policy::SoftwareOnly {
        return open_software("the software decoder was asked for".into());
    }
    let hw =
        VideoDecoder::open_with_surface_cap(path, backend, max_held_surfaces).and_then(|mut d| {
            let (shown, ahead) = d.sample_and_ahead(seconds)?;
            Ok((d, shown, ahead))
        });
    match hw {
        Ok((d, shown, ahead)) => {
            let shown = shown.map(Frame::Hardware);
            let ahead = ahead.map(Frame::Hardware);
            let had_shown = shown.is_some();
            Ok((
                Forward::from_seek(Decoder::Hardware(d), seconds, had_shown, ahead),
                shown,
            ))
        }
        Err(e) if policy == Policy::Fallback => {
            let codec = VideoDecoder::probe(path)
                .map(|i| i.codec)
                .unwrap_or_else(|_| "the stream".into());
            let refusal = format!("the hardware decoder refused {codec} ({e})");
            open_software(refusal)
        }
        Err(e) => Err(e.to_string()),
    }
}

pub fn open(importer: &Importer, path: &Path, policy: Policy) -> Result<Decoder, String> {
    let software = |refusal: String| -> Result<Decoder, String> {
        let decoder = SoftwareDecoder::open(path).map_err(|e| {
            format!("{refusal}; the software decoder could not open it either: {e}")
        })?;
        Ok(Decoder::Software { decoder, refusal })
    };
    if policy == Policy::SoftwareOnly {
        return software("the software decoder was asked for".into());
    }
    let backend = match backend_for(importer) {
        Ok(b) => b,
        Err(e) if policy == Policy::Fallback => return software(e),
        Err(e) => return Err(e),
    };
    let tried = VideoDecoder::open(path, backend).and_then(|mut d| d.next_frame());
    match tried {
        Ok(_) => VideoDecoder::open(path, backend_for(importer)?)
            .map(Decoder::Hardware)
            .map_err(|e| e.to_string()),
        Err(e) if policy == Policy::Fallback => {
            let codec = VideoDecoder::probe(path)
                .map(|i| i.codec)
                .unwrap_or_else(|_| "the stream".into());
            let refusal = format!("the hardware decoder refused {codec} ({e})");
            let mut probe = SoftwareDecoder::open(path).map_err(|s| {
                format!("{refusal}; the software decoder could not open it either: {s}")
            })?;
            probe.next_frame().map_err(|s| {
                format!("{refusal}; the software decoder could not decode it either: {s}")
            })?;
            software(refusal)
        }
        Err(e) => Err(e.to_string()),
    }
}

impl Decoder {
    pub fn refusal(&self) -> Option<&str> {
        match self {
            Decoder::Hardware(_) => None,
            Decoder::Software { refusal, .. } => Some(refusal),
        }
    }

    pub fn next_frame(&mut self) -> Result<Option<Frame>, String> {
        match self {
            Decoder::Hardware(d) => d
                .next_frame()
                .map(|f| f.map(Frame::Hardware))
                .map_err(|e| e.to_string()),
            Decoder::Software { decoder, .. } => decoder
                .next_frame()
                .map(|f| f.map(Frame::Memory))
                .map_err(|e| e.to_string()),
        }
    }

    pub fn frame_at(&mut self, seconds: f64) -> Result<Option<Frame>, String> {
        match self {
            Decoder::Hardware(d) => d
                .frame_at(seconds)
                .map(|f| f.map(Frame::Hardware))
                .map_err(|e| e.to_string()),
            Decoder::Software { decoder, .. } => decoder
                .frame_at(seconds)
                .map(|f| f.map(Frame::Memory))
                .map_err(|e| e.to_string()),
        }
    }

    pub fn time_base(&self) -> editor_types::Rational {
        match self {
            Decoder::Hardware(d) => d.info().time_base,
            Decoder::Software { decoder, .. } => decoder.info().time_base,
        }
    }

    pub fn frame_duration(&self) -> Option<f64> {
        let rate = match self {
            Decoder::Hardware(d) => d.info().frame_rate,
            Decoder::Software { decoder, .. } => decoder.info().frame_rate,
        }?;
        if rate.num > 0 && rate.den > 0 {
            Some(rate.den as f64 / rate.num as f64)
        } else {
            None
        }
    }

    pub fn sample_at(&mut self, seconds: f64) -> Result<Option<Frame>, String> {
        match self {
            Decoder::Hardware(d) => d
                .sample_at(seconds)
                .map(|f| f.map(Frame::Hardware))
                .map_err(|e| e.to_string()),
            Decoder::Software { decoder, .. } => decoder
                .sample_at(seconds)
                .map(|f| f.map(Frame::Memory))
                .map_err(|e| e.to_string()),
        }
    }
}

pub const FORWARD_REACH: f64 = 2.0;

pub enum Advance {
    New(Frame),
    Same,
    Nothing,
}

pub struct Forward {
    decoder: Decoder,
    asked: Option<f64>,
    ahead: Option<Frame>,
    seeks: usize,
}

impl Forward {
    pub fn new(decoder: Decoder) -> Self {
        Self {
            decoder,
            asked: None,
            ahead: None,
            seeks: 0,
        }
    }

    pub fn from_seek(
        decoder: Decoder,
        seconds: f64,
        had_shown: bool,
        ahead: Option<Frame>,
    ) -> Self {
        Self {
            decoder,
            asked: had_shown.then_some(seconds),
            ahead,
            seeks: 1,
        }
    }

    pub fn decoder(&self) -> &Decoder {
        &self.decoder
    }

    pub fn seeks(&self) -> usize {
        self.seeks
    }

    pub fn frame_duration(&self) -> Option<f64> {
        self.decoder.frame_duration()
    }

    pub fn ahead_pts_seconds(&self) -> Option<f64> {
        let tb = self.decoder.time_base().as_f64();
        self.ahead.as_ref().map(|f| f.info().pts as f64 * tb)
    }

    pub fn forget(&mut self) {
        self.asked = None;
        self.ahead = None;
    }

    pub fn advance(&mut self, seconds: f64) -> Result<Advance, String> {
        let target = seconds + 1e-4;
        let tb = self.decoder.time_base().as_f64();
        let at = |f: &Frame| f.info().pts as f64 * tb;
        if let Some(asked) = self
            .asked
            .filter(|&a| seconds >= a && seconds - a <= FORWARD_REACH)
        {
            let _ = asked;
            let mut newest = None;
            loop {
                let next = match self.ahead.take() {
                    Some(f) => Some(f),
                    None => self.decoder.next_frame()?,
                };
                match next {
                    Some(f) if at(&f) <= target => newest = Some(f),
                    Some(f) => {
                        self.ahead = Some(f);
                        break;
                    }
                    None => break,
                }
            }
            self.asked = Some(seconds);
            return Ok(newest.map_or(Advance::Same, Advance::New));
        }
        self.seeks += 1;
        let (shown, ahead) = match &mut self.decoder {
            Decoder::Hardware(d) => {
                let (s, a) = d.sample_and_ahead(seconds).map_err(|e| e.to_string())?;
                (s.map(Frame::Hardware), a.map(Frame::Hardware))
            }
            Decoder::Software { decoder, .. } => {
                let (s, a) = decoder
                    .sample_and_ahead(seconds)
                    .map_err(|e| e.to_string())?;
                (s.map(Frame::Memory), a.map(Frame::Memory))
            }
        };
        Ok(self.apply_seek(seconds, shown, ahead))
    }

    fn apply_seek(&mut self, seconds: f64, shown: Option<Frame>, ahead: Option<Frame>) -> Advance {
        self.ahead = ahead;
        self.asked = shown.as_ref().map(|_| seconds);
        shown.map_or(Advance::Nothing, Advance::New)
    }
}

pub fn import(
    importer: &Importer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    frame: Frame,
) -> Result<FrameLease, String> {
    match frame {
        Frame::Hardware(f) => importer
            .import_surface(device, f.surface, f.info)
            .map_err(|e| e.to_string()),
        Frame::Memory(f) => importer
            .upload(device, queue, &f.planes, f.info)
            .map_err(|e| e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_gpu::device::Gpu;
    use std::path::PathBuf;

    #[test]
    fn advance_nothing_does_not_stick_subsequent_advance_on_same() {
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let gpu = Gpu::new(false).expect("gpu");
        let importer = Importer::new(&gpu).expect("importer");
        let decoder = open(&importer, &clip, Policy::Fallback).expect("open decoder");
        let mut fwd = Forward::new(decoder);

        assert!(matches!(fwd.apply_seek(0.0, None, None), Advance::Nothing));
        assert_eq!(fwd.asked, None);

        let res = fwd.advance(0.1).expect("follow-up advance");
        assert!(matches!(res, Advance::New(_)));
        assert_eq!(fwd.seeks(), 1);
        assert_eq!(fwd.asked, Some(0.1));

        let same = fwd.advance(0.105).expect("same frame advance");
        assert!(matches!(same, Advance::Same));
        assert_eq!(fwd.seeks(), 1);
    }

    #[test]
    fn open_at_seeks_once_and_advances_forward_without_reseek() {
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/testsrc2-256x144-30fps.mp4");
        let gpu = Gpu::new(false).expect("gpu");
        let importer = Importer::new(&gpu).expect("importer");
        let (mut fwd, shown) = open_at(
            backend_for(&importer).expect("backend"),
            &clip,
            Policy::Fallback,
            0.5,
        )
        .expect("open_at");
        assert!(shown.is_some());
        assert_eq!(fwd.seeks(), 1);

        let next = fwd.advance(0.55).expect("forward advance after open_at");
        assert!(matches!(next, Advance::New(_)));
        assert_eq!(fwd.seeks(), 1);
    }
}
