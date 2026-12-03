//! Which decoder a file is opened with, for the platform's importer (`editor_gpu::interop::Importer`): VideoToolbox on
//! macOS, D3D11VA on the importer's own D3D11 device on Windows (plan §15.5). Everything that decodes for the engine opens
//! its decoder here, so a frame is always one the importer can read.
//!
//! [`open`] is the one opening policy with a fallback: the hardware decoder first, tried on a decoder of its own (its
//! first frame decoded) and then opened fresh; when it refuses the stream, FFmpeg's software decoder, said by name
//! ([`Decoder::refusal`]) and its frames uploaded ([`import`], `ImportPath::Upload`). The player and the playback still
//! open the hardware decoder alone ([`backend_for`]), as Gate B measured them.

use editor_gpu::interop::{FrameLease, Importer};
use editor_media::decode::{Backend, DecodedFrame, MemoryFrame, SoftwareDecoder, VideoDecoder};
use std::path::Path;

/// The decoder backend whose frames `importer` reads (on Windows, on the importer's D3D11 device).
pub fn backend_for(importer: &Importer) -> Backend {
    #[cfg(target_os = "macos")]
    {
        let _ = importer;
        Backend::VideoToolbox
    }
    #[cfg(windows)]
    {
        Backend::D3d11(d3d11_device(importer))
    }
}

/// The importer's D3D11 device, for a Windows decoder or encoder.
#[cfg(windows)]
pub fn d3d11_device(importer: &Importer) -> editor_media::decode::D3d11Device {
    editor_media::decode::D3d11Device::take(
        importer
            .decoder_device()
            .expect("on Windows the importer has a D3D11 device"),
    )
}

/// A file's decoder as [`open`] chose it.
pub enum Decoder {
    Hardware(VideoDecoder),
    /// The software decoder, with why the hardware decoder refused the stream.
    Software {
        decoder: SoftwareDecoder,
        refusal: String,
    },
}

/// A decoded frame, from either decoder.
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

    /// The frame's two planes in memory, in the hardware layout (a hardware frame's copied by FFmpeg: for checks).
    pub fn planes(&self) -> Result<[Vec<u8>; 2], String> {
        match self {
            Frame::Hardware(f) => f.surface.read_planes(&f.info).map_err(|e| e.to_string()),
            Frame::Memory(f) => Ok(f.planes.clone()),
        }
    }
}

/// How [`open`] may decode: the hardware decoder with the software fallback (the product), or one of them only (a
/// check's variants: the hardware alone shows a refusal, the software alone the fallback on every file).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    Fallback,
    HardwareOnly,
    SoftwareOnly,
}

/// Opens `path` once using `policy` and seeks directly to `seconds` without decoding frame 0 twice.
pub fn open_at(
    backend: Backend,
    path: &Path,
    policy: Policy,
    seconds: f64,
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
    let hw = VideoDecoder::open(path, backend).and_then(|mut d| {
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

/// Opens `path` for `importer` by `policy` (the module's notes).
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
    // the hardware decoder tried on a decoder of its own: a refusal shows when its first frame is decoded
    let tried = VideoDecoder::open(path, backend_for(importer)).and_then(|mut d| d.next_frame());
    match tried {
        Ok(_) => VideoDecoder::open(path, backend_for(importer))
            .map(Decoder::Hardware)
            .map_err(|e| e.to_string()),
        Err(e) if policy == Policy::Fallback => {
            let codec = VideoDecoder::probe(path)
                .map(|i| i.codec)
                .unwrap_or_else(|_| "the stream".into());
            let refusal = format!("the hardware decoder refused {codec} ({e})");
            // the software decoder must decode the stream too, or both refusals are said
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
    /// Why the hardware decoder refused the stream, when the software decoder decodes it.
    pub fn refusal(&self) -> Option<&str> {
        match self {
            Decoder::Hardware(_) => None,
            Decoder::Software { refusal, .. } => Some(refusal),
        }
    }

    /// The next frame in presentation order, on either decoder.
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

    /// `VideoDecoder::frame_at`'s rule, on either decoder.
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

    /// The stream's time base.
    pub fn time_base(&self) -> editor_types::Rational {
        match self {
            Decoder::Hardware(d) => d.info().time_base,
            Decoder::Software { decoder, .. } => decoder.info().time_base,
        }
    }

    /// The stream's nominal frame duration in seconds.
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

    /// `VideoDecoder::sample_at`'s rule, on either decoder.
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

/// How far ahead a [`Forward`] reads before a seek is cheaper (a DJI clip's group of pictures is a second).
pub const FORWARD_REACH: f64 = 2.0;

/// What a [`Forward`] answers for a time.
pub enum Advance {
    /// A frame not shown before.
    New(Frame),
    /// The frame answered last is still the one shown.
    Same,
    /// The file has no frame to show.
    Nothing,
}

/// A decoder read forward for playback (M2): `VideoDecoder::sample_at`'s rule (the last frame at or before the time
/// plus a tenth of a millisecond; before the first frame, the first), answered by reading on from where the decoder is
/// when the time asked is after the last and within [`FORWARD_REACH`] of it, the frame read past the time kept for the
/// next answer; otherwise by a seek. A frame shown for several times is answered once ([`Advance::Same`] after).
pub struct Forward {
    decoder: Decoder,
    /// The time asked last, and the frame read past it.
    asked: Option<f64>,
    ahead: Option<Frame>,
    /// The seeks made, for the check's timing.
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

    /// Creates a forward reader initialized directly from an initial seek at `seconds`.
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

    /// Nominal duration of a frame from the underlying decoder, in seconds.
    pub fn frame_duration(&self) -> Option<f64> {
        self.decoder.frame_duration()
    }

    /// Forgets where the reader stands: the next time asked seeks (after frames that were never shown, an abandoned
    /// encoder's).
    pub fn forget(&mut self) {
        self.asked = None;
        self.ahead = None;
    }

    /// The frame shown at `seconds` (the type's notes).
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
                    // the end: the last frame stays shown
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

/// A frame on the engine's device: a hardware frame imported without a copy, a software one uploaded.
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

        // Simulate a seek that yielded no frame (`Advance::Nothing`).
        assert!(matches!(fwd.apply_seek(0.0, None, None), Advance::Nothing));
        assert_eq!(fwd.asked, None);

        // Next advance within FORWARD_REACH must re-seek and return Advance::New, not Advance::Same.
        let res = fwd.advance(0.1).expect("follow-up advance");
        assert!(matches!(res, Advance::New(_)));
        assert_eq!(fwd.seeks(), 1);
        assert_eq!(fwd.asked, Some(0.1));

        // Now that a frame was shown, a tiny delta reuses it with Advance::Same and no seek.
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
        let (mut fwd, shown) =
            open_at(backend_for(&importer), &clip, Policy::Fallback, 0.5).expect("open_at");
        assert!(shown.is_some());
        assert_eq!(fwd.seeks(), 1);

        let next = fwd.advance(0.55).expect("forward advance after open_at");
        assert!(matches!(next, Advance::New(_)));
        assert_eq!(fwd.seeks(), 1);
    }
}
